//! Owner-book snapshot export for phase `owner_book`. Default off.
//!
//! Design: parent `design.md` "Export" and spec "Export is a bounded snapshot" /
//! "Whole export snapshots are bounded and identifiable". Best-effort, not a
//! ledger and not durable delivery. No cryptographic integrity is claimed:
//! identifiers and counts detect loss and mixing, not deliberate rewriting.
//!
//! - **Memory.** [`construct`] holds one 16 MiB [`BUDGET`] of real heap: the
//!   copy (exact-capacity vectors and one root arena, [`BookCopy::allocated`]),
//!   the encoded buffer (allocated once at its exact length), the batch plan,
//!   and a fixed scratch reserve for per-item temporaries. Room detail is
//!   admitted against worst-case costs before anything is copied; the owner
//!   section (4096 × 1 KiB) is reserved first. The copy is freed before the
//!   snapshot is returned, so a completed snapshot is one buffer plus offsets.
//!   No `serde_json::Value` is built; rows serialize straight into the buffer.
//! - **Batches.** JSON lines of at most [`BATCH_MAX`] (32 KiB, under the 4 MiB
//!   contract, one journald entry). Each carries `process_generation`,
//!   `snapshot_id`, `batch_index`, `total_batches`; the last is the marker.
//! - **Output.** [`LineOut`]: one OS thread owns stdout (the journal, through
//!   the unit) for ordinary log lines and export batches alike, and writes whole
//!   lines one at a time, so they never interleave. Nothing else writes fd 1 and
//!   no caller takes a lock the writer holds across a syscall. Log events are
//!   offered without blocking into a bounded queue (dropped and counted when
//!   full, `carry/export-output.md`); an export batch waits, async and bounded,
//!   for its one slot and its write. A failed write marks the output broken.
//!   The writer is not a tokio blocking task: runtime teardown does not wait
//!   for it and process exit ends it even inside a blocked `write(2)`.
//! - **Accounting.** A [`Snapshot`] armed by the exporter adds one to
//!   `export_failures` when it is dropped without being fully written, whatever
//!   path drops it (backpressure, write failure, timeout, cancellation,
//!   shutdown). Build failures count once directly. Book counters, debt, and
//!   live receipts are never changed by export.
//! - **Shutdown.** [`Exporter::shutdown`] closes the pipeline, stops and joins
//!   the periodic tasks, then sends what is pending and one final snapshot, all
//!   within one deadline. It never waits for a blocked write past the deadline.
//! - **Identity.** [`next_process_generation`] is locked, durable, and fails
//!   closed; without it export does not start.
//! - **Consumers.** [`Assembler`] validates typed batches in order, with fixed
//!   limits checked before decoded data is retained.

use std::collections::VecDeque;
use std::io::{self, Write};
use std::os::fd::RawFd;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::owner_book::{BookCopy, FlowBytes, OwnerBook, OwnerCopy, RoomCopy, MAX_OWNERS, ROOT_BYTES, ROOT_SLOTS};

/// Whole construction budget, real heap bytes.
pub const BUDGET: usize = 16 * 1024 * 1024;
/// Whole encoded snapshot cap.
pub const ENCODED_MAX: usize = 16 * 1024 * 1024;
/// Contract cap for one batch, headers included.
pub const BATCH_CONTRACT_MAX: usize = 4 * 1024 * 1024;
/// Batch size used: one journald entry under its default 48 KiB `LineMax`.
pub const BATCH_MAX: usize = 32 * 1024;
/// Reserved per possible owner: its copy plus its encoded row and comma.
pub const OWNER_COST: usize = 1024;
/// Encoded owner row bound, checked at maximum field width.
pub const OWNER_ENC_MAX: usize = OWNER_COST - std::mem::size_of::<OwnerCopy>() - 1;
/// Batch header and framing bound.
const HEADER_MAX: usize = 256;
/// Completion marker line bound.
const MARKER_MAX: usize = 1024;
/// Room fields besides the root string, encoded, upper bound.
const ROOM_FIELDS_MAX: usize = 512;
/// Items per batch leave room for the header.
const ITEM_LIMIT: usize = BATCH_MAX - HEADER_MAX;
/// Packing flushes only when the next item does not fit, so two consecutive
/// batches always exceed `ITEM_LIMIT` together.
pub const MAX_BATCHES: usize = 2 * ENCODED_MAX / ITEM_LIMIT + 3;
/// Per-item temporaries (a lossy root copy, serializer state).
const SCRATCH: usize = 64 * 1024;
/// Pending completed snapshots.
pub const PENDING: usize = 2;
/// Prefix of every exported line in the log.
pub const LINE_PREFIX: &str = "owner_book_export ";
/// Format version in every line.
pub const FORMAT: u64 = 1;
/// Decoded rows an [`Assembler`] may hold.
pub const DECODED_MAX: usize = 16 * 1024 * 1024;

const _: () = assert!(BATCH_MAX <= BATCH_CONTRACT_MAX);
const _: () = assert!(MAX_OWNERS * OWNER_COST <= 4 * 1024 * 1024);
const _: () = assert!(room_enc_max(ROOT_BYTES) + HEADER_MAX <= BATCH_MAX);

/// Worst-case encoded room row with its comma: every root byte escapes to six.
pub const fn room_enc_max(root_len: usize) -> usize {
    6 * root_len + ROOM_FIELDS_MAX + 1
}

/// Worst-case real heap cost of one admitted room: its copy, its arena bytes,
/// and its encoded row.
pub const fn room_cost(root_len: usize) -> usize {
    std::mem::size_of::<RoomCopy>() + root_len + room_enc_max(root_len)
}

/// Fixed reserve outside room detail.
const fn fixed_reserve() -> usize {
    MAX_OWNERS * OWNER_COST
        + MAX_BATCHES * (HEADER_MAX + std::mem::size_of::<(u32, u32)>() + std::mem::size_of::<u32>())
        + MARKER_MAX
        + SCRATCH
}

#[derive(Serialize)]
struct OwnerOut<'a> {
    owner: &'a str,
    account: u64,
    reserved: u64,
    settled: u64,
    released: u64,
    live: u64,
    live_receipts: u32,
    parked: u64,
    parked_receipts: u32,
    ingress_residue: u64,
    egress_residue: u64,
    rooms_collapsed: u64,
    retained_ingress: [u64; 3],
    retained_egress: [u64; 3],
    sessions: u32,
    rooms: u32,
}

#[derive(Serialize)]
struct RoomOut<'a> {
    account: u64,
    slot: u32,
    generation: u64,
    root: &'a str,
    ingress: [u64; 3],
    egress: [u64; 3],
    sessions: u32,
}

/// One owner summary as a consumer reads it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnerRow {
    pub owner: String,
    pub account: u64,
    pub reserved: u64,
    pub settled: u64,
    pub released: u64,
    pub live: u64,
    pub live_receipts: u32,
    pub parked: u64,
    pub parked_receipts: u32,
    pub ingress_residue: u64,
    pub egress_residue: u64,
    pub rooms_collapsed: u64,
    pub retained_ingress: [u64; 3],
    pub retained_egress: [u64; 3],
    pub sessions: u32,
    pub rooms: u32,
}

/// One room detail row as a consumer reads it. Flows are `[settled, released, parked]`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoomRow {
    pub account: u64,
    pub slot: u32,
    pub generation: u64,
    pub root: String,
    pub ingress: [u64; 3],
    pub egress: [u64; 3],
    pub sessions: u32,
}

/// The completion marker.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Complete {
    pub owners: u64,
    pub max_owners: u64,
    pub owner_table_full: bool,
    pub rooms: u64,
    pub rooms_omitted: u64,
    pub room_bytes_omitted: u64,
    pub live_receipts: u64,
    pub live_bytes: u64,
    pub parked_receipts: u64,
    pub parked_bytes: u64,
    pub export_failures: u64,
}

fn flow(f: FlowBytes) -> [u64; 3] {
    [f.settled, f.released, f.parked]
}

/// A completed snapshot: one buffer of batch lines and their end offsets.
pub struct Snapshot {
    pub process_generation: u64,
    pub snapshot_id: u64,
    buf: Vec<u8>,
    ends: Vec<u32>,
    /// Peak heap accounted during construction.
    pub peak_accounted: usize,
    failures: Option<Arc<AtomicU64>>,
    sent: bool,
}

impl Snapshot {
    pub fn lines(&self) -> impl Iterator<Item = &[u8]> + '_ {
        let mut start = 0usize;
        self.ends.iter().map(move |&end| {
            let line = &self.buf[start..end as usize];
            start = end as usize;
            line
        })
    }

    pub fn line_count(&self) -> usize {
        self.ends.len()
    }

    pub fn encoded_len(&self) -> usize {
        self.buf.len()
    }

    /// Heap held by this completed snapshot, from capacities.
    pub fn allocated(&self) -> usize {
        self.buf.capacity() + self.ends.capacity() * std::mem::size_of::<u32>()
    }

    fn arm(&mut self, failures: &Arc<AtomicU64>) {
        self.failures = Some(Arc::clone(failures));
    }
}

impl Drop for Snapshot {
    fn drop(&mut self) {
        if let (false, Some(failures)) = (self.sent, &self.failures) {
            add_one(failures);
        }
    }
}

fn add_one(counter: &AtomicU64) {
    let _ = counter.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| Some(n.saturating_add(1)));
}

#[derive(Debug, PartialEq, Eq)]
pub enum ExportError {
    Book,
    Budget,
    Encode,
    IdExhausted,
}

/// Copy the book within the room budget and encode one snapshot. Does not
/// change the book. The copy is freed before returning.
pub fn construct(book: &OwnerBook, snapshot_id: u64, export_failures: u64) -> Result<Snapshot, ExportError> {
    let mut left = BUDGET - fixed_reserve();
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

/// Counts bytes without storing them.
struct Count(usize);

impl Write for Count {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0 += buf.len();
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Appends into a buffer that must not grow.
struct Fixed<'a>(&'a mut Vec<u8>);

impl Write for Fixed<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.0.len() + buf.len() > self.0.capacity() {
            return Err(io::Error::other("export buffer would grow"));
        }
        self.0.extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn write_owner<W: Write>(w: &mut W, owner: &OwnerCopy) -> io::Result<()> {
    let mut text = [0u8; 64];
    let n = bs58::encode(owner.owner).onto(&mut text[..]).map_err(io::Error::other)?;
    let owner_text = std::str::from_utf8(&text[..n]).map_err(io::Error::other)?;
    serde_json::to_writer(
        w,
        &OwnerOut {
            owner: owner_text,
            account: owner.account,
            reserved: owner.totals.reserved,
            settled: owner.totals.settled,
            released: owner.totals.terminally_released,
            live: owner.totals.live_outstanding,
            live_receipts: owner.live_receipts,
            parked: owner.totals.parked_debt,
            parked_receipts: owner.parked_receipts,
            ingress_residue: owner.ingress_residue,
            egress_residue: owner.egress_residue,
            rooms_collapsed: owner.rooms_collapsed,
            retained_ingress: flow(owner.retained.ingress),
            retained_egress: flow(owner.retained.egress),
            sessions: owner.sessions,
            rooms: owner.rooms,
        },
    )
    .map_err(io::Error::other)
}

fn write_room<W: Write>(w: &mut W, copy: &BookCopy, room: &RoomCopy) -> io::Result<()> {
    let root = String::from_utf8_lossy(copy.root(room));
    serde_json::to_writer(
        w,
        &RoomOut {
            account: room.account,
            slot: room.slot,
            generation: room.generation,
            root: &root,
            ingress: flow(room.bytes.ingress),
            egress: flow(room.bytes.egress),
            sessions: room.sessions,
        },
    )
    .map_err(io::Error::other)
}

fn item_len(write: impl FnOnce(&mut Count) -> io::Result<()>) -> io::Result<usize> {
    let mut count = Count(0);
    write(&mut count)?;
    Ok(count.0)
}

/// One pass over the plan. With [`Count`] it measures, with [`Fixed`] it writes.
fn emit<W: Write>(
    w: &mut W,
    copy: &BookCopy,
    plan: &[(u32, u32)],
    id: u64,
    complete: &Complete,
    mut end_line: impl FnMut(&mut W),
) -> io::Result<()> {
    let total = plan.len() + 1;
    let owners = copy.owners.len();
    let mut item = 0usize;
    for (index, &(_, end)) in plan.iter().enumerate() {
        let end = end as usize;
        write!(
            w,
            "{{\"format\":{FORMAT},\"units\":\"bytes\",\"process_generation\":{},\"snapshot_id\":{id},\"batch_index\":{index},\"total_batches\":{total},\"owners\":[",
            copy.generation
        )?;
        let mut first = true;
        while item < end.min(owners) {
            if !first {
                w.write_all(b",")?;
            }
            write_owner(w, &copy.owners[item])?;
            first = false;
            item += 1;
        }
        w.write_all(b"],\"rooms\":[")?;
        first = true;
        while item < end {
            if !first {
                w.write_all(b",")?;
            }
            write_room(w, copy, &copy.rooms[item - owners])?;
            first = false;
            item += 1;
        }
        w.write_all(b"]}")?;
        end_line(w);
    }
    write!(
        w,
        "{{\"format\":{FORMAT},\"units\":\"bytes\",\"process_generation\":{},\"snapshot_id\":{id},\"batch_index\":{},\"total_batches\":{total},\"complete\":",
        copy.generation,
        total - 1
    )?;
    serde_json::to_writer(&mut *w, complete).map_err(io::Error::other)?;
    w.write_all(b"}")?;
    end_line(w);
    Ok(())
}

/// Encode a copy as batch lines, measuring before allocating. Fails instead of
/// exceeding a bound.
pub fn encode(copy: &BookCopy, snapshot_id: u64, export_failures: u64) -> Result<Snapshot, ExportError> {
    let owners = copy.owners.len();
    let items = owners + copy.rooms.len();
    // Plan: (start item, end item) per batch, sized before it is filled.
    let mut plan: Vec<(u32, u32)> = Vec::new();
    plan.try_reserve_exact(MAX_BATCHES).map_err(|_| ExportError::Budget)?;
    let (mut start, mut used) = (0usize, 0usize);
    for i in 0..items {
        let len = if i < owners {
            let len = item_len(|w| write_owner(w, &copy.owners[i])).map_err(|_| ExportError::Encode)?;
            if len > OWNER_ENC_MAX {
                return Err(ExportError::Budget);
            }
            len
        } else {
            let room = &copy.rooms[i - owners];
            let len = item_len(|w| write_room(w, copy, room)).map_err(|_| ExportError::Encode)?;
            if len + 1 > room_enc_max(copy.root(room).len()) {
                return Err(ExportError::Budget);
            }
            len
        };
        if used > 0 && used + 1 + len > ITEM_LIMIT {
            if plan.len() + 1 >= MAX_BATCHES {
                return Err(ExportError::Budget);
            }
            plan.push((start as u32, i as u32));
            start = i;
            used = 0;
        }
        used += len + usize::from(used > 0);
    }
    if items > start {
        plan.push((start as u32, items as u32));
    }
    let complete = Complete {
        owners: owners as u64,
        max_owners: copy.max_owners as u64,
        owner_table_full: owners >= copy.max_owners,
        rooms: copy.rooms.len() as u64,
        rooms_omitted: copy.rooms_omitted,
        room_bytes_omitted: copy.room_bytes_omitted,
        live_receipts: copy.live_receipts,
        live_bytes: copy.live_bytes,
        parked_receipts: copy.parked_receipts,
        parked_bytes: copy.parked_bytes,
        export_failures,
    };
    // Measure exactly, check the whole budget, then allocate once.
    let mut count = Count(0);
    let mut longest = (0usize, 0usize);
    emit(&mut count, copy, &plan, snapshot_id, &complete, |c| {
        longest = (longest.0.max(c.0 - longest.1), c.0);
    })
    .map_err(|_| ExportError::Encode)?;
    let total = count.0;
    let lines = plan.len() + 1;
    let peak = copy.allocated()
        + total
        + plan.capacity() * std::mem::size_of::<(u32, u32)>()
        + lines * std::mem::size_of::<u32>()
        + SCRATCH;
    if total > ENCODED_MAX || longest.0 > BATCH_MAX || peak > BUDGET {
        return Err(ExportError::Budget);
    }
    let mut buf = Vec::new();
    buf.try_reserve_exact(total).map_err(|_| ExportError::Budget)?;
    let capacity = buf.capacity();
    let mut ends: Vec<u32> = Vec::new();
    ends.try_reserve_exact(lines).map_err(|_| ExportError::Budget)?;
    emit(&mut Fixed(&mut buf), copy, &plan, snapshot_id, &complete, |f| ends.push(f.0.len() as u32))
        .map_err(|_| ExportError::Encode)?;
    if buf.len() != total || buf.capacity() != capacity || ends.len() != lines {
        return Err(ExportError::Encode);
    }
    Ok(Snapshot {
        process_generation: copy.generation,
        snapshot_id,
        buf,
        ends,
        peak_accounted: peak,
        failures: None,
        sent: false,
    })
}

// ---------------------------------------------------------------------------
// Output

/// Most bytes of ordinary log lines waiting for the writer.
pub const LOG_QUEUE_BYTES: usize = 1024 * 1024;
/// Most entries (log lines and the one export line) waiting for the writer.
pub const LINE_SLOTS: usize = 4096;
/// Longest ordinary log line; a longer event is cut and newline-terminated.
pub const LOG_LINE_MAX: usize = 16 * 1024;

/// Write all of `bytes` to `fd` with `write(2)`. A partial write followed by an
/// error is an error.
fn write_fd(fd: RawFd, mut bytes: &[u8]) -> io::Result<()> {
    while !bytes.is_empty() {
        // SAFETY: `bytes` is a valid slice; `fd` is borrowed, not closed here.
        let n = unsafe { libc::write(fd, bytes.as_ptr().cast(), bytes.len()) };
        if n < 0 {
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(err);
        }
        if n == 0 {
            return Err(io::Error::new(io::ErrorKind::WriteZero, "write returned 0"));
        }
        bytes = &bytes[n as usize..];
    }
    Ok(())
}

/// Where whole lines go. Called only on the [`LineOut`] writer thread, one
/// complete line per call.
pub trait Sink: Send + 'static {
    fn write_line(&mut self, line: &[u8]) -> io::Result<()>;
}

/// A borrowed descriptor written with blocking `write(2)`. Only the writer
/// thread calls it, so no lock is needed and no caller waits on it.
pub struct FdSink {
    fd: RawFd,
}

impl FdSink {
    /// The relay's stdout. The unit sends it to the journal.
    pub fn stdout() -> Self {
        Self { fd: libc::STDOUT_FILENO }
    }

    /// Any descriptor that outlives the writer thread.
    pub fn new(fd: RawFd) -> Self {
        Self { fd }
    }
}

impl Sink for FdSink {
    fn write_line(&mut self, line: &[u8]) -> io::Result<()> {
        write_fd(self.fd, line)
    }
}

enum Entry {
    Log(Vec<u8>),
    Export(Vec<u8>, tokio::sync::oneshot::Sender<io::Result<()>>),
}

#[derive(Debug, PartialEq, Eq)]
enum Sent {
    Written,
    Failed,
    Late,
}

#[cfg(test)]
static WRITERS_SPAWNED: AtomicU64 = AtomicU64::new(0);

/// The relay's one writer for stdout: ordinary log lines and export batches.
/// See `carry/export-output.md`. Logging never blocks; export waits without a
/// lock; the thread writes whole lines one at a time.
pub struct LineOut {
    tx: std::sync::mpsc::SyncSender<Entry>,
    /// Entries handed off and not yet written.
    queued: Arc<AtomicU64>,
    log_bytes: Arc<std::sync::atomic::AtomicUsize>,
    dropped: Arc<AtomicU64>,
    /// An export line is queued or being written.
    export_busy: Arc<AtomicBool>,
    broken: Arc<AtomicBool>,
    idle: Arc<tokio::sync::Notify>,
    turn: tokio::sync::Mutex<()>,
}

impl LineOut {
    /// Start the writer thread that owns `sink` for the life of the process.
    pub fn spawn(mut sink: Box<dyn Sink>) -> io::Result<Arc<Self>> {
        let (tx, rx) = std::sync::mpsc::sync_channel::<Entry>(LINE_SLOTS);
        let queued = Arc::new(AtomicU64::new(0));
        let log_bytes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let dropped = Arc::new(AtomicU64::new(0));
        let export_busy = Arc::new(AtomicBool::new(false));
        let broken = Arc::new(AtomicBool::new(false));
        let idle = Arc::new(tokio::sync::Notify::new());
        let (q, lb, dr, eb, br, id) = (
            Arc::clone(&queued),
            Arc::clone(&log_bytes),
            Arc::clone(&dropped),
            Arc::clone(&export_busy),
            Arc::clone(&broken),
            Arc::clone(&idle),
        );
        std::thread::Builder::new().name("relay-out".into()).spawn(move || {
            let mut reported = 0u64;
            let mut write = |sink: &mut Box<dyn Sink>, line: &[u8]| -> io::Result<()> {
                if br.load(Ordering::SeqCst) {
                    return Err(io::Error::other("relay output broken"));
                }
                let result = sink.write_line(line);
                if result.is_err() {
                    br.store(true, Ordering::SeqCst);
                }
                result
            };
            for entry in rx {
                match entry {
                    Entry::Log(line) => {
                        let lost = dr.load(Ordering::SeqCst);
                        if lost > reported {
                            let note = format!("mjolnir-relay: {} log lines dropped (log queue full)\n", lost - reported);
                            reported = lost;
                            let _ = write(&mut sink, note.as_bytes());
                        }
                        let _ = write(&mut sink, &line);
                        lb.fetch_sub(line.len(), Ordering::SeqCst);
                    }
                    Entry::Export(line, done) => {
                        let result = write(&mut sink, &line);
                        drop(line);
                        eb.store(false, Ordering::SeqCst);
                        id.notify_waiters();
                        let _ = done.send(result);
                    }
                }
                q.fetch_sub(1, Ordering::SeqCst);
            }
        })?;
        #[cfg(test)]
        WRITERS_SPAWNED.fetch_add(1, Ordering::SeqCst);
        Ok(Arc::new(Self {
            tx,
            queued,
            log_bytes,
            dropped,
            export_busy,
            broken,
            idle,
            turn: tokio::sync::Mutex::new(()),
        }))
    }

    /// Offer one whole log line. Never blocks: when the queue is full (bytes or
    /// entries) or the output is broken, the line is dropped and counted.
    pub fn log(&self, line: Vec<u8>) {
        let len = line.len();
        if self.broken.load(Ordering::SeqCst)
            || self.log_bytes.fetch_add(len, Ordering::SeqCst) + len > LOG_QUEUE_BYTES
        {
            self.log_bytes.fetch_sub(len, Ordering::SeqCst);
            self.dropped.fetch_add(1, Ordering::SeqCst);
            return;
        }
        self.queued.fetch_add(1, Ordering::SeqCst);
        if self.tx.try_send(Entry::Log(line)).is_err() {
            self.queued.fetch_sub(1, Ordering::SeqCst);
            self.log_bytes.fetch_sub(len, Ordering::SeqCst);
            self.dropped.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// Log lines dropped so far.
    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::SeqCst)
    }

    pub fn broken(&self) -> bool {
        self.broken.load(Ordering::SeqCst)
    }

    /// Wait, on the calling thread, until every queued line was written or
    /// `deadline` passed. Never waits longer. For the end of `main`.
    pub fn flush(&self, deadline: Duration) -> bool {
        let until = std::time::Instant::now() + deadline;
        while self.queued.load(Ordering::SeqCst) > 0 {
            if std::time::Instant::now() >= until {
                return false;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        true
    }

    async fn export_idle(&self, until: Instant) -> bool {
        loop {
            let wait = self.idle.notified();
            tokio::pin!(wait);
            wait.as_mut().enable();
            if !self.export_busy.load(Ordering::SeqCst) {
                return true;
            }
            if tokio::time::timeout_at(until, wait).await.is_err() {
                return !self.export_busy.load(Ordering::SeqCst);
            }
        }
    }

    /// Hand one export line to the writer and wait for it to be written, up to
    /// `until`. At most one export line is queued or in a write at a time.
    async fn export(&self, line: Vec<u8>, until: Instant) -> Sent {
        let Ok(_turn) = tokio::time::timeout_at(until, self.turn.lock()).await else {
            return Sent::Late;
        };
        if self.broken() {
            return Sent::Failed;
        }
        if !self.export_idle(until).await {
            return Sent::Late;
        }
        let (done, result) = tokio::sync::oneshot::channel();
        self.export_busy.store(true, Ordering::SeqCst);
        let mut entry = Entry::Export(line, done);
        loop {
            self.queued.fetch_add(1, Ordering::SeqCst);
            match self.tx.try_send(entry) {
                Ok(()) => break,
                Err(std::sync::mpsc::TrySendError::Full(back)) => {
                    self.queued.fetch_sub(1, Ordering::SeqCst);
                    // Log lines fill the slots; wait for room without blocking a worker.
                    if Instant::now() >= until {
                        self.export_busy.store(false, Ordering::SeqCst);
                        return Sent::Late;
                    }
                    entry = back;
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
                Err(std::sync::mpsc::TrySendError::Disconnected(_)) => {
                    self.queued.fetch_sub(1, Ordering::SeqCst);
                    self.export_busy.store(false, Ordering::SeqCst);
                    return Sent::Failed;
                }
            }
        }
        match tokio::time::timeout_at(until, result).await {
            Ok(Ok(Ok(()))) => Sent::Written,
            Ok(_) => Sent::Failed,
            Err(_) => Sent::Late,
        }
    }

    #[cfg(test)]
    fn export_busy(&self) -> bool {
        self.export_busy.load(Ordering::SeqCst)
    }
}

/// `tracing` writer for the relay: each event becomes one whole line offered to
/// [`LineOut::log`]. Never blocks.
#[derive(Clone)]
pub struct LogWriter {
    out: Arc<LineOut>,
}

impl LogWriter {
    pub fn new(out: Arc<LineOut>) -> Self {
        Self { out }
    }
}

/// One log event's bytes, handed off when the event is done.
pub struct LogGuard {
    out: Arc<LineOut>,
    buf: Vec<u8>,
}

impl Write for LogGuard {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let room = LOG_LINE_MAX.saturating_sub(self.buf.len());
        self.buf.extend_from_slice(&buf[..buf.len().min(room)]);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for LogGuard {
    fn drop(&mut self) {
        if self.buf.is_empty() {
            return;
        }
        if self.buf.last() != Some(&b'\n') {
            if self.buf.len() >= LOG_LINE_MAX {
                self.buf.truncate(LOG_LINE_MAX - 1);
            }
            self.buf.push(b'\n');
        }
        self.out.log(std::mem::take(&mut self.buf));
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for LogWriter {
    type Writer = LogGuard;
    fn make_writer(&'a self) -> LogGuard {
        LogGuard { out: Arc::clone(&self.out), buf: Vec::new() }
    }
}

// ---------------------------------------------------------------------------
// Pipeline

/// Snapshot pipeline. See the module docs.
pub struct Exporter {
    enforcer: Arc<crate::enforce::Enforcer>,
    failures: Arc<AtomicU64>,
    sent: AtomicU64,
    next_id: Mutex<Option<u64>>,
    pending: Mutex<VecDeque<Snapshot>>,
    ready: tokio::sync::Notify,
    out: Arc<LineOut>,
    batch_timeout: Duration,
    closed: AtomicBool,
    stop: CancellationToken,
    tasks: Mutex<Vec<tokio::task::JoinHandle<()>>>,
}

impl Exporter {
    /// An exporter with its writer thread and no periodic tasks.
    pub fn new(enforcer: Arc<crate::enforce::Enforcer>, out: Arc<LineOut>, batch_timeout: Duration) -> Arc<Self> {
        Arc::new(Self {
            enforcer,
            failures: Arc::new(AtomicU64::new(0)),
            sent: AtomicU64::new(0),
            next_id: Mutex::new(Some(1)),
            pending: Mutex::new(VecDeque::with_capacity(PENDING)),
            ready: tokio::sync::Notify::new(),
            out,
            batch_timeout,
            closed: AtomicBool::new(false),
            stop: CancellationToken::new(),
            tasks: Mutex::new(Vec::new()),
        })
    }

    /// [`Self::new`] plus the periodic builder and the sender.
    pub fn start(
        enforcer: Arc<crate::enforce::Enforcer>,
        out: Arc<LineOut>,
        period: Duration,
        batch_timeout: Duration,
    ) -> Arc<Self> {
        let this = Self::new(enforcer, out, batch_timeout);
        let builder = {
            let this = Arc::clone(&this);
            tokio::spawn(async move {
                let mut ticks = tokio::time::interval_at(Instant::now() + period, period);
                ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                loop {
                    tokio::select! {
                        () = this.stop.cancelled() => return,
                        _ = ticks.tick() => {}
                    }
                    if let Some(snapshot) = this.build().await {
                        this.enqueue(snapshot);
                    }
                }
            })
        };
        let sender = {
            let this = Arc::clone(&this);
            tokio::spawn(async move {
                loop {
                    // Take a snapshot only once the writer can start it. While the
                    // writer is busy, pending stays bounded by backpressure.
                    tokio::select! {
                        () = this.stop.cancelled() => return,
                        _ = this.out.export_idle(Instant::now() + Duration::from_secs(3600)) => {}
                    }
                    let Some(snapshot) = this.dequeue() else {
                        tokio::select! {
                            () = this.stop.cancelled() => return,
                            () = this.ready.notified() => {}
                        }
                        continue;
                    };
                    tokio::select! {
                        () = this.stop.cancelled() => return,
                        _ = this.transmit(snapshot, None) => {}
                    }
                }
            })
        };
        if let Ok(mut tasks) = this.tasks.lock() {
            tasks.push(builder);
            tasks.push(sender);
        }
        this
    }

    pub fn export_failures(&self) -> u64 {
        self.failures.load(Ordering::SeqCst)
    }

    pub fn snapshots_sent(&self) -> u64 {
        self.sent.load(Ordering::SeqCst)
    }

    /// Snapshot ids handed out so far.
    pub fn snapshots_issued(&self) -> u64 {
        match self.next_id.lock().map(|next| *next) {
            Ok(Some(next)) => next - 1,
            _ => u64::MAX,
        }
    }

    pub fn pending(&self) -> usize {
        self.pending.lock().map(|queue| queue.len()).unwrap_or(0)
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

    /// Build one snapshot on a blocking thread. The snapshot is armed there, so
    /// it counts once if it is discarded on any path. `None` counted once.
    pub async fn build(self: &Arc<Self>) -> Option<Snapshot> {
        let Some(id) = self.take_id() else {
            add_one(&self.failures);
            return None;
        };
        let failures = Arc::clone(&self.failures);
        let enforcer = Arc::clone(&self.enforcer);
        let built = tokio::task::spawn_blocking(move || {
            let mut snapshot = construct(enforcer.book(), id, failures.load(Ordering::SeqCst));
            match snapshot.as_mut() {
                Ok(snapshot) => snapshot.arm(&failures),
                Err(_) => add_one(&failures),
            }
            snapshot
        })
        .await;
        match built {
            Ok(Ok(snapshot)) => Some(snapshot),
            Ok(Err(_)) => None,
            Err(_) => {
                add_one(&self.failures);
                None
            }
        }
    }

    /// Queue a completed snapshot. A full queue drops the oldest (counted by its
    /// drop). After shutdown began, the snapshot is dropped (and counted).
    pub fn enqueue(&self, snapshot: Snapshot) {
        if self.closed.load(Ordering::SeqCst) {
            drop(snapshot);
            return;
        }
        let dropped = match self.pending.lock() {
            Ok(mut queue) => {
                let dropped = if queue.len() >= PENDING { queue.pop_front() } else { None };
                queue.push_back(snapshot);
                dropped
            }
            Err(_) => None,
        };
        drop(dropped);
        self.ready.notify_one();
    }

    fn dequeue(&self) -> Option<Snapshot> {
        self.pending.lock().ok()?.pop_front()
    }

    /// Write one snapshot through the writer thread, a framed line at a time.
    /// Each line waits at most `batch_timeout`, and never past `until`. Any
    /// failure ends the snapshot; its drop counts the failure once.
    pub async fn transmit(&self, mut snapshot: Snapshot, until: Option<Instant>) -> bool {
        let mut start = 0usize;
        for i in 0..snapshot.ends.len() {
            let end = snapshot.ends[i] as usize;
            let mut framed = Vec::with_capacity(LINE_PREFIX.len() + (end - start) + 1);
            framed.extend_from_slice(LINE_PREFIX.as_bytes());
            framed.extend_from_slice(&snapshot.buf[start..end]);
            framed.push(b'\n');
            start = end;
            let mut deadline = Instant::now() + self.batch_timeout;
            if let Some(until) = until {
                deadline = deadline.min(until);
            }
            if self.out.export(framed, deadline).await != Sent::Written {
                return false;
            }
        }
        snapshot.sent = true;
        self.sent.fetch_add(1, Ordering::SeqCst);
        true
    }

    /// Orderly shutdown within `deadline`: close the pipeline, stop and join the
    /// periodic tasks, then send what is pending and one final snapshot. Every
    /// snapshot not sent counts once. Never waits past the deadline, including
    /// for a blocked write: the writer thread does not hold process exit.
    pub async fn shutdown(self: &Arc<Self>, deadline: Duration) -> bool {
        let until = Instant::now() + deadline;
        self.closed.store(true, Ordering::SeqCst);
        self.stop.cancel();
        let tasks = self.tasks.lock().map(|mut tasks| std::mem::take(&mut *tasks)).unwrap_or_default();
        for task in tasks {
            let abort = task.abort_handle();
            if tokio::time::timeout_at(until, task).await.is_err() {
                abort.abort();
            }
        }
        let attempt = async {
            while let Some(snapshot) = self.dequeue() {
                self.transmit(snapshot, Some(until)).await;
            }
            match self.build().await {
                Some(snapshot) => self.transmit(snapshot, Some(until)).await,
                None => false,
            }
        };
        let sent = tokio::time::timeout_at(until, attempt).await.unwrap_or(false);
        let left = self.pending.lock().map(|mut queue| std::mem::take(&mut *queue)).unwrap_or_default();
        drop(left);
        // The writer thread is shared with ordinary logs and is not closed here;
        // `main` flushes it within its own deadline.
        sent
    }

    #[cfg(test)]
    fn writer_busy(&self) -> bool {
        self.out.export_busy()
    }

    pub fn output_broken(&self) -> bool {
        self.out.broken()
    }
}

// ---------------------------------------------------------------------------
// Process generation

#[derive(Debug)]
pub enum GenerationError {
    Lock(io::Error),
    Read(io::Error),
    Permissions,
    Corrupt,
    Exhausted,
    Write(io::Error),
}

/// A process generation no earlier start returned, or an error. Under an
/// exclusive `flock` on `owner-book-generation.lock`, read the record (a regular
/// file owned by this user, not group- or other-writable, no symlink), add one,
/// write a temporary file, fsync it, rename it over the record, and fsync the
/// directory. Only then does it return. The first record starts from the wall
/// clock in milliseconds. A read, parse, permission, exhaustion, or write
/// failure is an error, never a repeated or regressed generation.
pub fn next_process_generation(dir: &Path) -> Result<u64, GenerationError> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(dir.join("owner-book-generation.lock"))
        .map_err(GenerationError::Lock)?;
    // SAFETY: valid descriptor owned by `lock` for this whole function.
    if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) } != 0 {
        return Err(GenerationError::Lock(io::Error::last_os_error()));
    }
    let path = dir.join("owner-book-generation");
    // SAFETY: geteuid has no preconditions.
    let euid = unsafe { libc::geteuid() };
    let previous = match std::fs::symlink_metadata(&path) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => None,
        Err(err) => return Err(GenerationError::Read(err)),
        Ok(meta) => {
            if !meta.file_type().is_file() || meta.uid() != euid || meta.mode() & 0o022 != 0 {
                return Err(GenerationError::Permissions);
            }
            let mut text = String::new();
            let mut file = std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
                .open(&path)
                .map_err(GenerationError::Read)?;
            std::io::Read::read_to_string(&mut file, &mut text).map_err(GenerationError::Read)?;
            let digits = text.strip_suffix('\n').unwrap_or(&text);
            if digits.is_empty() || digits.len() > 20 || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return Err(GenerationError::Corrupt);
            }
            Some(digits.parse::<u64>().map_err(|_| GenerationError::Corrupt)?)
        }
    };
    let next = match previous {
        Some(prev) => prev.checked_add(1).filter(|&n| n < u64::MAX).ok_or(GenerationError::Exhausted)?,
        None => std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX - 1))
            .unwrap_or(1)
            .clamp(1, u64::MAX - 1),
    };
    let tmp = dir.join("owner-book-generation.tmp");
    match std::fs::symlink_metadata(&tmp) {
        Ok(meta) if meta.file_type().is_file() => std::fs::remove_file(&tmp).map_err(GenerationError::Write)?,
        Ok(_) => return Err(GenerationError::Write(io::Error::other("temporary path is not a file"))),
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(GenerationError::Write(err)),
    }
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(&tmp)
        .map_err(GenerationError::Write)?;
    file.write_all(format!("{next}\n").as_bytes()).map_err(GenerationError::Write)?;
    file.sync_all().map_err(GenerationError::Write)?;
    drop(file);
    std::fs::rename(&tmp, &path).map_err(GenerationError::Write)?;
    std::fs::File::open(dir).and_then(|d| d.sync_all()).map_err(GenerationError::Write)?;
    drop(lock);
    Ok(next)
}

// ---------------------------------------------------------------------------
// Consumer

/// Why a line or a sequence was refused by [`Assembler`].
#[derive(Debug, PartialEq, Eq)]
pub enum Reject {
    /// Over [`BATCH_MAX`], or over a decoded or count limit.
    TooLarge,
    /// Not JSON of the batch schema: unknown, duplicate, missing, or mistyped field.
    Schema,
    /// Wrong format version or units.
    Header,
    OutOfRange,
    Mixed,
    Duplicate,
    /// A gap, a sequence that does not start at batch 0, or marker counts that
    /// do not match.
    Incomplete,
    /// Payload where it does not belong, an empty batch, or an invalid row.
    Shape,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BatchIn {
    format: u64,
    units: String,
    process_generation: u64,
    snapshot_id: u64,
    batch_index: u64,
    total_batches: u64,
    #[serde(default)]
    owners: Option<Vec<OwnerRow>>,
    #[serde(default)]
    rooms: Option<Vec<RoomRow>>,
    #[serde(default)]
    complete: Option<Complete>,
}

/// Headroom reserved, below [`DECODED_MAX`], for decoding one line of at most
/// [`BATCH_MAX`]: row vectors with their growth slack, strings, escape
/// scratch, and error values. Checked before a line is parsed.
pub const PARSE_HEADROOM: usize = 256 * 1024;

/// A complete snapshot as a consumer sees it. Rows stay in the batches they
/// arrived in; iterate with [`Self::owners`] and [`Self::rooms`].
#[derive(Debug, PartialEq, Eq)]
pub struct Assembled {
    pub process_generation: u64,
    pub snapshot_id: u64,
    owner_batches: Vec<Vec<OwnerRow>>,
    room_batches: Vec<Vec<RoomRow>>,
    pub complete: Complete,
}

impl Assembled {
    pub fn owners(&self) -> impl Iterator<Item = &OwnerRow> + '_ {
        self.owner_batches.iter().flatten()
    }

    pub fn rooms(&self) -> impl Iterator<Item = &RoomRow> + '_ {
        self.room_batches.iter().flatten()
    }

    pub fn owner_count(&self) -> usize {
        self.owner_batches.iter().map(Vec::len).sum()
    }

    pub fn room_count(&self) -> usize {
        self.room_batches.iter().map(Vec::len).sum()
    }
}

/// Consumer-side reference. One `(generation, snapshot_id, total)` at a time,
/// batches strictly in order, owner rows before room rows, then the marker.
/// Anything else is rejected and the partial sequence discarded, never merged.
///
/// Memory: a line over [`BATCH_MAX`] is refused before parsing, and a line is
/// parsed only while `retained + PARSE_HEADROOM <= DECODED_MAX`. Parsed row
/// vectors are kept as they are (no copy, no growth) in outer vectors reserved
/// once from `total_batches`. `retained` counts their capacities and strings.
#[derive(Default)]
pub struct Assembler {
    current: Option<(u64, u64, u64)>,
    next: u64,
    rooms_started: bool,
    owner_batches: Vec<Vec<OwnerRow>>,
    room_batches: Vec<Vec<RoomRow>>,
    owners: usize,
    rooms: usize,
    retained: usize,
}

impl Assembler {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn fail(&mut self, reject: Reject) -> Result<Option<Assembled>, Reject> {
        self.reset();
        Err(reject)
    }

    /// Bytes of decoded rows and containers held for the current sequence.
    pub fn retained(&self) -> usize {
        self.retained
    }

    /// Feed one batch line (without the log prefix). `Ok(Some)` is a complete snapshot.
    pub fn push(&mut self, line: &[u8]) -> Result<Option<Assembled>, Reject> {
        if line.len() > BATCH_MAX || self.retained + PARSE_HEADROOM > DECODED_MAX {
            return self.fail(Reject::TooLarge);
        }
        let batch: BatchIn = match serde_json::from_slice(line) {
            Ok(batch) => batch,
            Err(_) => return self.fail(Reject::Schema),
        };
        if batch.format != FORMAT || batch.units != "bytes" {
            return self.fail(Reject::Header);
        }
        let (generation, id, index, total) =
            (batch.process_generation, batch.snapshot_id, batch.batch_index, batch.total_batches);
        if total == 0 || index >= total || total > MAX_BATCHES as u64 {
            return self.fail(Reject::OutOfRange);
        }
        match self.current {
            None if index != 0 => return self.fail(Reject::Incomplete),
            None => {
                let slots = total as usize;
                if self.owner_batches.try_reserve_exact(slots).is_err()
                    || self.room_batches.try_reserve_exact(slots).is_err()
                {
                    return self.fail(Reject::TooLarge);
                }
                self.retained = self.owner_batches.capacity() * std::mem::size_of::<Vec<OwnerRow>>()
                    + self.room_batches.capacity() * std::mem::size_of::<Vec<RoomRow>>();
                self.current = Some((generation, id, total));
            }
            Some(current) if current != (generation, id, total) => return self.fail(Reject::Mixed),
            Some(_) if index < self.next => return self.fail(Reject::Duplicate),
            Some(_) if index > self.next => return self.fail(Reject::Incomplete),
            Some(_) => {}
        }
        self.next = index + 1;
        let last = index + 1 == total;
        match (last, batch.owners, batch.rooms, batch.complete) {
            (false, Some(owners), Some(rooms), None) => {
                if owners.is_empty() && rooms.is_empty() {
                    return self.fail(Reject::Shape);
                }
                if !owners.is_empty() && self.rooms_started {
                    return self.fail(Reject::Shape);
                }
                if owners.iter().any(|o| o.account == 0 || !crate::canonical_owner(&o.owner))
                    || rooms.iter().any(|r| r.account == 0 || r.root.is_empty() || r.root.len() > ROOT_BYTES)
                {
                    return self.fail(Reject::Shape);
                }
                if self.owners + owners.len() > MAX_OWNERS || self.rooms + rooms.len() > MAX_OWNERS * ROOT_SLOTS {
                    return self.fail(Reject::TooLarge);
                }
                let added = owners.capacity() * std::mem::size_of::<OwnerRow>()
                    + owners.iter().map(|o| o.owner.capacity()).sum::<usize>()
                    + rooms.capacity() * std::mem::size_of::<RoomRow>()
                    + rooms.iter().map(|r| r.root.capacity()).sum::<usize>();
                if self.retained + added > DECODED_MAX {
                    return self.fail(Reject::TooLarge);
                }
                self.retained += added;
                self.rooms_started |= !rooms.is_empty();
                self.owners += owners.len();
                self.rooms += rooms.len();
                // Reserved from `total_batches`: neither push reallocates.
                self.owner_batches.push(owners);
                self.room_batches.push(rooms);
                Ok(None)
            }
            (true, None, None, Some(complete)) => {
                if complete.owners != self.owners as u64
                    || complete.rooms != self.rooms as u64
                    || complete.owners > complete.max_owners
                    || complete.owner_table_full != (complete.owners >= complete.max_owners)
                {
                    return self.fail(Reject::Incomplete);
                }
                let done = Assembled {
                    process_generation: generation,
                    snapshot_id: id,
                    owner_batches: std::mem::take(&mut self.owner_batches),
                    room_batches: std::mem::take(&mut self.room_batches),
                    complete,
                };
                self.reset();
                Ok(Some(done))
            }
            _ => self.fail(Reject::Shape),
        }
    }
}

#[cfg(test)]
mod tests;
