//! Owner-book snapshot export for phase `owner_book`. Default off.
//!
//! Design: parent `design.md` "Export" and spec "Export is a bounded snapshot" /
//! "Whole export snapshots are bounded and identifiable". Best-effort, not a
//! ledger and not durable delivery.
//!
//! - **Construction.** [`construct`] copies the book under its mutex through
//!   [`OwnerBook::copy_rows`], drops the mutex, then encodes. One 16 MiB budget
//!   ([`BUDGET`]) counts the copied data and the encoded JSON together. The
//!   owner summary section is reserved first at [`OWNER_COST`] per possible owner
//!   (4096 × 1 KiB = 4 MiB). Room detail is admitted from what is left, using a
//!   worst-case cost per root (copy plus six-times JSON escaping). Rooms that do
//!   not fit are counted in the completion marker, never copied.
//! - **Batches.** One snapshot is a sequence of JSON lines. Each line carries
//!   `process_generation`, `snapshot_id`, `batch_index`, and `total_batches`. The
//!   last line is the completion marker. Lines are at most [`BATCH_MAX`] (32 KiB,
//!   under the 4 MiB contract) so one batch is one journald entry: the relay unit
//!   logs to the journal, whose default `LineMax` is 48 KiB.
//! - **Destination.** The relay's existing log stream, stdout, which the unit
//!   sends to the journal (`StandardOutput=journal`), prefixed by [`LINE_PREFIX`].
//!   No other service. Log acceptance is not delivery.
//! - **Runtime.** [`Exporter`]: at most one snapshot constructing, two completed
//!   pending, one transmitting. A third completed snapshot drops the oldest
//!   pending one. Each batch write is bounded by a timeout. A failed or timed-out
//!   write drops the rest of that snapshot. Each failed snapshot (construction,
//!   encoding, output, or a backpressure drop) increments `export_failures` once.
//!   Book counters, debt, and live receipts are never changed by export.
//! - **Consumers.** [`Assembler`] accepts one snapshot only when every batch of
//!   one `(process_generation, snapshot_id)` arrived once and the completion
//!   marker matches. Partial or mixed sequences are rejected, never merged.

use std::collections::VecDeque;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};

use crate::owner_book::{BookCopy, OwnerBook, OwnerCopy, RoomCopy, MAX_OWNERS, ROOT_BYTES};

/// Whole construction budget: copied data plus encoded JSON.
pub const BUDGET: usize = 16 * 1024 * 1024;
/// Whole encoded snapshot cap.
pub const ENCODED_MAX: usize = 16 * 1024 * 1024;
/// Contract cap for one batch, headers included.
pub const BATCH_CONTRACT_MAX: usize = 4 * 1024 * 1024;
/// Batch size used. One journald entry under its default 48 KiB `LineMax`.
pub const BATCH_MAX: usize = 32 * 1024;
/// Reserved per possible owner for its copy and its encoded summary.
pub const OWNER_COST: usize = 1024;
/// Reserved per batch for the line header and framing.
pub const HEADER_RESERVE: usize = 384;
/// Reserved for the completion marker.
pub const MARKER_RESERVE: usize = 2048;
/// Pending completed snapshots.
pub const PENDING: usize = 2;
/// Prefix of every exported line in the log.
pub const LINE_PREFIX: &str = "owner_book_export ";
/// Format version in every line.
pub const FORMAT: u64 = 1;

const _: () = assert!(BATCH_MAX <= BATCH_CONTRACT_MAX);
const _: () = assert!(MAX_OWNERS * OWNER_COST <= 4 * 1024 * 1024);
// The largest room item must fit one batch with its header.
const _: () = assert!(room_cost(ROOT_BYTES) - ROOT_BYTES - ROOM_COPY_FIXED + HEADER_RESERVE <= BATCH_MAX);

const ROOM_COPY_FIXED: usize = std::mem::size_of::<RoomCopy>();
/// Encoded room fields besides the root string, upper bound.
const ROOM_FIELDS_MAX: usize = 512;

/// Worst-case budget cost of one room: its copy plus its encoded item.
pub const fn room_cost(root_len: usize) -> usize {
    ROOM_COPY_FIXED + root_len + 6 * root_len + 2 + ROOM_FIELDS_MAX
}

/// Room budget after the fixed owner section, the marker, and batch headers.
/// Batch count is bounded by the encoded cap over the smallest useful batch.
fn room_budget() -> usize {
    let headers = (ENCODED_MAX / (BATCH_MAX / 2) + 2) * HEADER_RESERVE;
    BUDGET - MAX_OWNERS * OWNER_COST - MARKER_RESERVE - headers
}

/// A completed snapshot: its batch lines (without the log prefix).
#[derive(Clone, Debug)]
pub struct Snapshot {
    pub process_generation: u64,
    pub snapshot_id: u64,
    pub lines: Vec<String>,
    /// Copied bytes plus encoded bytes, as accounted.
    pub accounted: usize,
}

impl Snapshot {
    pub fn encoded_len(&self) -> usize {
        self.lines.iter().map(String::len).sum()
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum ExportError {
    Book,
    Budget,
    Encode,
    IdExhausted,
}

/// Copy the book within budget and encode one snapshot. Does not change the book.
pub fn construct(book: &OwnerBook, snapshot_id: u64, export_failures: u64) -> Result<Snapshot, ExportError> {
    let mut left = room_budget();
    let copy = book
        .copy_rows(|len| {
            let cost = room_cost(len);
            if cost <= left {
                left -= cost;
                true
            } else {
                false
            }
        })
        .map_err(|_| ExportError::Book)?;
    encode(&copy, snapshot_id, export_failures)
}

fn owner_item(owner: &OwnerCopy) -> Value {
    let flow = |f: crate::owner_book::FlowBytes| json!([f.settled, f.released, f.parked]);
    json!({
        "owner": bs58::encode(owner.owner).into_string(),
        "account": owner.account,
        "reserved": owner.totals.reserved,
        "settled": owner.totals.settled,
        "released": owner.totals.terminally_released,
        "live": owner.totals.live_outstanding,
        "live_receipts": owner.live_receipts,
        "parked": owner.totals.parked_debt,
        "parked_receipts": owner.parked_receipts,
        "ingress_residue": owner.ingress_residue,
        "egress_residue": owner.egress_residue,
        "rooms_collapsed": owner.rooms_collapsed,
        "retained_ingress": flow(owner.retained.ingress),
        "retained_egress": flow(owner.retained.egress),
        "sessions": owner.sessions,
        "rooms": owner.rooms,
    })
}

fn room_item(room: &RoomCopy) -> Value {
    let flow = |f: crate::owner_book::FlowBytes| json!([f.settled, f.released, f.parked]);
    json!({
        "account": room.account,
        "slot": room.slot,
        "generation": room.generation,
        "root": String::from_utf8_lossy(&room.root),
        "ingress": flow(room.bytes.ingress),
        "egress": flow(room.bytes.egress),
        "sessions": room.sessions,
    })
}

fn header(generation: u64, id: u64, index: usize, total: usize) -> String {
    format!(
        "{{\"format\":{FORMAT},\"units\":\"bytes\",\"process_generation\":{generation},\"snapshot_id\":{id},\"batch_index\":{index},\"total_batches\":{total},"
    )
}

/// Encode a copy as batch lines. Fails instead of exceeding a bound.
pub fn encode(copy: &BookCopy, snapshot_id: u64, export_failures: u64) -> Result<Snapshot, ExportError> {
    let copied = copy.owners.len() * std::mem::size_of::<OwnerCopy>()
        + copy.rooms.iter().map(|room| ROOM_COPY_FIXED + room.root.len()).sum::<usize>();
    // Items in order: every owner summary, then room detail.
    let mut packs: Vec<(String, String)> = Vec::new();
    let (mut owners, mut rooms) = (String::new(), String::new());
    let room_limit = BATCH_MAX - HEADER_RESERVE;
    let flush = |owners: &mut String, rooms: &mut String, packs: &mut Vec<(String, String)>| {
        if !owners.is_empty() || !rooms.is_empty() {
            packs.push((std::mem::take(owners), std::mem::take(rooms)));
        }
    };
    for owner in &copy.owners {
        let item = serde_json::to_string(&owner_item(owner)).map_err(|_| ExportError::Encode)?;
        if item.len() + std::mem::size_of::<OwnerCopy>() > OWNER_COST {
            return Err(ExportError::Budget);
        }
        if owners.len() + item.len() + 1 > room_limit {
            flush(&mut owners, &mut rooms, &mut packs);
        }
        if !owners.is_empty() {
            owners.push(',');
        }
        owners.push_str(&item);
    }
    for room in &copy.rooms {
        let item = serde_json::to_string(&room_item(room)).map_err(|_| ExportError::Encode)?;
        if item.len() > room_cost(room.root.len()) - ROOM_COPY_FIXED - room.root.len() {
            return Err(ExportError::Budget);
        }
        if owners.len() + rooms.len() + item.len() + 1 > room_limit {
            flush(&mut owners, &mut rooms, &mut packs);
        }
        if !rooms.is_empty() {
            rooms.push(',');
        }
        rooms.push_str(&item);
    }
    flush(&mut owners, &mut rooms, &mut packs);
    let total = packs.len() + 1;
    let mut lines = Vec::with_capacity(total);
    for (index, (owners, rooms)) in packs.into_iter().enumerate() {
        let mut line = header(copy.generation, snapshot_id, index, total);
        line.push_str("\"owners\":[");
        line.push_str(&owners);
        line.push_str("],\"rooms\":[");
        line.push_str(&rooms);
        line.push_str("]}");
        if line.len() > BATCH_MAX {
            return Err(ExportError::Budget);
        }
        lines.push(line);
    }
    let occupied = copy.owners.len();
    let marker = json!({
        "owners": occupied,
        "max_owners": copy.max_owners,
        "owner_table_full": occupied >= copy.max_owners,
        "rooms": copy.rooms.len(),
        "rooms_omitted": copy.rooms_omitted,
        "room_bytes_omitted": copy.room_bytes_omitted,
        "live_receipts": copy.live_receipts,
        "live_bytes": copy.live_bytes,
        "parked_receipts": copy.parked_receipts,
        "parked_bytes": copy.parked_bytes,
        "export_failures": export_failures,
    });
    let mut last = header(copy.generation, snapshot_id, total - 1, total);
    last.push_str("\"complete\":");
    last.push_str(&serde_json::to_string(&marker).map_err(|_| ExportError::Encode)?);
    last.push('}');
    if last.len() > MARKER_RESERVE.min(BATCH_MAX) {
        return Err(ExportError::Budget);
    }
    lines.push(last);
    let encoded: usize = lines.iter().map(String::len).sum();
    let accounted = copied + encoded;
    if encoded > ENCODED_MAX || accounted > BUDGET {
        return Err(ExportError::Budget);
    }
    Ok(Snapshot { process_generation: copy.generation, snapshot_id, lines, accounted })
}

/// A new process generation: one more than the last recorded, and at least the
/// wall clock in milliseconds, so a restart never repeats a generation even if
/// the state file is lost. Recorded in `dir` atomically, best effort.
pub fn next_process_generation(dir: &Path) -> u64 {
    let path = dir.join("owner-book-generation");
    let previous = std::fs::read_to_string(&path).ok().and_then(|text| text.trim().parse::<u64>().ok());
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0);
    // A record at u64::MAX is not trusted: fall back to the clock.
    let next = previous.and_then(|prev| prev.checked_add(1)).map_or(now, |prev| prev.max(now)).max(1);
    let tmp = dir.join("owner-book-generation.tmp");
    let written = std::fs::write(&tmp, format!("{next}\n")).and_then(|()| std::fs::rename(&tmp, &path));
    if let Err(err) = written {
        tracing::warn!(%err, "could not record the owner-book generation");
    }
    next
}

/// Where batch lines go. One call per batch.
pub trait Sink: Send + Sync + 'static {
    fn write(&self, line: &str) -> std::io::Result<()>;
}

/// The relay's stdout, which the unit sends to the journal. One write per line.
pub struct StdoutSink;

impl Sink for StdoutSink {
    fn write(&self, line: &str) -> std::io::Result<()> {
        let mut out = std::io::stdout().lock();
        out.write_all(LINE_PREFIX.as_bytes())?;
        out.write_all(line.as_bytes())?;
        out.write_all(b"\n")?;
        out.flush()
    }
}

/// Snapshot pipeline state. See the module docs.
pub struct Exporter {
    enforcer: Arc<crate::enforce::Enforcer>,
    failures: AtomicU64,
    next_id: Mutex<Option<u64>>,
    pending: Mutex<VecDeque<Snapshot>>,
    ready: tokio::sync::Notify,
    /// A write that timed out and has not returned yet. At most one.
    stuck: tokio::sync::Mutex<Option<tokio::task::JoinHandle<std::io::Result<()>>>>,
}

impl Exporter {
    pub fn new(enforcer: Arc<crate::enforce::Enforcer>) -> Arc<Self> {
        Arc::new(Self {
            enforcer,
            failures: AtomicU64::new(0),
            next_id: Mutex::new(Some(1)),
            pending: Mutex::new(VecDeque::with_capacity(PENDING)),
            ready: tokio::sync::Notify::new(),
            stuck: tokio::sync::Mutex::new(None),
        })
    }

    pub fn export_failures(&self) -> u64 {
        self.failures.load(Ordering::SeqCst)
    }

    pub fn pending(&self) -> usize {
        self.pending.lock().map(|queue| queue.len()).unwrap_or(0)
    }

    fn fail(&self) {
        let _ = self.failures.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| Some(n.saturating_add(1)));
    }

    fn take_id(&self) -> Option<u64> {
        let mut next = self.next_id.lock().ok()?;
        let id = (*next)?;
        *next = id.checked_add(1);
        Some(id)
    }

    #[cfg(test)]
    pub(crate) fn set_next_id(&self, id: Option<u64>) {
        *self.next_id.lock().unwrap() = id;
    }

    /// Build one snapshot on a blocking thread. `None` counts one failure.
    pub async fn build(self: &Arc<Self>) -> Option<Snapshot> {
        let Some(id) = self.take_id() else {
            self.fail();
            return None;
        };
        let failures = self.export_failures();
        let enforcer = Arc::clone(&self.enforcer);
        let built = tokio::task::spawn_blocking(move || construct(enforcer.book(), id, failures)).await;
        match built {
            Ok(Ok(snapshot)) => Some(snapshot),
            Ok(Err(err)) => {
                tracing::warn!(?err, snapshot_id = id, "owner-book snapshot not built");
                self.fail();
                None
            }
            Err(_) => {
                self.fail();
                None
            }
        }
    }

    /// Queue a completed snapshot. A full queue drops the oldest one.
    pub fn enqueue(&self, snapshot: Snapshot) {
        let dropped = match self.pending.lock() {
            Ok(mut queue) => {
                let dropped = if queue.len() >= PENDING { queue.pop_front() } else { None };
                queue.push_back(snapshot);
                dropped
            }
            Err(_) => None,
        };
        if let Some(old) = dropped {
            tracing::warn!(snapshot_id = old.snapshot_id, "owner-book snapshot dropped by backpressure");
            self.fail();
        }
        self.ready.notify_one();
    }

    fn dequeue(&self) -> Option<Snapshot> {
        self.pending.lock().ok()?.pop_front()
    }

    /// Write one snapshot, a batch at a time, each bounded by `timeout`. A failed
    /// or late batch drops the rest and counts one failure. Returns success.
    pub async fn transmit(&self, sink: &Arc<dyn Sink>, snapshot: Snapshot, timeout: Duration) -> bool {
        let mut stuck = self.stuck.lock().await;
        // A previous write that never returned still owns the output. Wait for it
        // within the same bound; while it is stuck, this snapshot is not sent.
        if let Some(handle) = stuck.as_mut() {
            if tokio::time::timeout(timeout, handle).await.is_err() {
                self.fail();
                return false;
            }
            *stuck = None;
        }
        for line in snapshot.lines {
            let sink = Arc::clone(sink);
            let mut handle = tokio::task::spawn_blocking(move || sink.write(&line));
            match tokio::time::timeout(timeout, &mut handle).await {
                Ok(Ok(Ok(()))) => {}
                Ok(_) => {
                    self.fail();
                    return false;
                }
                Err(_) => {
                    *stuck = Some(handle);
                    self.fail();
                    return false;
                }
            }
        }
        true
    }

    /// Run the periodic constructor and the transmitter until `stop` is cancelled.
    pub fn spawn(
        self: &Arc<Self>,
        sink: Arc<dyn Sink>,
        period: Duration,
        timeout: Duration,
        stop: tokio_util::sync::CancellationToken,
    ) -> [tokio::task::JoinHandle<()>; 2] {
        let builder = {
            let this = Arc::clone(self);
            let stop = stop.clone();
            tokio::spawn(async move {
                let mut ticks = tokio::time::interval_at(tokio::time::Instant::now() + period, period);
                ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                loop {
                    tokio::select! {
                        () = stop.cancelled() => return,
                        _ = ticks.tick() => {}
                    }
                    if let Some(snapshot) = this.build().await {
                        this.enqueue(snapshot);
                    }
                }
            })
        };
        let sender = {
            let this = Arc::clone(self);
            tokio::spawn(async move {
                loop {
                    while let Some(snapshot) = this.dequeue() {
                        this.transmit(&sink, snapshot, timeout).await;
                        if stop.is_cancelled() {
                            return;
                        }
                    }
                    tokio::select! {
                        () = stop.cancelled() => return,
                        () = this.ready.notified() => {}
                    }
                }
            })
        };
        [builder, sender]
    }

    /// Orderly shutdown, after the periodic tasks stopped: send what is pending,
    /// then one final snapshot, all within `deadline`, best effort. Each snapshot
    /// not sent by then counts one failure. Never waits past `deadline`.
    pub async fn final_export(self: &Arc<Self>, sink: Arc<dyn Sink>, deadline: Duration) -> bool {
        let until = tokio::time::Instant::now() + deadline;
        let attempt = async {
            while let Some(snapshot) = self.dequeue() {
                let left = until.saturating_duration_since(tokio::time::Instant::now());
                self.transmit(&sink, snapshot, left).await;
            }
            let left = until.saturating_duration_since(tokio::time::Instant::now());
            match self.build().await {
                Some(snapshot) => self.transmit(&sink, snapshot, left).await,
                None => false,
            }
        };
        match tokio::time::timeout_at(until, attempt).await {
            Ok(sent) => sent,
            Err(_) => {
                let left = self.pending.lock().map(|mut queue| std::mem::take(&mut *queue)).unwrap_or_default();
                for _ in 0..=left.len() {
                    self.fail();
                }
                false
            }
        }
    }
}

/// Why a line or a sequence was refused by [`Assembler`].
#[derive(Debug, PartialEq, Eq)]
pub enum Reject {
    NotJson,
    Header,
    TooLarge,
    Mixed,
    Duplicate,
    OutOfRange,
    Incomplete,
}

/// A complete snapshot as a consumer sees it.
#[derive(Debug)]
pub struct Assembled {
    pub process_generation: u64,
    pub snapshot_id: u64,
    pub owners: Vec<Value>,
    pub rooms: Vec<Value>,
    pub complete: Value,
}

/// Consumer-side check: one `(generation, snapshot_id)` at a time, every batch
/// once, then the completion marker. Anything else is rejected and the partial
/// sequence is discarded, never merged. Memory is bounded by [`ENCODED_MAX`].
#[derive(Default)]
pub struct Assembler {
    current: Option<(u64, u64, usize)>,
    seen: Vec<bool>,
    owners: Vec<Value>,
    rooms: Vec<Value>,
    bytes: usize,
}

impl Assembler {
    fn reset(&mut self) {
        *self = Self::default();
    }

    /// Feed one batch line (without the log prefix). `Ok(Some)` is a complete snapshot.
    pub fn push(&mut self, line: &str) -> Result<Option<Assembled>, Reject> {
        if line.len() > BATCH_CONTRACT_MAX {
            self.reset();
            return Err(Reject::TooLarge);
        }
        let value: Value = match serde_json::from_str(line) {
            Ok(value) => value,
            Err(_) => {
                self.reset();
                return Err(Reject::NotJson);
            }
        };
        let field = |name: &str| value.get(name).and_then(Value::as_u64);
        let (Some(generation), Some(id), Some(index), Some(total), Some(FORMAT)) = (
            field("process_generation"),
            field("snapshot_id"),
            field("batch_index"),
            field("total_batches"),
            field("format"),
        ) else {
            self.reset();
            return Err(Reject::Header);
        };
        let (index, total) = (index as usize, total as usize);
        if total == 0 || index >= total || total > ENCODED_MAX / 64 {
            self.reset();
            return Err(Reject::OutOfRange);
        }
        match self.current {
            None => {
                if index != 0 {
                    return Err(Reject::Incomplete);
                }
                self.current = Some((generation, id, total));
                self.seen = vec![false; total];
            }
            Some(current) if current != (generation, id, total) => {
                self.reset();
                return Err(Reject::Mixed);
            }
            Some(_) => {}
        }
        if self.seen[index] {
            self.reset();
            return Err(Reject::Duplicate);
        }
        self.seen[index] = true;
        self.bytes += line.len();
        if self.bytes > ENCODED_MAX {
            self.reset();
            return Err(Reject::TooLarge);
        }
        if index + 1 < total {
            if value.get("complete").is_some() {
                self.reset();
                return Err(Reject::Header);
            }
            let list = |name: &str| value.get(name).and_then(Value::as_array).cloned().unwrap_or_default();
            self.owners.extend(list("owners"));
            self.rooms.extend(list("rooms"));
            return Ok(None);
        }
        let Some(complete) = value.get("complete").cloned() else {
            self.reset();
            return Err(Reject::Incomplete);
        };
        if self.seen.iter().any(|seen| !seen) {
            self.reset();
            return Err(Reject::Incomplete);
        }
        let done = Assembled {
            process_generation: generation,
            snapshot_id: id,
            owners: std::mem::take(&mut self.owners),
            rooms: std::mem::take(&mut self.rooms),
            complete,
        };
        self.reset();
        if done.complete.get("owners").and_then(Value::as_u64) != Some(done.owners.len() as u64)
            || done.complete.get("rooms").and_then(Value::as_u64) != Some(done.rooms.len() as u64)
        {
            return Err(Reject::Incomplete);
        }
        Ok(Some(done))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::owner_book::{FlowBytes, RootBytes, RootOpen, Totals};
    use std::time::Instant;

    fn owner_bytes(n: u32) -> [u8; 32] {
        let mut owner = [7u8; 32];
        owner[..4].copy_from_slice(&n.to_be_bytes());
        owner
    }

    fn book(cap: usize) -> OwnerBook {
        let book = OwnerBook::with_owner_cap(cap, 42).unwrap();
        book.set_enforcing(true).unwrap();
        book
    }

    fn assemble(snapshot: &Snapshot) -> Assembled {
        let mut assembler = Assembler::default();
        let mut done = None;
        for line in &snapshot.lines {
            assert!(line.len() <= BATCH_MAX, "batch {} bytes", line.len());
            if let Some(whole) = assembler.push(line).expect("valid batch") {
                done = Some(whole);
            }
        }
        done.expect("complete snapshot")
    }

    fn flow(value: &Value) -> FlowBytes {
        let n = |i: usize| value[i].as_u64().unwrap();
        FlowBytes { settled: n(0), released: n(1), parked: n(2) }
    }

    #[test]
    fn owner_summary_fits_its_fixed_reserve_at_maximum_width() {
        let wide = OwnerCopy {
            owner: [0xff; 32],
            account: u64::MAX,
            totals: Totals {
                reserved: u64::MAX,
                settled: u64::MAX,
                terminally_released: u64::MAX,
                live_outstanding: u64::MAX,
                parked_debt: u64::MAX,
            },
            live_receipts: u32::MAX,
            parked_receipts: u32::MAX,
            ingress_residue: u64::MAX,
            egress_residue: u64::MAX,
            rooms_collapsed: u64::MAX,
            retained: RootBytes {
                ingress: FlowBytes { settled: u64::MAX, released: u64::MAX, parked: u64::MAX },
                egress: FlowBytes { settled: u64::MAX, released: u64::MAX, parked: u64::MAX },
            },
            sessions: u32::MAX,
            rooms: u32::MAX,
        };
        let item = serde_json::to_string(&owner_item(&wide)).unwrap();
        assert!(item.len() + std::mem::size_of::<OwnerCopy>() <= OWNER_COST, "{} bytes", item.len());
    }

    /// 4096 owners x 64 occupied roots (262 144 rooms, control characters so
    /// every byte escapes to six). Every owner summary is present; room detail
    /// stops at the budget and the rest is counted. Nothing in the book changes.
    #[test]
    fn maximum_owners_and_rooms_saturate_room_detail_not_summaries() {
        let book = book(MAX_OWNERS);
        let root = |o: u32, r: u32| {
            let mut name = format!("t/{o}/{r}/").into_bytes();
            name.resize(200, 0x01);
            name
        };
        for o in 0..MAX_OWNERS as u32 {
            let account = book.admit(&owner_bytes(o)).unwrap();
            for r in 0..64 {
                assert!(matches!(book.open_root(account, &root(o, r)).unwrap(), RootOpen::Lease(_)));
            }
        }
        let before = book.copy_rows(|_| false).unwrap();
        let started = Instant::now();
        let snapshot = construct(&book, 9, 3).unwrap();
        let built = started.elapsed();
        assert!(snapshot.encoded_len() <= ENCODED_MAX);
        assert!(snapshot.accounted <= BUDGET, "accounted {}", snapshot.accounted);
        let whole = assemble(&snapshot);
        assert_eq!(whole.process_generation, 42);
        assert_eq!(whole.snapshot_id, 9);
        assert_eq!(whole.owners.len(), MAX_OWNERS);
        let complete = &whole.complete;
        let included = whole.rooms.len() as u64;
        let omitted = complete["rooms_omitted"].as_u64().unwrap();
        assert!(included > 1_000 && omitted > 200_000, "included {included} omitted {omitted}");
        assert_eq!(included + omitted, 64 * MAX_OWNERS as u64);
        assert_eq!(complete["room_bytes_omitted"].as_u64().unwrap(), omitted * 200);
        assert_eq!(complete["owner_table_full"], Value::Bool(true));
        assert_eq!(complete["export_failures"].as_u64().unwrap(), 3);
        assert_eq!(book.copy_rows(|_| false).unwrap(), before, "export changed the book");
        eprintln!(
            "SATURATION lines={} encoded={} accounted={} rooms_included={included} rooms_omitted={omitted} built={built:?}",
            snapshot.lines.len(),
            snapshot.encoded_len(),
            snapshot.accounted
        );
    }

    /// Quotes, backslashes, controls, DEL, multibyte text, and a 4096-byte root
    /// of controls (the worst escape) round-trip exactly, with slot generation.
    #[test]
    fn escaped_utf8_roots_round_trip_exactly() {
        let book = book(4);
        let account = book.admit(&owner_bytes(1)).unwrap();
        let worst: String = std::iter::repeat('\u{1}').take(ROOT_BYTES).collect();
        let names = vec![
            "t/o/\"quoted\"/\\back\\slash".to_string(),
            "t/o/\u{0}\u{1f}\u{7f}/tab\tnl\n".to_string(),
            "t/o/~open/caf\u{e9}/\u{1f600}/\u{4e2d}\u{6587}".to_string(),
            worst.clone(),
        ];
        let mut generations = Vec::new();
        for name in &names {
            match book.open_root(account, name.as_bytes()).unwrap() {
                RootOpen::Lease(handle) => generations.push(handle.root_generation),
                RootOpen::Collapsed { .. } => panic!("slot"),
            }
        }
        let snapshot = construct(&book, 1, 0).unwrap();
        let whole = assemble(&snapshot);
        assert_eq!(whole.rooms.len(), names.len());
        for (name, generation) in names.iter().zip(&generations) {
            let room = whole.rooms.iter().find(|room| room["root"].as_str() == Some(name)).expect("root present");
            assert_eq!(room["generation"].as_u64(), Some(*generation));
        }
        let worst_line = snapshot.lines.iter().find(|line| line.contains("\\u0001\\u0001")).unwrap();
        assert!(worst_line.len() <= BATCH_MAX);
        assert_eq!(whole.complete["rooms_omitted"].as_u64(), Some(0));
    }

    /// Owner totals equal their rooms plus retained, live reservations are
    /// reported, and export leaves the live receipt and every counter in place.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn owner_room_retained_and_live_totals_agree() {
        use moq_net::stats::{Flow, Reserve};
        let limits = crate::admission::Limits::owner_book_from(&[
            ("MJOLNIR_RELAY_MINT_PER_MIN", "120"),
            ("MJOLNIR_RELAY_MINT_FAIL_PER_MIN", "60"),
            ("MJOLNIR_RELAY_MINT_FAIL_BURST", "10"),
            ("MJOLNIR_RELAY_MINT_INFLIGHT", "4"),
            ("MJOLNIR_RELAY_MINT_INFLIGHT_GLOBAL", "32"),
            ("MJOLNIR_RELAY_MAX_OWNERS", "8"),
            ("MJOLNIR_RELAY_MAX_SESSIONS", "64"),
            ("MJOLNIR_RELAY_MAX_PULLS", "48"),
            ("MJOLNIR_RELAY_INGRESS_BPS", "32000000"),
            ("MJOLNIR_RELAY_EGRESS_BPS", "64000000"),
            ("MJOLNIR_RELAY_BURST_MS", "2000"),
            ("MJOLNIR_RELAY_ROOM_BREAKOUT", "64"),
        ]);
        let enforcer = crate::enforce::Enforcer::start_with_generation(&limits, 77).unwrap();
        let who = bs58::encode([3u8; 32]).into_string();
        let room = |name: &str| format!("t/{who}/{name}");
        let a = enforcer.open(&room("a")).unwrap();
        let b = enforcer.open(&room("b")).unwrap();
        let (account_a, account_b) = (a.account().unwrap(), b.account().unwrap());
        let mut done = enforcer.reserve(account_a, 0, 100, Flow::Egress).unwrap();
        enforcer.settle(done.notice(40).unwrap());
        enforcer.release(done.notice(35).unwrap());
        enforcer.park(done.notice(25).unwrap());
        let mut ingress = enforcer.reserve(account_b, 0, 30, Flow::Ingress).unwrap();
        enforcer.commit(ingress.notice(30).unwrap());
        drop(b);
        // After B's hold drops, a late reserve goes to retained.
        let mut late = enforcer.reserve(account_b, 30, 12, Flow::Ingress).unwrap();
        enforcer.commit(late.notice(12).unwrap());
        // One reservation stays live across the export.
        let mut live = enforcer.reserve(account_a, 100, 50, Flow::Egress).unwrap();
        enforcer.settle(live.notice(10).unwrap());
        let before = enforcer.owner_view(&who).unwrap();

        let exporter = Exporter::new(Arc::clone(&enforcer));
        let snapshot = exporter.build().await.unwrap();
        assert_eq!(snapshot.process_generation, 77);
        let whole = assemble(&snapshot);
        assert_eq!(enforcer.owner_view(&who).unwrap(), before, "export changed counters");
        let owner = &whole.owners[0];
        let field = |name: &str| owner[name].as_u64().unwrap();
        let mut sum = [0u64; 3];
        for flows in whole.rooms.iter().flat_map(|room| [flow(&room["ingress"]), flow(&room["egress"])])
            .chain([flow(&owner["retained_ingress"]), flow(&owner["retained_egress"])])
        {
            sum[0] += flows.settled;
            sum[1] += flows.released;
            sum[2] += flows.parked;
        }
        assert_eq!(sum, [field("settled"), field("released"), field("parked")]);
        assert_eq!((field("settled"), field("released"), field("parked")), (92, 35, 25));
        assert_eq!((field("live"), field("live_receipts")), (40, 1));
        assert_eq!(field("reserved"), field("settled") + field("released") + field("live") + field("parked"));
        assert_eq!(whole.complete["live_bytes"].as_u64(), Some(40));
        assert_eq!(owner["retained_ingress"], serde_json::json!([12, 0, 0]));
        // The live receipt still settles after the export.
        enforcer.settle(live.notice(40).unwrap());
        assert_eq!(enforcer.owner_view(&who).unwrap().totals.live_outstanding, 0);
        drop(a);
    }

    #[test]
    fn assembler_rejects_partial_mixed_duplicate_and_unmarked_sequences() {
        let book = book(512);
        for o in 0..400 {
            book.admit(&owner_bytes(o)).unwrap();
        }
        let first = construct(&book, 1, 0).unwrap();
        let second = construct(&book, 2, 0).unwrap();
        assert!(first.lines.len() >= 4, "{} batches", first.lines.len());
        let n = first.lines.len();
        let feed = |lines: Vec<&String>| {
            let mut assembler = Assembler::default();
            let mut last = Ok(None);
            for line in lines {
                last = assembler.push(line);
                if last.is_err() {
                    return last.map(|_| ());
                }
            }
            match last {
                Ok(Some(_)) => Ok(()),
                Ok(None) => Err(Reject::Incomplete),
                Err(err) => Err(err),
            }
        };
        assert_eq!(feed(first.lines.iter().collect()), Ok(()));
        // Missing a middle batch: the marker arrives with a hole.
        let mut holed: Vec<&String> = first.lines.iter().collect();
        holed.remove(1);
        assert_eq!(feed(holed), Err(Reject::Incomplete));
        // Mixed snapshots: batch 1 of snapshot 2 inside snapshot 1.
        let mut mixed: Vec<&String> = first.lines.iter().collect();
        mixed[1] = &second.lines[1];
        assert_eq!(feed(mixed), Err(Reject::Mixed));
        // Mixed generation.
        let other = book_with_generation(43, 400);
        let mut regen: Vec<&String> = first.lines.iter().collect();
        regen[2] = &other.lines[2];
        assert_eq!(feed(regen), Err(Reject::Mixed));
        // Duplicate batch.
        let mut dup: Vec<&String> = first.lines.iter().collect();
        dup.insert(2, &first.lines[1]);
        assert_eq!(feed(dup), Err(Reject::Duplicate));
        // No completion marker.
        assert_eq!(feed(first.lines[..n - 1].iter().collect()), Err(Reject::Incomplete));
        // A sequence that does not start at batch 0.
        assert_eq!(feed(first.lines[1..].iter().collect()), Err(Reject::Incomplete));
        // A marker line with its owner count tampered.
        let forged = first.lines[n - 1].replace("\"owners\":400", "\"owners\":401");
        let mut tampered: Vec<&String> = first.lines[..n - 1].iter().collect();
        tampered.push(&forged);
        assert_eq!(feed(tampered), Err(Reject::Incomplete));
        assert_eq!(feed(vec![&"{\"format\":1}".to_string()]), Err(Reject::Header));
        assert_eq!(feed(vec![&"not json".to_string()]), Err(Reject::NotJson));
    }

    fn book_with_generation(generation: u64, owners: u32) -> Snapshot {
        let book = OwnerBook::with_owner_cap(512, generation).unwrap();
        for o in 0..owners {
            book.admit(&owner_bytes(o)).unwrap();
        }
        construct(&book, 1, 0).unwrap()
    }

    #[test]
    fn restart_generation_moves_forward_and_survives_a_bad_record() {
        let dir = tempfile::tempdir().unwrap();
        let first = next_process_generation(dir.path());
        let second = next_process_generation(dir.path());
        assert!(second > first);
        std::fs::write(dir.path().join("owner-book-generation"), "garbage").unwrap();
        let third = next_process_generation(dir.path());
        assert!(third >= first, "{third} < {first}");
        let future = u64::MAX - 10;
        std::fs::write(dir.path().join("owner-book-generation"), format!("{future}")).unwrap();
        assert_eq!(next_process_generation(dir.path()), future + 1);
        std::fs::write(dir.path().join("owner-book-generation"), format!("{}", u64::MAX)).unwrap();
        let fallback = next_process_generation(dir.path());
        assert!(fallback < u64::MAX && fallback >= first);
        // A restarted book has a new generation and zero rows.
        let old = OwnerBook::with_owner_cap(4, first).unwrap();
        old.admit(&owner_bytes(1)).unwrap();
        let new = OwnerBook::with_owner_cap(4, second).unwrap();
        let snapshot = construct(&new, 1, 0).unwrap();
        let whole = assemble(&snapshot);
        assert_eq!(whole.process_generation, second);
        assert!(whole.owners.is_empty());
    }

    struct Collect {
        lines: Mutex<Vec<String>>,
        delay: Duration,
        fail_at: Option<usize>,
    }

    impl Collect {
        fn new(delay: Duration, fail_at: Option<usize>) -> Arc<Self> {
            Arc::new(Self { lines: Mutex::new(Vec::new()), delay, fail_at })
        }
        fn count(&self) -> usize {
            self.lines.lock().unwrap().len()
        }
    }

    impl Sink for Collect {
        fn write(&self, line: &str) -> std::io::Result<()> {
            std::thread::sleep(self.delay);
            let mut lines = self.lines.lock().unwrap();
            if Some(lines.len()) == self.fail_at {
                return Err(std::io::Error::other("refused"));
            }
            lines.push(line.to_string());
            Ok(())
        }
    }

    fn small_enforcer() -> Arc<crate::enforce::Enforcer> {
        let limits = crate::admission::Limits::owner_book_from(&[
            ("MJOLNIR_RELAY_MINT_PER_MIN", "120"),
            ("MJOLNIR_RELAY_MINT_FAIL_PER_MIN", "60"),
            ("MJOLNIR_RELAY_MINT_FAIL_BURST", "10"),
            ("MJOLNIR_RELAY_MINT_INFLIGHT", "4"),
            ("MJOLNIR_RELAY_MINT_INFLIGHT_GLOBAL", "32"),
            ("MJOLNIR_RELAY_MAX_OWNERS", "512"),
            ("MJOLNIR_RELAY_MAX_SESSIONS", "4"),
            ("MJOLNIR_RELAY_MAX_PULLS", "4"),
            ("MJOLNIR_RELAY_INGRESS_BPS", "32000000"),
            ("MJOLNIR_RELAY_EGRESS_BPS", "64000000"),
            ("MJOLNIR_RELAY_BURST_MS", "2000"),
            ("MJOLNIR_RELAY_ROOM_BREAKOUT", "64"),
        ]);
        let enforcer = crate::enforce::Enforcer::start_with_generation(&limits, 5).unwrap();
        for o in 0..300u32 {
            enforcer.book().admit(&owner_bytes(o)).unwrap();
        }
        enforcer
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn failing_and_slow_writers_drop_the_rest_once_and_stay_bounded() {
        let enforcer = small_enforcer();
        let exporter = Exporter::new(Arc::clone(&enforcer));
        let before = enforcer.book().copy_rows(|_| true).unwrap();
        // Failing writer: the third write errors, the rest is dropped.
        let failing = Collect::new(Duration::ZERO, Some(2));
        let snapshot = exporter.build().await.unwrap();
        assert!(snapshot.lines.len() > 3);
        let sink: Arc<dyn Sink> = failing.clone();
        assert!(!exporter.transmit(&sink, snapshot, Duration::from_secs(2)).await);
        assert_eq!(failing.count(), 2);
        assert_eq!(exporter.export_failures(), 1);
        // Slow writer: the first write outlives the bound; the snapshot is dropped.
        let slow = Collect::new(Duration::from_millis(400), None);
        let sink: Arc<dyn Sink> = slow.clone();
        let snapshot = exporter.build().await.unwrap();
        let started = Instant::now();
        assert!(!exporter.transmit(&sink, snapshot, Duration::from_millis(50)).await);
        assert!(started.elapsed() < Duration::from_millis(300));
        assert_eq!(exporter.export_failures(), 2);
        // While that write is still stuck, the next snapshot is not started.
        let snapshot = exporter.build().await.unwrap();
        assert!(!exporter.transmit(&sink, snapshot, Duration::from_millis(50)).await);
        assert_eq!(exporter.export_failures(), 3);
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(slow.count(), 1, "only the stuck first write landed");
        // Once it returned, a fast writer goes through whole.
        let fast = Collect::new(Duration::ZERO, None);
        let sink: Arc<dyn Sink> = fast.clone();
        let snapshot = exporter.build().await.unwrap();
        let lines = snapshot.lines.len();
        assert!(exporter.transmit(&sink, snapshot, Duration::from_secs(2)).await);
        assert_eq!(fast.count(), lines);
        let mut assembler = Assembler::default();
        let whole = fast.lines.lock().unwrap().iter().filter_map(|line| assembler.push(line).unwrap()).last().unwrap();
        assert_eq!(whole.complete["export_failures"].as_u64(), Some(3));
        assert_eq!(enforcer.book().copy_rows(|_| true).unwrap(), before, "export changed the book");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn backpressure_keeps_two_newest_and_counts_each_drop() {
        let exporter = Exporter::new(small_enforcer());
        for _ in 0..5 {
            let snapshot = exporter.build().await.unwrap();
            exporter.enqueue(snapshot);
        }
        assert_eq!(exporter.pending(), PENDING);
        assert_eq!(exporter.export_failures(), 3);
        let ids: Vec<u64> = std::iter::from_fn(|| exporter.dequeue()).map(|s| s.snapshot_id).collect();
        assert_eq!(ids, vec![4, 5]);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn snapshot_id_exhaustion_fails_closed() {
        let exporter = Exporter::new(small_enforcer());
        exporter.set_next_id(Some(u64::MAX));
        assert_eq!(exporter.build().await.unwrap().snapshot_id, u64::MAX);
        assert!(exporter.build().await.is_none());
        assert!(exporter.build().await.is_none());
        assert_eq!(exporter.export_failures(), 2);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn periodic_and_final_exports_are_complete_and_bounded() {
        let exporter = Exporter::new(small_enforcer());
        let sink = Collect::new(Duration::ZERO, None);
        let stop = tokio_util::sync::CancellationToken::new();
        let tasks = exporter.spawn(sink.clone(), Duration::from_millis(40), Duration::from_secs(1), stop.clone());
        tokio::time::sleep(Duration::from_millis(250)).await;
        stop.cancel();
        for task in tasks {
            task.await.unwrap();
        }
        assert!(exporter.final_export(sink.clone(), Duration::from_secs(2)).await);
        let lines = sink.lines.lock().unwrap().clone();
        let mut assembler = Assembler::default();
        let wholes: Vec<Assembled> = lines.iter().filter_map(|line| assembler.push(line).unwrap()).collect();
        assert!(wholes.len() >= 3, "{} snapshots", wholes.len());
        assert!(wholes.windows(2).all(|w| w[0].snapshot_id < w[1].snapshot_id));
        assert!(wholes.iter().all(|w| w.process_generation == 5 && w.owners.len() == 300));
        assert_eq!(exporter.export_failures(), 0);

        // A hung writer: the final export gives up at its deadline.
        let hung = Collect::new(Duration::from_secs(2), None);
        let started = Instant::now();
        assert!(!exporter.final_export(hung, Duration::from_millis(200)).await);
        assert!(started.elapsed() < Duration::from_secs(1), "final export waited {:?}", started.elapsed());
        assert!(exporter.export_failures() >= 1);
    }
}
