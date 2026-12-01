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

use serde::Serialize;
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
#[derive(Clone, Debug, PartialEq, Eq)]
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
#[derive(Clone, Debug, PartialEq, Eq)]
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
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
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

/// Most bytes (buffer capacity) of ordinary log lines waiting for the writer.
pub const LOG_QUEUE_BYTES: usize = 1024 * 1024;
/// Most entries (log lines and the one export line) waiting for the writer.
pub const LINE_SLOTS: usize = 4096;
/// Longest ordinary log line, newline included. Enforced while the event is
/// formatted, so no formatting buffer grows past it.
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
    /// A log line and the bytes reserved for it.
    Log(Vec<u8>, usize),
    /// An export line, the slot owner it belongs to, and its acknowledgement.
    Export(Vec<u8>, u64, tokio::sync::oneshot::Sender<io::Result<()>>),
}

#[derive(Debug, PartialEq, Eq)]
enum Sent {
    Written,
    Failed,
    Late,
}

// Writers started by this thread. Thread-local so parallel tests do not see
// each other's writers.
#[cfg(test)]
thread_local! {
    static WRITERS_SPAWNED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn writers_spawned() -> u64 {
    WRITERS_SPAWNED.with(std::cell::Cell::get)
}

/// Log line counters. Every offered line ends in exactly one of: written,
/// dropped at offer (queue full or output broken), or lost after it was
/// accepted (write failed or output broken). `accepted - written -
/// lost_after_accept` is what is still queued. All counts saturate.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LogCounts {
    pub accepted: u64,
    pub written: u64,
    pub dropped_at_offer: u64,
    pub lost_after_accept: u64,
}

struct Shared {
    /// Entries handed off and not yet finished by the writer.
    queued: AtomicU64,
    /// Reserved capacity of queued log lines.
    log_bytes: std::sync::atomic::AtomicUsize,
    accepted: AtomicU64,
    written: AtomicU64,
    dropped_at_offer: AtomicU64,
    lost_after_accept: AtomicU64,
    /// Owner id of the export slot; 0 when free.
    export_slot: AtomicU64,
    next_owner: AtomicU64,
    broken: AtomicBool,
    idle: tokio::sync::Notify,
}

/// The relay's one writer for stdout: ordinary log lines and export batches.
/// See `carry/export-output.md`. Logging never blocks; export waits without a
/// lock; the thread writes whole lines one at a time.
pub struct LineOut {
    tx: std::sync::mpsc::SyncSender<Entry>,
    shared: Arc<Shared>,
    turn: tokio::sync::Mutex<()>,
}

/// Holds the export slot for one request. Dropping it (cancellation, timeout,
/// panic) frees the slot, unless the line was queued: then the writer owns the
/// slot and frees it after the write, and only for this owner id.
struct SlotGuard<'a> {
    shared: &'a Shared,
    owner: u64,
    handed: bool,
}

impl Drop for SlotGuard<'_> {
    fn drop(&mut self) {
        if !self.handed {
            release_slot(self.shared, self.owner);
        }
    }
}

fn release_slot(shared: &Shared, owner: u64) {
    if shared.export_slot.compare_exchange(owner, 0, Ordering::SeqCst, Ordering::SeqCst).is_ok() {
        shared.idle.notify_waiters();
    }
}

impl LineOut {
    /// Start the writer thread that owns `sink` for the life of the process.
    pub fn spawn(mut sink: Box<dyn Sink>) -> io::Result<Arc<Self>> {
        let (tx, rx) = std::sync::mpsc::sync_channel::<Entry>(LINE_SLOTS);
        let shared = Arc::new(Shared {
            queued: AtomicU64::new(0),
            log_bytes: std::sync::atomic::AtomicUsize::new(0),
            accepted: AtomicU64::new(0),
            written: AtomicU64::new(0),
            dropped_at_offer: AtomicU64::new(0),
            lost_after_accept: AtomicU64::new(0),
            export_slot: AtomicU64::new(0),
            next_owner: AtomicU64::new(1),
            broken: AtomicBool::new(false),
            idle: tokio::sync::Notify::new(),
        });
        let state = Arc::clone(&shared);
        std::thread::Builder::new().name("relay-out".into()).spawn(move || {
            let mut reported = 0u64;
            for entry in rx {
                match entry {
                    Entry::Log(line, reserved) => {
                        if state.broken.load(Ordering::SeqCst) {
                            add_one(&state.lost_after_accept);
                        } else {
                            let lost = state
                                .dropped_at_offer
                                .load(Ordering::SeqCst)
                                .saturating_add(state.lost_after_accept.load(Ordering::SeqCst));
                            if lost > reported {
                                let note = format!(
                                    "mjolnir-relay: {} log lines dropped (log queue full)\n",
                                    lost - reported
                                );
                                reported = lost;
                                if sink.write_line(note.as_bytes()).is_err() {
                                    state.broken.store(true, Ordering::SeqCst);
                                }
                            }
                            if state.broken.load(Ordering::SeqCst) || sink.write_line(&line).is_err() {
                                state.broken.store(true, Ordering::SeqCst);
                                add_one(&state.lost_after_accept);
                            } else {
                                add_one(&state.written);
                            }
                        }
                        drop(line);
                        state.log_bytes.fetch_sub(reserved, Ordering::SeqCst);
                    }
                    Entry::Export(line, owner, done) => {
                        let result = if state.broken.load(Ordering::SeqCst) {
                            Err(io::Error::other("relay output broken"))
                        } else {
                            sink.write_line(&line)
                        };
                        if result.is_err() {
                            state.broken.store(true, Ordering::SeqCst);
                        }
                        drop(line);
                        release_slot(&state, owner);
                        let _ = done.send(result);
                    }
                }
                state.queued.fetch_sub(1, Ordering::SeqCst);
            }
        })?;
        #[cfg(test)]
        WRITERS_SPAWNED.with(|n| n.set(n.get() + 1));
        Ok(Arc::new(Self { tx, shared, turn: tokio::sync::Mutex::new(()) }))
    }

    /// Reserve `bytes` of the log queue, all or nothing.
    fn reserve_log(&self, bytes: usize) -> bool {
        self.shared
            .log_bytes
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |held| {
                held.checked_add(bytes).filter(|&next| next <= LOG_QUEUE_BYTES)
            })
            .is_ok()
    }

    /// Offer one whole log line. Never blocks: when the queue is full (reserved
    /// capacity or entries) or the output is broken, the line is dropped and
    /// counted. Only bytes actually reserved are ever released.
    pub fn log(&self, line: Vec<u8>) {
        let reserved = line.capacity();
        if self.broken() || !self.reserve_log(reserved) {
            add_one(&self.shared.dropped_at_offer);
            return;
        }
        self.shared.queued.fetch_add(1, Ordering::SeqCst);
        match self.tx.try_send(Entry::Log(line, reserved)) {
            Ok(()) => add_one(&self.shared.accepted),
            Err(_) => {
                self.shared.queued.fetch_sub(1, Ordering::SeqCst);
                self.shared.log_bytes.fetch_sub(reserved, Ordering::SeqCst);
                add_one(&self.shared.dropped_at_offer);
            }
        }
    }

    /// Every log line lost so far, at offer or after acceptance.
    pub fn dropped(&self) -> u64 {
        let counts = self.log_counts();
        counts.dropped_at_offer.saturating_add(counts.lost_after_accept)
    }

    pub fn log_counts(&self) -> LogCounts {
        LogCounts {
            accepted: self.shared.accepted.load(Ordering::SeqCst),
            written: self.shared.written.load(Ordering::SeqCst),
            dropped_at_offer: self.shared.dropped_at_offer.load(Ordering::SeqCst),
            lost_after_accept: self.shared.lost_after_accept.load(Ordering::SeqCst),
        }
    }

    /// Reserved capacity of queued log lines.
    pub fn queued_log_bytes(&self) -> usize {
        self.shared.log_bytes.load(Ordering::SeqCst)
    }

    pub fn broken(&self) -> bool {
        self.shared.broken.load(Ordering::SeqCst)
    }

    /// Wait, on the calling thread, until every queued line was written or
    /// `deadline` passed. Never waits longer. For the end of `main`.
    pub fn flush(&self, deadline: Duration) -> bool {
        let until = std::time::Instant::now() + deadline;
        while self.shared.queued.load(Ordering::SeqCst) > 0 {
            if std::time::Instant::now() >= until {
                return false;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        true
    }

    /// Take the export slot for a new owner id, waiting up to `until`.
    async fn take_slot(&self, until: Instant) -> Option<SlotGuard<'_>> {
        let owner = self.shared.next_owner.fetch_add(1, Ordering::SeqCst);
        loop {
            let wait = self.shared.idle.notified();
            tokio::pin!(wait);
            wait.as_mut().enable();
            if self.shared.export_slot.compare_exchange(0, owner, Ordering::SeqCst, Ordering::SeqCst).is_ok() {
                return Some(SlotGuard { shared: &self.shared, owner, handed: false });
            }
            if tokio::time::timeout_at(until, wait).await.is_err() {
                return None;
            }
        }
    }

    /// Whether the export slot is free.
    async fn export_idle(&self, until: Instant) -> bool {
        loop {
            let wait = self.shared.idle.notified();
            tokio::pin!(wait);
            wait.as_mut().enable();
            if self.shared.export_slot.load(Ordering::SeqCst) == 0 {
                return true;
            }
            if tokio::time::timeout_at(until, wait).await.is_err() {
                return self.shared.export_slot.load(Ordering::SeqCst) == 0;
            }
        }
    }

    /// Hand one export line to the writer and wait for it to be written, up to
    /// `until`. At most one export line is queued or in a write at a time.
    /// Cancellation at any await is safe: before the hand-off the guard frees
    /// the slot; after it, the writer owns the slot and frees it for this
    /// owner only.
    async fn export(&self, line: Vec<u8>, until: Instant) -> Sent {
        let Ok(_turn) = tokio::time::timeout_at(until, self.turn.lock()).await else {
            return Sent::Late;
        };
        if self.broken() {
            return Sent::Failed;
        }
        let Some(mut slot) = self.take_slot(until).await else {
            return Sent::Late;
        };
        let (done, result) = tokio::sync::oneshot::channel();
        let mut entry = Entry::Export(line, slot.owner, done);
        loop {
            self.shared.queued.fetch_add(1, Ordering::SeqCst);
            match self.tx.try_send(entry) {
                Ok(()) => {
                    slot.handed = true;
                    break;
                }
                Err(std::sync::mpsc::TrySendError::Full(back)) => {
                    self.shared.queued.fetch_sub(1, Ordering::SeqCst);
                    // Log lines fill the slots; wait for room without blocking a worker.
                    if Instant::now() >= until {
                        return Sent::Late;
                    }
                    entry = back;
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
                Err(std::sync::mpsc::TrySendError::Disconnected(_)) => {
                    self.shared.queued.fetch_sub(1, Ordering::SeqCst);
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
        self.shared.export_slot.load(Ordering::SeqCst) != 0
    }
}

/// `tracing` writer for the relay: each event becomes one whole line offered to
/// [`LineOut::log`]. Never blocks. Formatting is bounded by [`log_subscriber`].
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
        let take = buf.len().min(room);
        if self.buf.capacity() == 0 && take > 0 {
            // One exact allocation for the usual single write of a formatted event.
            let _ = self.buf.try_reserve_exact(take);
        }
        self.buf.extend_from_slice(&buf[..take]);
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

/// A `fmt::Write` that passes on at most `left` bytes, cut at a char boundary.
struct Bounded<'a> {
    inner: &'a mut dyn std::fmt::Write,
    left: usize,
    cut: bool,
}

impl std::fmt::Write for Bounded<'_> {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        if self.cut {
            return Ok(());
        }
        if s.len() <= self.left {
            self.left -= s.len();
            return self.inner.write_str(s);
        }
        let mut end = self.left;
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        self.left = 0;
        self.cut = true;
        self.inner.write_str(&s[..end])
    }
}

/// Event formatter that bounds the line while it is formatted: the inner
/// formatter writes through [`Bounded`], so the subscriber's formatting buffer
/// never holds more than [`LOG_LINE_MAX`] bytes, however large a field value is.
pub struct BoundedFormat<F>(pub F);

impl<S, N, F> tracing_subscriber::fmt::FormatEvent<S, N> for BoundedFormat<F>
where
    S: tracing::Subscriber + for<'a> tracing_subscriber::registry::LookupSpan<'a>,
    N: for<'a> tracing_subscriber::fmt::FormatFields<'a> + 'static,
    F: tracing_subscriber::fmt::FormatEvent<S, N>,
{
    fn format_event(
        &self,
        ctx: &tracing_subscriber::fmt::FmtContext<'_, S, N>,
        mut writer: tracing_subscriber::fmt::format::Writer<'_>,
        event: &tracing::Event<'_>,
    ) -> std::fmt::Result {
        let mut bounded = Bounded { inner: &mut writer, left: LOG_LINE_MAX - 1, cut: false };
        let result =
            self.0.format_event(ctx, tracing_subscriber::fmt::format::Writer::new(&mut bounded), event);
        if bounded.cut {
            std::fmt::Write::write_char(&mut writer, '\n')?;
        }
        result
    }
}

/// Field formatter with the same bound, for event fields and span fields.
pub struct BoundedFields<F>(pub F);

impl<'w, F> tracing_subscriber::fmt::FormatFields<'w> for BoundedFields<F>
where
    F: for<'a> tracing_subscriber::fmt::FormatFields<'a>,
{
    fn format_fields<R: tracing_subscriber::field::RecordFields>(
        &self,
        mut writer: tracing_subscriber::fmt::format::Writer<'w>,
        fields: R,
    ) -> std::fmt::Result {
        let mut bounded = Bounded { inner: &mut writer, left: LOG_LINE_MAX, cut: false };
        self.0.format_fields(tracing_subscriber::fmt::format::Writer::new(&mut bounded), fields)
    }

    fn add_fields(
        &self,
        current: &'w mut tracing_subscriber::fmt::FormattedFields<Self>,
        fields: &tracing::span::Record<'_>,
    ) -> std::fmt::Result {
        // A span recorded many times does not grow its stored fields past the bound.
        if current.fields.len() >= LOG_LINE_MAX {
            return Ok(());
        }
        if !current.fields.is_empty() {
            current.fields.push(' ');
        }
        let left = LOG_LINE_MAX - current.fields.len();
        let mut bounded = Bounded { inner: &mut current.fields, left, cut: false };
        self.0.format_fields(tracing_subscriber::fmt::format::Writer::new(&mut bounded), fields)
    }
}

/// The relay's subscriber: the default format (no ANSI), bounded while it
/// formats, written through `out`, filtered by `RUST_LOG` (default `info`).
pub fn log_subscriber(out: Arc<LineOut>) -> impl tracing::Subscriber + Send + Sync + 'static {
    tracing_subscriber::fmt()
        .with_ansi(false)
        .fmt_fields(BoundedFields(tracing_subscriber::fmt::format::DefaultFields::new()))
        .event_format(BoundedFormat(tracing_subscriber::fmt::format::Format::default().with_ansi(false)))
        .with_writer(LogWriter::new(out))
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .finish()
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

/// Strict reader for the encoder's canonical form: fixed key order, no
/// whitespace, no unknown/duplicate/null fields, no sequence-form rows. Every
/// grammar error is [`Reject::Schema`] and allocates nothing.
struct Cursor<'a> {
    b: &'a [u8],
    i: usize,
}

/// A JSON string as found: its raw content range and its decoded length.
#[derive(Clone, Copy)]
struct Raw {
    start: usize,
    end: usize,
    decoded: usize,
    escaped: bool,
}

type Parse<T> = Result<T, Reject>;

impl<'a> Cursor<'a> {
    fn lit(&mut self, s: &[u8]) -> Parse<()> {
        if self.b.get(self.i..self.i + s.len()) == Some(s) {
            self.i += s.len();
            Ok(())
        } else {
            Err(Reject::Schema)
        }
    }

    fn peek(&self, s: &[u8]) -> bool {
        self.b.get(self.i..self.i + s.len()) == Some(s)
    }

    fn u64(&mut self) -> Parse<u64> {
        let start = self.i;
        let mut n: u64 = 0;
        while let Some(&d) = self.b.get(self.i) {
            if !d.is_ascii_digit() {
                break;
            }
            n = n.checked_mul(10).and_then(|n| n.checked_add(u64::from(d - b'0'))).ok_or(Reject::Schema)?;
            self.i += 1;
        }
        let digits = self.i - start;
        if digits == 0 || (digits > 1 && self.b[start] == b'0') {
            return Err(Reject::Schema);
        }
        Ok(n)
    }

    fn u32(&mut self) -> Parse<u32> {
        u32::try_from(self.u64()?).map_err(|_| Reject::Schema)
    }

    fn bool(&mut self) -> Parse<bool> {
        if self.peek(b"true") {
            self.i += 4;
            Ok(true)
        } else {
            self.lit(b"false").map(|()| false)
        }
    }

    fn field_u64(&mut self, key: &[u8]) -> Parse<u64> {
        self.lit(key)?;
        self.u64()
    }

    fn field_u32(&mut self, key: &[u8]) -> Parse<u32> {
        self.lit(key)?;
        self.u32()
    }

    fn hex4(&mut self) -> Parse<u32> {
        let digits = self.b.get(self.i..self.i + 4).ok_or(Reject::Schema)?;
        let mut n = 0u32;
        for &d in digits {
            n = n * 16 + (d as char).to_digit(16).ok_or(Reject::Schema)?;
        }
        self.i += 4;
        Ok(n)
    }

    /// Validate one JSON string without allocating.
    fn string(&mut self) -> Parse<Raw> {
        self.lit(b"\"")?;
        let start = self.i;
        let (mut decoded, mut escaped) = (0usize, false);
        loop {
            let byte = *self.b.get(self.i).ok_or(Reject::Schema)?;
            match byte {
                b'"' => {
                    let end = self.i;
                    self.i += 1;
                    return Ok(Raw { start, end, decoded, escaped });
                }
                b'\\' => {
                    escaped = true;
                    self.i += 1;
                    let kind = *self.b.get(self.i).ok_or(Reject::Schema)?;
                    self.i += 1;
                    match kind {
                        b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => decoded += 1,
                        b'u' => {
                            let high = self.hex4()?;
                            let code = match high {
                                0xD800..=0xDBFF => {
                                    self.lit(b"\\u")?;
                                    let low = self.hex4()?;
                                    if !(0xDC00..=0xDFFF).contains(&low) {
                                        return Err(Reject::Schema);
                                    }
                                    0x10000 + ((high - 0xD800) << 10) + (low - 0xDC00)
                                }
                                0xDC00..=0xDFFF => return Err(Reject::Schema),
                                code => code,
                            };
                            decoded += char::from_u32(code).ok_or(Reject::Schema)?.len_utf8();
                        }
                        _ => return Err(Reject::Schema),
                    }
                }
                0..=0x1f => return Err(Reject::Schema),
                0x20..=0x7f => {
                    self.i += 1;
                    decoded += 1;
                }
                _ => {
                    let width = match byte {
                        0xC2..=0xDF => 2,
                        0xE0..=0xEF => 3,
                        0xF0..=0xF4 => 4,
                        _ => return Err(Reject::Schema),
                    };
                    let bytes = self.b.get(self.i..self.i + width).ok_or(Reject::Schema)?;
                    std::str::from_utf8(bytes).map_err(|_| Reject::Schema)?;
                    self.i += width;
                    decoded += width;
                }
            }
        }
    }

    fn triple(&mut self) -> Parse<[u64; 3]> {
        self.lit(b"[")?;
        let a = self.u64()?;
        self.lit(b",")?;
        let b = self.u64()?;
        self.lit(b",")?;
        let c = self.u64()?;
        self.lit(b"]")?;
        Ok([a, b, c])
    }
}

/// Decode a string `Cursor::string` already validated, into exactly sized storage.
fn decode(raw: &[u8], decoded: usize) -> Result<String, Reject> {
    let mut out = String::new();
    out.try_reserve_exact(decoded).map_err(|_| Reject::TooLarge)?;
    let mut i = 0;
    while i < raw.len() {
        if raw[i] != b'\\' {
            let next = raw[i..].iter().position(|&b| b == b'\\').map_or(raw.len(), |n| i + n);
            out.push_str(std::str::from_utf8(&raw[i..next]).map_err(|_| Reject::Schema)?);
            i = next;
            continue;
        }
        let kind = raw[i + 1];
        i += 2;
        let ch = match kind {
            b'"' => '"',
            b'\\' => '\\',
            b'/' => '/',
            b'b' => '\u{8}',
            b'f' => '\u{c}',
            b'n' => '\n',
            b'r' => '\r',
            b't' => '\t',
            _ => {
                let hex = |at: usize| u32::from_str_radix(std::str::from_utf8(&raw[at..at + 4]).unwrap_or("x"), 16);
                let high = hex(i).map_err(|_| Reject::Schema)?;
                i += 4;
                let code = if (0xD800..=0xDBFF).contains(&high) {
                    let low = hex(i + 2).map_err(|_| Reject::Schema)?;
                    i += 6;
                    0x10000 + ((high - 0xD800) << 10) + (low - 0xDC00)
                } else {
                    high
                };
                char::from_u32(code).ok_or(Reject::Schema)?
            }
        };
        out.push(ch);
    }
    if out.len() != decoded {
        return Err(Reject::Schema);
    }
    Ok(out)
}

/// A canonical 32-byte base58 owner id, checked without allocating.
fn canonical_owner_raw(raw: &[u8]) -> bool {
    if raw.is_empty() || raw.len() > 44 {
        return false;
    }
    let mut bytes = [0u8; 32];
    match bs58::decode(raw).onto(&mut bytes[..]) {
        Ok(32) => {}
        _ => return false,
    }
    let mut text = [0u8; 64];
    match bs58::encode(bytes).onto(&mut text[..]) {
        Ok(n) => &text[..n] == raw,
        Err(_) => false,
    }
}

struct Head {
    format: u64,
    units_bytes: bool,
    generation: u64,
    id: u64,
    index: u64,
    total: u64,
}

/// What a line holds, measured on the first pass.
enum Body {
    Rows { owners: usize, rooms: usize, owner_text: usize, room_text: usize, shape_ok: bool },
    Complete(Complete),
}

/// One owner row. With `keep`, decode it; otherwise only validate and measure.
fn owner_row(c: &mut Cursor, keep: bool) -> Parse<(Option<OwnerRow>, usize, bool)> {
    c.lit(b"{\"owner\":")?;
    let owner = c.string()?;
    let raw = &c.b[owner.start..owner.end];
    let ok = !owner.escaped && canonical_owner_raw(raw);
    let account = c.field_u64(b",\"account\":")?;
    let reserved = c.field_u64(b",\"reserved\":")?;
    let settled = c.field_u64(b",\"settled\":")?;
    let released = c.field_u64(b",\"released\":")?;
    let live = c.field_u64(b",\"live\":")?;
    let live_receipts = c.field_u32(b",\"live_receipts\":")?;
    let parked = c.field_u64(b",\"parked\":")?;
    let parked_receipts = c.field_u32(b",\"parked_receipts\":")?;
    let ingress_residue = c.field_u64(b",\"ingress_residue\":")?;
    let egress_residue = c.field_u64(b",\"egress_residue\":")?;
    let rooms_collapsed = c.field_u64(b",\"rooms_collapsed\":")?;
    c.lit(b",\"retained_ingress\":")?;
    let retained_ingress = c.triple()?;
    c.lit(b",\"retained_egress\":")?;
    let retained_egress = c.triple()?;
    let sessions = c.field_u32(b",\"sessions\":")?;
    let rooms = c.field_u32(b",\"rooms\":")?;
    c.lit(b"}")?;
    let ok = ok && account != 0;
    let row = if keep {
        Some(OwnerRow {
            owner: decode(raw, owner.decoded)?,
            account,
            reserved,
            settled,
            released,
            live,
            live_receipts,
            parked,
            parked_receipts,
            ingress_residue,
            egress_residue,
            rooms_collapsed,
            retained_ingress,
            retained_egress,
            sessions,
            rooms,
        })
    } else {
        None
    };
    Ok((row, owner.decoded, ok))
}

fn room_row(c: &mut Cursor, keep: bool) -> Parse<(Option<RoomRow>, usize, bool)> {
    let account = c.field_u64(b"{\"account\":")?;
    let slot = c.field_u32(b",\"slot\":")?;
    let generation = c.field_u64(b",\"generation\":")?;
    c.lit(b",\"root\":")?;
    let root = c.string()?;
    c.lit(b",\"ingress\":")?;
    let ingress = c.triple()?;
    c.lit(b",\"egress\":")?;
    let egress = c.triple()?;
    let sessions = c.field_u32(b",\"sessions\":")?;
    c.lit(b"}")?;
    let ok = account != 0 && root.decoded > 0 && root.decoded <= ROOT_BYTES;
    let row = if keep {
        Some(RoomRow {
            account,
            slot,
            generation,
            root: decode(&c.b[root.start..root.end], root.decoded)?,
            ingress,
            egress,
            sessions,
        })
    } else {
        None
    };
    Ok((row, root.decoded, ok))
}

/// Read a whole line. Without `keep` it allocates nothing; with `keep` it fills
/// vectors whose capacity the caller reserved exactly from the first pass.
fn read_line(line: &[u8], mut keep: Option<(&mut Vec<OwnerRow>, &mut Vec<RoomRow>)>) -> Parse<(Head, Body)> {
    let mut c = Cursor { b: line, i: 0 };
    let format = c.field_u64(b"{\"format\":")?;
    c.lit(b",\"units\":")?;
    let units = c.string()?;
    let units_bytes = &line[units.start..units.end] == b"bytes";
    let head = Head {
        format,
        units_bytes,
        generation: c.field_u64(b",\"process_generation\":")?,
        id: c.field_u64(b",\"snapshot_id\":")?,
        index: c.field_u64(b",\"batch_index\":")?,
        total: c.field_u64(b",\"total_batches\":")?,
    };
    let body = if c.peek(b",\"complete\":") {
        c.lit(b",\"complete\":")?;
        let owners = c.field_u64(b"{\"owners\":")?;
        let max_owners = c.field_u64(b",\"max_owners\":")?;
        c.lit(b",\"owner_table_full\":")?;
        let owner_table_full = c.bool()?;
        let complete = Complete {
            owners,
            max_owners,
            owner_table_full,
            rooms: c.field_u64(b",\"rooms\":")?,
            rooms_omitted: c.field_u64(b",\"rooms_omitted\":")?,
            room_bytes_omitted: c.field_u64(b",\"room_bytes_omitted\":")?,
            live_receipts: c.field_u64(b",\"live_receipts\":")?,
            live_bytes: c.field_u64(b",\"live_bytes\":")?,
            parked_receipts: c.field_u64(b",\"parked_receipts\":")?,
            parked_bytes: c.field_u64(b",\"parked_bytes\":")?,
            export_failures: c.field_u64(b",\"export_failures\":")?,
        };
        c.lit(b"}")?;
        Body::Complete(complete)
    } else {
        c.lit(b",\"owners\":[")?;
        let (mut owners, mut owner_text, mut shape_ok) = (0usize, 0usize, true);
        if !c.peek(b"]") {
            loop {
                let (row, text, ok) = owner_row(&mut c, keep.is_some())?;
                owners += 1;
                owner_text += text;
                shape_ok &= ok;
                if let (Some(row), Some((list, _))) = (row, keep.as_mut()) {
                    if list.len() == list.capacity() {
                        return Err(Reject::TooLarge);
                    }
                    list.push(row);
                }
                if !c.peek(b",") {
                    break;
                }
                c.lit(b",")?;
            }
        }
        c.lit(b"],\"rooms\":[")?;
        let (mut rooms, mut room_text) = (0usize, 0usize);
        if !c.peek(b"]") {
            loop {
                let (row, text, ok) = room_row(&mut c, keep.is_some())?;
                rooms += 1;
                room_text += text;
                shape_ok &= ok;
                if let (Some(row), Some((_, list))) = (row, keep.as_mut()) {
                    if list.len() == list.capacity() {
                        return Err(Reject::TooLarge);
                    }
                    list.push(row);
                }
                if !c.peek(b",") {
                    break;
                }
                c.lit(b",")?;
            }
        }
        c.lit(b"]")?;
        Body::Rows { owners, rooms, owner_text, room_text, shape_ok }
    };
    c.lit(b"}")?;
    if c.i != line.len() {
        return Err(Reject::Schema);
    }
    Ok((head, body))
}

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

/// Consumer-side reference for the encoder's canonical form. One
/// `(generation, snapshot_id, total)` at a time, batches strictly in order,
/// owner rows before room rows, then the marker. Anything else is rejected and
/// the partial sequence discarded, never merged.
///
/// Memory, by construction: a line over [`BATCH_MAX`] is refused unread. A
/// first pass validates the whole line and measures it without allocating, so
/// every malformed line is rejected with no allocation at all. From that
/// measure the exact storage of the batch is known (row vectors of exact
/// capacity, strings of exact decoded length, and on the first batch the outer
/// vectors sized from `total_batches`). The batch is accepted only if
/// `retained + that storage <= DECODED_MAX`, and only then is it allocated and
/// filled on a second pass. The peak of any push is therefore `retained` plus
/// the exact storage it keeps. Retained rows are never moved or regrown.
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

    /// Heap held for the current sequence: row vectors, strings, outer vectors.
    pub fn retained(&self) -> usize {
        self.retained
    }

    /// Feed one batch line (without the log prefix). `Ok(Some)` is a complete snapshot.
    pub fn push(&mut self, line: &[u8]) -> Result<Option<Assembled>, Reject> {
        if line.len() > BATCH_MAX {
            return self.fail(Reject::TooLarge);
        }
        let (head, body) = match read_line(line, None) {
            Ok(read) => read,
            Err(reject) => return self.fail(reject),
        };
        if head.format != FORMAT || !head.units_bytes {
            return self.fail(Reject::Header);
        }
        let (generation, id, index, total) = (head.generation, head.id, head.index, head.total);
        if total == 0 || index >= total || total > MAX_BATCHES as u64 {
            return self.fail(Reject::OutOfRange);
        }
        let first = match self.current {
            None if index != 0 => return self.fail(Reject::Incomplete),
            None => true,
            Some(current) if current != (generation, id, total) => return self.fail(Reject::Mixed),
            Some(_) if index < self.next => return self.fail(Reject::Duplicate),
            Some(_) if index > self.next => return self.fail(Reject::Incomplete),
            Some(_) => false,
        };
        let last = index + 1 == total;
        match body {
            Body::Rows { owners, rooms, owner_text, room_text, shape_ok } if !last => {
                if !shape_ok || (owners == 0 && rooms == 0) || (owners > 0 && self.rooms_started) {
                    return self.fail(Reject::Shape);
                }
                if self.owners + owners > MAX_OWNERS || self.rooms + rooms > MAX_OWNERS * ROOT_SLOTS {
                    return self.fail(Reject::TooLarge);
                }
                let outer = if first {
                    total as usize * (std::mem::size_of::<Vec<OwnerRow>>() + std::mem::size_of::<Vec<RoomRow>>())
                } else {
                    0
                };
                let need = outer
                    + owners * std::mem::size_of::<OwnerRow>()
                    + owner_text
                    + rooms * std::mem::size_of::<RoomRow>()
                    + room_text;
                if self.retained + need > DECODED_MAX {
                    return self.fail(Reject::TooLarge);
                }
                if first {
                    if self.owner_batches.try_reserve_exact(total as usize).is_err()
                        || self.room_batches.try_reserve_exact(total as usize).is_err()
                    {
                        return self.fail(Reject::TooLarge);
                    }
                    self.current = Some((generation, id, total));
                }
                let (mut owner_rows, mut room_rows) = (Vec::new(), Vec::new());
                if owner_rows.try_reserve_exact(owners).is_err() || room_rows.try_reserve_exact(rooms).is_err() {
                    return self.fail(Reject::TooLarge);
                }
                if let Err(reject) = read_line(line, Some((&mut owner_rows, &mut room_rows))) {
                    return self.fail(reject);
                }
                self.retained += need;
                self.next = index + 1;
                self.rooms_started |= rooms > 0;
                self.owners += owners;
                self.rooms += rooms;
                self.owner_batches.push(owner_rows);
                self.room_batches.push(room_rows);
                Ok(None)
            }
            Body::Complete(complete) if last => {
                if first && total != 1 {
                    return self.fail(Reject::Incomplete);
                }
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
