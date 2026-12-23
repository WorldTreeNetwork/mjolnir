//! SPDX-License-Identifier: MIT OR Apache-2.0

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Read, Write};
use std::ops::ControlFlow;
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use mjolnir_blob_transfer::{decode_range, plan_ranges, Interval, Pin, GROUP, MAX_INTERVAL};

use crate::disk::{Disk, Step};
use crate::journal::{absent, Binding, Journal, Record, Run};
use crate::place::{self, Dir};
use crate::{SinkError, Window};

const HASH_BUFFER: usize = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    /// Largest window in bytes. Each active window buffers this much. At most
    /// `MAX_INTERVAL`, which is also the default.
    pub max_window: u64,
    /// Windows that may be active at once. Default 4.
    pub max_windows: usize,
    /// Permission bits of the published file. Default `0o600`. Bits outside
    /// `0o755` are refused.
    pub publish_mode: u32,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            max_window: MAX_INTERVAL,
            max_windows: 4,
            publish_mode: 0o600,
        }
    }
}

/// Result of checking local bytes against the journal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Recovery {
    /// Bytes whose records matched.
    pub verified: u64,
    /// Groups dropped because their bytes or record had changed.
    pub discarded: u64,
}

/// A page of missing extents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Missing {
    pub extents: Vec<Interval>,
    /// Where to continue when the page was full.
    pub next: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Published {
    /// False if the journal could not be removed. That is harmless: the next
    /// open for this destination cleans it up.
    pub journal_removed: bool,
}

struct State {
    closed: bool,
    active: Vec<Interval>,
}

pub(crate) struct Shared {
    pin: Pin,
    groups: u64,
    opts: Options,
    pub(crate) bind: Binding,
    dir: Dir,
    name: OsString,
    part_name: OsString,
    journal_name: OsString,
    part: File,
    /// Also holds the exclusive lock, for as long as any window lives.
    journal: Journal,
    disk: Disk,
    state: Mutex<State>,
}

/// One resumable download. See the crate documentation.
///
/// Methods take `&self` and may be called from several threads. Commits run
/// one at a time.
pub struct SparseSink {
    shared: Arc<Shared>,
}

fn io_at(what: &'static str) -> impl Fn(io::Error) -> SinkError {
    move |e| SinkError::Io(what, e)
}

impl From<io::Error> for SinkError {
    fn from(e: io::Error) -> Self {
        SinkError::Io("journal", e)
    }
}

impl SparseSink {
    /// Start or resume the download of `pin` to `destination`.
    ///
    /// Every recorded group is read back and checked before this returns, so
    /// opening costs one read of the bytes already fetched. Groups that no
    /// longer match are missing again.
    pub fn open(
        destination: impl AsRef<Path>,
        pin: Pin,
        opts: Options,
    ) -> Result<(Self, Recovery), SinkError> {
        Self::open_on(destination.as_ref(), pin, opts, Disk::default())
    }

    pub(crate) fn open_on(
        destination: &Path,
        pin: Pin,
        opts: Options,
        disk: Disk,
    ) -> Result<(Self, Recovery), SinkError> {
        let window_ok = opts.max_window >= GROUP && opts.max_window <= MAX_INTERVAL;
        if !window_ok || opts.max_windows == 0 || opts.publish_mode & !0o755 != 0 {
            return Err(SinkError::InvalidOptions);
        }
        let groups = pin.len.div_ceil(GROUP);
        if i64::try_from(pin.len).is_err() || Journal::size(groups).is_none() {
            return Err(SinkError::TooLarge);
        }
        let (dir, name) = place::split(destination)?;
        let bind = Binding::new(&name, &pin);
        let part_name = OsString::from(bind.stem() + ".part");
        let journal_name = OsString::from(bind.stem() + ".journal");

        let taken = dir.identity(&name)?.is_some();
        let lock = dir.open_locked(&journal_name, !taken)?;
        // Look again under the lock: the previous holder may have published.
        if let Some(at) = dir.identity(&name)? {
            if lock.is_some() {
                tidy(&dir, at, &part_name, &journal_name)?;
            }
            return Err(SinkError::DestinationExists);
        }
        // The destination vanished between the two looks.
        let lock = lock.ok_or(SinkError::Busy)?;

        let part = dir
            .open_private(&part_name, true)?
            .ok_or(SinkError::PartReplaced)?;
        if place::meta(&part)?.len() != pin.len {
            part.set_len(pin.len).map_err(io_at("size sparse file"))?;
        }
        let journal = Journal::adopt(lock, groups, &bind, &disk).map_err(io_at("open journal"))?;
        disk.sync(Step::PartSync, &part)
            .map_err(io_at("sync sparse file"))?;
        disk.sync(Step::DirSync, &dir.handle)
            .map_err(io_at("sync directory"))?;

        let shared = Shared {
            pin,
            groups,
            opts,
            bind,
            dir,
            name,
            part_name,
            journal_name,
            part,
            journal,
            disk,
            state: Mutex::new(State {
                closed: false,
                active: Vec::new(),
            }),
        };
        let recovery = shared.recheck()?;
        Ok((
            Self {
                shared: Arc::new(shared),
            },
            recovery,
        ))
    }

    pub fn pin(&self) -> Pin {
        self.shared.pin
    }

    /// Reserve a window. The request follows the same alignment and clipping
    /// rules as `decode_range`. It may cover bytes that are already verified.
    pub fn begin(&self, start: u64, end: u64) -> Result<Window, SinkError> {
        let interval = self.shared.interval(start, end)?;
        if interval.len() > self.shared.opts.max_window {
            return Err(SinkError::WindowTooLarge);
        }
        {
            let mut state = self.shared.open_state()?;
            let hits = |a: &Interval| a.start < interval.end && interval.start < a.end;
            if state.active.iter().any(hits) {
                return Err(SinkError::WindowOverlap);
            }
            if state.active.len() >= self.shared.opts.max_windows {
                return Err(SinkError::TooManyWindows);
            }
            state.active.push(interval);
        }
        Window::new(Arc::clone(&self.shared), interval)
    }

    /// Decode one proof body and commit it. Equivalent to [`begin`](Self::begin),
    /// `decode_range` and [`Window::finish`].
    pub fn receive(&self, start: u64, end: u64, body: impl Read) -> Result<Interval, SinkError> {
        let mut window = self.begin(start, end)?;
        let decoded = decode_range(&self.shared.pin, start, end, body, &mut window);
        window.finish(decoded)
    }

    /// Up to `limit` extents of `[start, end)` that are not verified, in
    /// order. An empty page for a sub-range means that range is complete. It
    /// says nothing about the object.
    pub fn missing(&self, start: u64, end: u64, limit: usize) -> Result<Missing, SinkError> {
        let _state = self.shared.open_state()?;
        self.shared.gaps(start, end, limit.max(1))
    }

    /// Copy journal-checked bytes of `[start, end)` to `out`.
    ///
    /// The journal detects accidental changes. A writer with the same OS
    /// account can forge both files. If that is in scope, obtain a fresh
    /// Bao proof for the range or verify the entire published object. The range does not have to be aligned.
    ///
    /// Groups are released one by one, so `out` may have received a verified
    /// prefix when this fails.
    pub fn read_range(&self, start: u64, end: u64, mut out: impl Write) -> Result<(), SinkError> {
        if start > end || end > self.shared.pin.len {
            return Err(SinkError::Plan(mjolnir_blob_transfer::PlanError::Inverted));
        }
        let mut group = Vec::new();
        let mut at = start;
        while at < end {
            let index = at / GROUP;
            self.shared.read_group(index, &mut group)?;
            let base = index * GROUP;
            let stop = end.min(base + group.len() as u64);
            out.write_all(&group[(at - base) as usize..(stop - base) as usize])
                .map_err(io_at("write output"))?;
            at = stop;
        }
        Ok(())
    }

    /// Check every recorded group against the bytes on disk again.
    pub fn reverify(&self) -> Result<Recovery, SinkError> {
        let _state = self.shared.open_state()?;
        self.shared.recheck()
    }

    /// Hash the whole file against the pinned root and move it to the
    /// destination. Never replaces an existing file.
    ///
    /// After `Mutated` or `RootMismatch` the sink stays usable: fetch what is
    /// missing and publish again.
    pub fn publish(&self) -> Result<Published, SinkError> {
        self.publish_checked((), |_, _| Ok(()), |_| Ok(()))
    }

    /// Feed the final BLAKE3 pass into a caller-owned verifier. The final
    /// check runs once before publication while the working file is locked.
    /// An error leaves the verified extents available for a later attempt.
    /// Callbacks must not re-enter this sink.
    pub fn publish_checked<T, E: From<SinkError>>(
        &self,
        state: T,
        observe: impl FnMut(&mut T, &[u8]) -> Result<(), E>,
        check: impl FnOnce(T) -> Result<(), E>,
    ) -> Result<Published, E> {
        self.shared.publish_checked(state, observe, check)
    }

    /// Delete the working files.
    pub fn discard(self) -> Result<(), SinkError> {
        let s = &self.shared;
        let mut state = s.idle_state()?;
        if s.dir.is(&s.part_name, &s.part)? {
            s.dir.unlink(&s.part_name)?;
        }
        state.closed = true;
        s.dir.unlink(&s.journal_name)?;
        s.disk
            .sync(Step::DirSync, &s.dir.handle)
            .map_err(io_at("sync directory"))
    }
}

impl Shared {
    /// Nothing is left half-updated in memory if a holder panics, so a
    /// poisoned mutex is still good.
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn open_state(&self) -> Result<MutexGuard<'_, State>, SinkError> {
        let state = self.lock();
        if state.closed {
            return Err(SinkError::Closed);
        }
        Ok(state)
    }

    fn idle_state(&self) -> Result<MutexGuard<'_, State>, SinkError> {
        let state = self.open_state()?;
        if !state.active.is_empty() {
            return Err(SinkError::WindowsActive);
        }
        Ok(state)
    }

    pub(crate) fn release(&self, interval: Interval) {
        let mut state = self.lock();
        if let Some(i) = state.active.iter().position(|a| *a == interval) {
            state.active.swap_remove(i);
        }
    }

    fn interval(&self, start: u64, end: u64) -> Result<Interval, SinkError> {
        let plan = plan_ranges(self.pin.len, &[Interval { start, end }], &[])?;
        // The empty object plans to nothing.
        Ok(plan
            .first()
            .copied()
            .unwrap_or(Interval { start: 0, end: 0 }))
    }

    fn group_len(&self, index: u64) -> usize {
        GROUP.min(self.pin.len - index * GROUP) as usize
    }

    /// Bytes first, then the records that vouch for them.
    pub(crate) fn commit(
        &self,
        interval: Interval,
        bytes: &[u8],
        records: &[Record],
    ) -> Result<(), SinkError> {
        let _state = self.open_state()?;
        if bytes.is_empty() {
            return Ok(());
        }
        let first = interval.start / GROUP;
        let mut before = vec![[0; 32]; records.len()];
        self.journal.read(first, &mut before)?;
        self.disk
            .write(Step::DataWrite, &self.part, bytes, interval.start)
            .map_err(io_at("write data"))?;
        self.disk
            .sync(Step::DataSync, &self.part)
            .map_err(io_at("sync data"))?;
        let recorded = self
            .journal
            .write(first, records, &self.disk)
            .and_then(|()| self.journal.sync(&self.disk));
        if let Err(e) = recorded {
            // Put the old records back so the window reads as missing and is
            // retried. If this fails too, a surviving new record describes
            // bytes that are already synced, and a torn one matches nothing.
            let _ = self.journal.write(first, &before, &self.disk);
            return Err(SinkError::Io("record extent", e));
        }
        Ok(())
    }

    fn gaps(&self, start: u64, end: u64, limit: usize) -> Result<Missing, SinkError> {
        let within = self.interval(start, end)?;
        let mut extents: Vec<Interval> = Vec::new();
        let mut next = None;
        let len = self.pin.len;
        let mut gap = |first: u64, count: u64| {
            let start = first * GROUP;
            let end = (first + count).saturating_mul(GROUP).min(len);
            if let Some(last) = extents.last_mut().filter(|last| last.end == start) {
                last.end = end;
            } else if extents.len() == limit {
                next = Some(start);
                return ControlFlow::Break(());
            } else {
                extents.push(Interval { start, end });
            }
            ControlFlow::Continue(())
        };
        let last = within.end.div_ceil(GROUP);
        self.journal
            .scan::<SinkError>(within.start / GROUP, last, |run| {
                Ok(match run {
                    Run::Hole(first, count) => gap(first, count),
                    Run::Records(first, records) => (first..)
                        .zip(records.iter())
                        .filter(|(_, r)| absent(r))
                        .try_for_each(|(i, _)| gap(i, 1)),
                })
            })?;
        Ok(Missing { extents, next })
    }

    /// True if the group on disk matches `record`. A group that the device
    /// cannot read back does not match.
    fn matches(&self, index: u64, record: &Record, buf: &mut Vec<u8>) -> Result<bool, SinkError> {
        buf.resize(self.group_len(index), 0);
        match self.part.read_exact_at(buf, index * GROUP) {
            Ok(()) => Ok(self.bind.record(index, buf) == *record),
            Err(e)
                if e.kind() == io::ErrorKind::UnexpectedEof
                    || e.raw_os_error() == Some(rustix::io::Errno::IO.raw_os_error()) =>
            {
                Ok(false)
            }
            Err(e) => Err(SinkError::Io("read data", e)),
        }
    }

    fn read_group(&self, index: u64, buf: &mut Vec<u8>) -> Result<(), SinkError> {
        let _state = self.open_state()?;
        let mut record = [[0; 32]];
        self.journal.read(index, &mut record)?;
        if absent(&record[0]) {
            let start = index * GROUP;
            return Err(SinkError::Incomplete(Interval {
                start,
                end: start + self.group_len(index) as u64,
            }));
        }
        if !self.matches(index, &record[0], buf)? {
            self.journal.write(index, &[[0; 32]], &self.disk)?;
            self.journal.sync(&self.disk)?;
            return Err(SinkError::Mutated { discarded: 1 });
        }
        Ok(())
    }

    /// Read back every recorded group and drop those that do not match.
    fn recheck(&self) -> Result<Recovery, SinkError> {
        let mut found = Recovery::default();
        let mut buf = Vec::new();
        self.journal.scan::<SinkError>(0, self.groups, |run| {
            let Run::Records(first, records) = run else {
                return Ok(ControlFlow::Continue(()));
            };
            let mut dropped = 0;
            for (index, record) in (first..).zip(records.iter_mut()) {
                if absent(record) {
                    continue;
                }
                if self.matches(index, record, &mut buf)? {
                    found.verified += buf.len() as u64;
                } else {
                    *record = [0; 32];
                    dropped += 1;
                }
            }
            if dropped > 0 {
                self.journal.write(first, records, &self.disk)?;
                found.discarded += dropped;
            }
            Ok(ControlFlow::Continue(()))
        })?;
        if found.discarded > 0 {
            self.journal.sync(&self.disk)?;
        }
        Ok(found)
    }

    fn publish_checked<T, E: From<SinkError>>(
        &self,
        mut observer: T,
        mut observe: impl FnMut(&mut T, &[u8]) -> Result<(), E>,
        check: impl FnOnce(T) -> Result<(), E>,
    ) -> Result<Published, E> {
        let mut state = self.idle_state()?;
        if self.pin.len > 0 {
            if let Some(gap) = self.gaps(0, self.pin.len, 1)?.extents.first() {
                return Err(SinkError::Incomplete(*gap).into());
            }
        }
        let before = stamp(&self.part)?;
        let root = hash_file(&self.part, self.pin.len, |bytes| {
            observe(&mut observer, bytes)
        })?;
        let steady = before == stamp(&self.part)? && before.0 == self.pin.len;
        if root != Some(self.pin.root) || !steady {
            let discarded = self.recheck()?.discarded;
            if discarded == 0 && steady {
                self.journal
                    .reset(&self.bind, &self.disk)
                    .map_err(SinkError::from)?;
                return Err(SinkError::RootMismatch.into());
            }
            return Err(SinkError::Mutated { discarded }.into());
        }

        check(observer)?;
        if stamp(&self.part)? != before {
            return Err(SinkError::Mutated { discarded: 0 }.into());
        }
        if !self.dir.is(&self.part_name, &self.part)? {
            return Err(SinkError::PartReplaced.into());
        }
        place::chmod(&self.part, self.opts.publish_mode).map_err(io_at("set mode"))?;
        self.disk
            .sync(Step::PartSync, &self.part)
            .map_err(io_at("sync data"))?;
        self.disk.gate(Step::Rename).map_err(io_at("publish"))?;
        self.dir.publish(&self.part_name, &self.name)?;
        state.closed = true;
        if !self.dir.is(&self.name, &self.part)? {
            return Err(SinkError::PartReplaced.into());
        }
        self.disk
            .sync(Step::DirSync, &self.dir.handle)
            .map_err(SinkError::PublishedNotDurable)?;
        // Only after the rename is durable. The lock goes with the handle.
        let journal_removed = self.disk.gate(Step::JournalUnlink).is_ok()
            && self.dir.unlink(&self.journal_name).is_ok();
        Ok(Published { journal_removed })
    }
}

/// Finish the cleanup of a publish that was interrupted after the
/// destination appeared. Progress is kept if the destination is some other
/// file. The caller holds the journal lock.
fn tidy(
    dir: &Dir,
    destination: (u64, u64),
    part: &OsString,
    journal: &OsString,
) -> Result<(), SinkError> {
    match dir.identity(part)? {
        Some(id) if id != destination => Ok(()),
        // The link fallback stopped before removing the working name.
        Some(_) => dir.unlink(part).and_then(|()| dir.unlink(journal)),
        None => dir.unlink(journal),
    }
}

fn stamp(file: &File) -> Result<(u64, i64, i64), SinkError> {
    let m = place::meta(file)?;
    Ok((m.len(), m.mtime(), m.mtime_nsec()))
}

/// BLAKE3 of exactly `len` bytes, or `None` if the file is shorter.
fn hash_file<E: From<SinkError>>(
    file: &File,
    len: u64,
    mut observe: impl FnMut(&[u8]) -> Result<(), E>,
) -> Result<Option<[u8; 32]>, E> {
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0; HASH_BUFFER.min(usize::try_from(len).unwrap_or(HASH_BUFFER))];
    let mut at = 0;
    while at < len {
        let n = (len - at).min(buf.len() as u64) as usize;
        match file.read_exact_at(&mut buf[..n], at) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
            Err(e) => return Err(SinkError::Io("read data", e).into()),
        }
        observe(&buf[..n])?;
        hasher.update(&buf[..n]);
        at += n as u64;
    }
    Ok(Some(*hasher.finalize().as_bytes()))
}

/// True if `path` is a regular file with exactly the pinned bytes. For a
/// caller that got `DestinationExists` and wants to know whether the earlier
/// attempt had finished. Does not follow a symlink in the final component.
pub fn verify_file(path: impl AsRef<Path>, pin: Pin) -> Result<bool, SinkError> {
    let (dir, name) = place::split(path.as_ref())?;
    let Some(file) = dir.open_read(&name)? else {
        return Ok(false);
    };
    if place::meta(&file)?.len() != pin.len {
        return Ok(false);
    }
    Ok(hash_file(&file, pin.len, |_| Ok::<_, SinkError>(()))? == Some(pin.root))
}
