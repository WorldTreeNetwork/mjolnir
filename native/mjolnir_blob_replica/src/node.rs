// SPDX-License-Identifier: AGPL-3.0-or-later

//! One SSD directory: objects, proof indexes, quota, receipts and a lease.
//!
//! Order of durable effects. Fill: quota row, object bytes, object name, index,
//! receipt. Erase: `deleting` row, files, row removal, epoch. A crash between
//! any two leaves a state that `open`, a later fill or a later renewal finishes.

use std::cell::Cell;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use mjolnir_blob_sink::{Options, SinkError, SparseSink};
use mjolnir_blob_transfer::{Interval, Pin, GROUP, MAX_INTERVAL};
use rusqlite::{params, Connection, OptionalExtension};
use rustix::fs::OFlags;

use crate::db;
use crate::error::{at, Error};
use crate::policy::{Authority, AuthorityId, Kind, Member, MemberId, ObjectRule};
use crate::proof;
use crate::step::{step, Step};

/// Serving without contact with the authority ends after this long. The same
/// bound as a blob-use lease.
pub const LEASE_SECS: u64 = 5;

/// Tombstones read from the authority at once.
const PAGE: u32 = 64;

const SCHEMA: db::Schema = db::Schema {
    application_id: 0x6d6a_726e, // "mjrn"
    migration: include_str!("../migrations/0001_node.sql"),
};

#[derive(Debug, Clone, Copy)]
pub struct NodeConfig {
    /// Charged bytes this node may reach. See [`footprint`].
    pub quota_bytes: u64,
    /// Space on the filesystem that a new replica must leave free.
    pub min_free_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Space is reserved. Bytes may be partial or absent.
    Filling,
    /// A complete copy and its index were verified and synced.
    Held,
    /// The last check failed. Not a copy.
    Damaged,
    /// Files are being unlinked.
    Deleting,
}

impl State {
    fn as_str(self) -> &'static str {
        match self {
            Self::Filling => "filling",
            Self::Held => "held",
            Self::Damaged => "damaged",
            Self::Deleting => "deleting",
        }
    }
}

/// Durable statement that a node held a complete verified copy when its row
/// was written. It is not signed and says nothing about the bytes since then.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Receipt {
    pub node: MemberId,
    pub root: [u8; 32],
    pub len: u64,
    /// Policy epoch the copy was made under.
    pub epoch: u64,
    /// Position in this node's order of verifications.
    pub verified_seq: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Usage {
    pub charged: u64,
    pub quota: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ScrubReport {
    pub objects: u64,
    /// Object bytes read. Index bytes are not included.
    pub bytes: u64,
    /// Receipts withdrawn in this pass.
    pub damaged: Vec<[u8; 32]>,
    /// Every copy held at the start of the pass was read.
    pub complete: bool,
}

/// Exclusive owner of one replica directory. Calls block.
pub struct Node {
    id: MemberId,
    objects: PathBuf,
    index: PathBuf,
    conn: Connection,
    config: NodeConfig,
    /// When the lease began. Memory only, so a restarted node serves nothing until it renews.
    lease: Cell<Option<u64>>,
}

pub(crate) struct Row {
    pub len: u64,
    pub state: State,
}

/// Bytes charged for one object: data, proof index, and the sink's journal
/// with one 4 KiB block for its header. Filesystem metadata is not included.
pub fn footprint(len: u64) -> Option<u64> {
    len.div_ceil(GROUP)
        .checked_mul(32)?
        .checked_add(4096)?
        .checked_add(proof::index_len(len))?
        .checked_add(len)
}

impl Node {
    /// Create the directory. It must not exist, so a node is never made over
    /// other data or on an empty mount point by accident.
    pub fn create(
        dir: impl AsRef<Path>,
        id: MemberId,
        authority: AuthorityId,
        config: NodeConfig,
    ) -> Result<Self, Error> {
        let dir = dir.as_ref();
        fs::create_dir(dir).map_err(at("create node directory"))?;
        for sub in ["blob", "blob/b3", "proof", "proof/b3"] {
            fs::create_dir(dir.join(sub)).map_err(at("create node directory"))?;
        }
        let conn = db::create(&dir.join("node.db"), &SCHEMA, |tx| {
            tx.execute(
                "INSERT INTO node VALUES (1, ?1, ?2, 0, 0)",
                params![id.0, authority.0],
            )?;
            Ok(())
        })?;
        for sub in ["blob", "proof", "."] {
            sync_dir(&dir.join(sub))?;
        }
        let parent = match dir.parent() {
            Some(p) if !p.as_os_str().is_empty() => p,
            _ => Path::new("."),
        };
        sync_dir(parent)?;
        Self::assemble(dir, id, conn, config)
    }

    /// Open an existing node and finish any interrupted erase. The expected id
    /// catches swapped disks.
    pub fn open(dir: impl AsRef<Path>, id: MemberId, config: NodeConfig) -> Result<Self, Error> {
        let dir = dir.as_ref();
        let conn = db::open(&dir.join("node.db"), &SCHEMA)?;
        let stored: [u8; 32] = conn.query_row("SELECT id FROM node", [], |r| r.get(0))?;
        if stored != id.0 {
            return Err(Error::WrongNode);
        }
        let node = Self::assemble(dir, id, conn, config)?;
        while let Some((root, len, epoch)) = node.interrupted()? {
            node.finish_erase(&Pin { root, len }, epoch)?;
        }
        Ok(node)
    }

    fn assemble(
        dir: &Path,
        id: MemberId,
        conn: Connection,
        config: NodeConfig,
    ) -> Result<Self, Error> {
        let dir = dir.canonicalize().map_err(at("resolve node directory"))?;
        Ok(Self {
            id,
            objects: dir.join("blob/b3"),
            index: dir.join("proof/b3"),
            conn,
            config,
            lease: Cell::new(None),
        })
    }

    fn interrupted(&self) -> Result<Option<([u8; 32], u64, u64)>, Error> {
        Ok(self
            .conn
            .query_row(
                "SELECT root, len, epoch FROM object WHERE state = 'deleting' LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?)
    }

    pub fn id(&self) -> MemberId {
        self.id
    }

    /// Last policy epoch this node obeyed in full.
    pub fn epoch(&self) -> Result<u64, Error> {
        Ok(self
            .conn
            .query_row("SELECT epoch FROM node", [], |r| r.get(0))?)
    }

    pub fn usage(&self) -> Result<Usage, Error> {
        let charged =
            self.conn
                .query_row("SELECT coalesce(sum(charged), 0) FROM object", [], |r| {
                    r.get(0)
                })?;
        Ok(Usage {
            charged,
            quota: self.config.quota_bytes,
        })
    }

    pub fn state(&self, root: &[u8; 32]) -> Result<Option<State>, Error> {
        Ok(self.row(root)?.map(|r| r.state))
    }

    pub(crate) fn row(&self, root: &[u8; 32]) -> Result<Option<Row>, Error> {
        Ok(self
            .conn
            .query_row(
                "SELECT len, state FROM object WHERE root = ?1",
                [root],
                |r| {
                    let state = match r.get_ref(1)?.as_str()? {
                        "filling" => State::Filling,
                        "held" => State::Held,
                        "damaged" => State::Damaged,
                        _ => State::Deleting,
                    };
                    Ok(Row {
                        len: r.get(0)?,
                        state,
                    })
                },
            )
            .optional()?)
    }

    /// The receipt, if the copy is currently believed good.
    pub fn receipt(&self, root: &[u8; 32]) -> Result<Option<Receipt>, Error> {
        Ok(self
            .conn
            .query_row(
                "SELECT len, epoch, seq FROM object WHERE root = ?1 AND state = 'held'",
                [root],
                |r| {
                    Ok(Receipt {
                        node: self.id,
                        root: *root,
                        len: r.get(0)?,
                        epoch: r.get(1)?,
                        verified_seq: r.get(2)?,
                    })
                },
            )
            .optional()?)
    }

    /// The tombstone epoch under which this node erased `root`.
    pub fn erased(&self, root: &[u8; 32]) -> Result<Option<u64>, Error> {
        Ok(self
            .conn
            .query_row("SELECT epoch FROM erased WHERE root = ?1", [root], |r| {
                r.get(0)
            })
            .optional()?)
    }

    /// Filesystem device, to show when two nodes share one.
    pub fn device(&self) -> Result<u64, Error> {
        Ok(fs::metadata(&self.objects).map_err(at("stat node"))?.dev())
    }

    // --- authority ----------------------------------------------------------

    /// Obey every tombstone, then take a new lease. `now` is seconds on a
    /// monotonic clock, read before this call.
    ///
    /// A revoked node still erases first. If the authority cannot be reached
    /// an older lease runs out by itself. Any other failure ends it now.
    pub fn renew(&self, authority: &dyn Authority, now: u64) -> Result<u64, Error> {
        let result = self.renew_inner(authority, now);
        if !matches!(result, Ok(_) | Err(Error::Authority(_))) {
            self.lease.set(None);
        }
        result
    }

    fn renew_inner(&self, authority: &dyn Authority, now: u64) -> Result<u64, Error> {
        let followed: [u8; 32] = self
            .conn
            .query_row("SELECT authority FROM node", [], |r| r.get(0))?;
        if authority.id()?.0 != followed {
            return Err(Error::WrongAuthority);
        }
        let epoch = authority.epoch()?;
        let mut seen = self.epoch()?;
        if epoch < seen {
            return Err(Error::RolledBack {
                seen,
                offered: epoch,
            });
        }
        if epoch > seen {
            // The old lease was for an older policy.
            self.lease.set(None);
        }
        while seen < epoch {
            let page = authority.deleted_after(seen, PAGE)?;
            for tomb in &page {
                if tomb.epoch <= seen {
                    return Err(Error::Invalid("authority tombstones are out of order"));
                }
                self.erase(&tomb.root, tomb.epoch)?;
                seen = tomb.epoch;
                self.advance(seen)?;
            }
            if page.len() < PAGE as usize {
                break;
            }
        }
        if epoch > seen {
            self.advance(epoch)?;
        }
        // A tombstone may have arrived after `epoch` was read. All up to `seen`
        // are done, and membership is read after them.
        let epoch = epoch.max(seen);
        self.approved(authority)?;
        self.lease.set(Some(now));
        Ok(epoch)
    }

    fn advance(&self, epoch: u64) -> Result<(), Error> {
        self.conn
            .execute("UPDATE node SET epoch = max(epoch, ?1)", [epoch])?;
        Ok(())
    }

    pub(crate) fn approved(&self, authority: &dyn Authority) -> Result<Member, Error> {
        match authority.member(self.id)? {
            Some(m) if m.revoked => Err(Error::Revoked),
            Some(m) if m.kind == Kind::Node => Ok(m),
            _ => Err(Error::NotApproved),
        }
    }

    /// Extend the lease at a window boundary. Never erases, because the caller
    /// may have this object's files open.
    pub(crate) fn extend(
        &self,
        authority: &dyn Authority,
        epoch: u64,
        now: u64,
    ) -> Result<(), Error> {
        if self.epoch()? != epoch || authority.epoch()? != epoch {
            return Err(Error::PolicyChanged);
        }
        self.approved(authority)?;
        self.lease.set(Some(now));
        Ok(())
    }

    fn leased(&self, now: u64) -> Result<(), Error> {
        match self.lease.get() {
            // A clock that went backwards is not a lease either.
            Some(from) if now >= from && now - from < LEASE_SECS => Ok(()),
            _ => Err(Error::Stale),
        }
    }

    // --- serving --------------------------------------------------------------

    /// One `bao-g16-v1` body from a held copy, under a live lease. The caller
    /// authorizes the reader. A proof failure withdraws the receipt.
    pub fn proof_body(&self, pin: &Pin, at: Interval, now: u64) -> Result<Vec<u8>, Error> {
        match self.row(&pin.root)? {
            Some(r) if r.state == State::Held => self.salvage_body(pin, at, now),
            Some(r) if r.state == State::Damaged => Err(Error::Damaged),
            _ => Err(Error::NotHeld),
        }
    }

    /// As [`Self::proof_body`], and also from a damaged copy. A window that
    /// still proves itself is as good as one from a complete copy.
    pub(crate) fn salvage_body(&self, pin: &Pin, at: Interval, now: u64) -> Result<Vec<u8>, Error> {
        self.leased(now)?;
        if at.end.saturating_sub(at.start) > MAX_INTERVAL {
            return Err(Error::TooLarge);
        }
        let held = match self.row(&pin.root)? {
            Some(r) if r.len != pin.len => return Err(Error::LengthConflict),
            Some(r) if r.state == State::Held => true,
            Some(r) if r.state == State::Damaged => false,
            _ => return Err(Error::NotHeld),
        };
        let body = match self.window(pin, at) {
            Err(Error::Io(_, e)) if e.kind() == io::ErrorKind::NotFound => None,
            other => other?,
        };
        if body.is_none() && held {
            self.mark_damaged(&pin.root)?;
        }
        body.ok_or(Error::Damaged)
    }

    /// Prove one local window without a lease. Nothing leaves the node.
    pub(crate) fn window(&self, pin: &Pin, at: Interval) -> Result<Option<Vec<u8>>, Error> {
        let object = open_read(&self.objects.join(name(&pin.root)))?;
        let index = open_read(&self.index.join(name(&pin.root)))?;
        Ok(proof::body(&object, &index, pin, at)?)
    }

    // --- filling --------------------------------------------------------------

    /// Reserve space durably before any byte is fetched. An existing row keeps
    /// its reservation.
    pub(crate) fn begin(
        &self,
        authority: &dyn Authority,
        pin: &Pin,
        epoch: u64,
    ) -> Result<(), Error> {
        if self.epoch()? != epoch {
            return Err(Error::PolicyChanged);
        }
        match authority.object(&pin.root)? {
            ObjectRule::Live { len, .. } if len == pin.len => {}
            ObjectRule::Live { .. } => return Err(Error::LengthConflict),
            ObjectRule::Deleted => return Err(Error::Deleted),
            ObjectRule::Unknown => return Err(Error::NotPinned),
        }
        let needed = footprint(pin.len).ok_or(Error::TooLarge)?;
        let tx = db::immediate(&self.conn)?;
        if let Some(row) = self.row(&pin.root)? {
            return if row.len == pin.len && row.state != State::Deleting {
                Ok(())
            } else {
                Err(Error::LengthConflict)
            };
        }
        // Independent of the authority: what was erased here stays erased.
        if self.erased(&pin.root)?.is_some() {
            return Err(Error::Deleted);
        }
        let available = self
            .config
            .quota_bytes
            .saturating_sub(self.usage()?.charged);
        if needed > available {
            return Err(Error::Quota { needed, available });
        }
        // Other unfinished fills may still need all they reserved.
        let pending: u64 = self.conn.query_row(
            "SELECT coalesce(sum(charged), 0) FROM object WHERE state = 'filling'",
            [],
            |r| r.get(0),
        )?;
        let available = self.free()?.saturating_sub(pending);
        if needed > available {
            return Err(Error::DiskPressure { needed, available });
        }
        tx.execute(
            "INSERT INTO object VALUES (?1, ?2, 'filling', ?3, ?4, 0)",
            params![pin.root, pin.len, needed, epoch],
        )?;
        tx.commit()?;
        step(Step::Reserved);
        Ok(())
    }

    /// Bytes a new replica may use before it reaches `min_free_bytes`.
    fn free(&self) -> Result<u64, Error> {
        let s = rustix::fs::statvfs(&self.objects).map_err(|e| Error::Io("statvfs", e.into()))?;
        Ok(s.f_bavail
            .saturating_mul(s.f_frsize)
            .saturating_sub(self.config.min_free_bytes))
    }

    /// Start or resume. `None` when the object already has its final name.
    pub(crate) fn sink(&self, pin: Pin, window: u64) -> Result<Option<SparseSink>, Error> {
        let options = Options {
            max_window: window,
            max_windows: 1,
            publish_mode: 0o600,
        };
        match SparseSink::open(self.objects.join(name(&pin.root)), pin, options) {
            Ok((sink, _)) => Ok(Some(sink)),
            Err(SinkError::DestinationExists) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// Read the whole object back, rebuild its index, sync both and commit the
    /// receipt. This is the only way to [`State::Held`].
    pub(crate) fn seal(&self, pin: &Pin, epoch: u64) -> Result<Receipt, Error> {
        let name = name(&pin.root);
        let object = open_read(&self.objects.join(&name))?;
        object.sync_all().map_err(at("sync object"))?;
        sync_dir(&self.objects)?;
        drop_cache(&object);

        let scratch = self.index.join(format!(".{name}.tmp"));
        unlink(&scratch)?;
        let index = private()
            .write(true)
            .create_new(true)
            .open(&scratch)
            .map_err(at("create index"))?;
        match proof::build(&object, pin, &index) {
            Ok(true) => {}
            Ok(false) => {
                unlink(&scratch)?;
                self.mark_damaged(&pin.root)?;
                return Err(Error::Damaged);
            }
            Err(e) if is_full(&e) => {
                // Says nothing about the object. Try again with more room.
                unlink(&scratch)?;
                return Err(Error::Io("write index", e));
            }
            Err(_) => {
                // An unreadable object is not a copy.
                unlink(&scratch)?;
                self.mark_damaged(&pin.root)?;
                return Err(Error::Damaged);
            }
        }
        index.sync_all().map_err(at("sync index"))?;
        fs::rename(&scratch, self.index.join(&name)).map_err(at("publish index"))?;
        sync_dir(&self.index)?;
        step(Step::IndexRenamed);

        let tx = db::immediate(&self.conn)?;
        if self.epoch()? != epoch {
            return Err(Error::PolicyChanged);
        }
        let seq = self.next_seq()?;
        let changed = tx.execute(
            "UPDATE object SET state = 'held', epoch = ?2, seq = ?3
             WHERE root = ?1 AND state != 'deleting'",
            params![pin.root, epoch, seq],
        )?;
        if changed != 1 {
            return Err(Error::NotHeld);
        }
        tx.commit()?;
        step(Step::Sealed);
        self.receipt(&pin.root)?.ok_or(Error::NotHeld)
    }

    /// Call inside a transaction.
    fn next_seq(&self) -> Result<u64, Error> {
        Ok(self
            .conn
            .query_row("UPDATE node SET seq = seq + 1 RETURNING seq", [], |r| {
                r.get(0)
            })?)
    }

    // --- repair in place --------------------------------------------------------

    /// Open a damaged object for overwriting at its pinned length. `None` when
    /// the file is gone or is not ours alone to write. Then the name is free and
    /// the row goes back to `filling`.
    pub(crate) fn open_damaged(&self, pin: &Pin) -> Result<Option<File>, Error> {
        let path = self.objects.join(name(&pin.root));
        let file = match open_with(private().read(true).write(true), &path) {
            Ok(file) => file,
            Err(Error::UnsafeFile) => {
                // Drops the planted link, never what it points to.
                unlink(&path)?;
                self.set_state(&pin.root, State::Filling)?;
                return Ok(None);
            }
            Err(Error::Io(_, e)) if e.kind() == io::ErrorKind::NotFound => {
                self.set_state(&pin.root, State::Filling)?;
                return Ok(None);
            }
            Err(e) => return Err(e),
        };
        if file.metadata().map_err(at("stat object"))?.len() != pin.len {
            file.set_len(pin.len).map_err(at("size object"))?;
        }
        Ok(Some(file))
    }

    fn mark_damaged(&self, root: &[u8; 32]) -> Result<(), Error> {
        self.set_state(root, State::Damaged)
    }

    fn set_state(&self, root: &[u8; 32], state: State) -> Result<(), Error> {
        self.conn.execute(
            "UPDATE object SET state = ?2 WHERE root = ?1 AND state != 'deleting'",
            params![root, state.as_str()],
        )?;
        Ok(())
    }

    // --- scrub ------------------------------------------------------------------

    /// Read held copies, least recently verified first, and withdraw the
    /// receipt of any that fails. Needs no authority, so it also runs offline.
    ///
    /// Stops after the object that reaches `max_bytes`, or after
    /// `max_objects`. The next pass continues from there.
    pub fn scrub(&self, max_objects: u32, max_bytes: u64) -> Result<ScrubReport, Error> {
        let last: u64 = self
            .conn
            .query_row("SELECT seq FROM node", [], |r| r.get(0))?;
        let mut report = ScrubReport::default();
        loop {
            let next: Option<([u8; 32], u64)> = self
                .conn
                .query_row(
                    "SELECT root, len FROM object
                     WHERE state = 'held' AND seq <= ?1 ORDER BY seq LIMIT 1",
                    [last],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let Some((root, len)) = next else {
                report.complete = true;
                return Ok(report);
            };
            if report.objects >= u64::from(max_objects) || report.bytes >= max_bytes {
                return Ok(report);
            }
            report.objects += 1;
            report.bytes = report.bytes.saturating_add(len);
            if self.intact(&Pin { root, len })? {
                let tx = db::immediate(&self.conn)?;
                let seq = self.next_seq()?;
                tx.execute(
                    "UPDATE object SET seq = ?2 WHERE root = ?1",
                    params![root, seq],
                )?;
                tx.commit()?;
            } else {
                self.mark_damaged(&root)?;
                report.damaged.push(root);
            }
        }
    }

    /// Missing, altered and unreadable are damage. Failing to open a file for
    /// another reason, such as permissions, is an error and changes nothing.
    fn intact(&self, pin: &Pin) -> Result<bool, Error> {
        let mut files = Vec::with_capacity(2);
        for dir in [&self.objects, &self.index] {
            match open_read(&dir.join(name(&pin.root))) {
                Ok(f) => files.push(f),
                Err(Error::Io(_, e)) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
                Err(Error::UnsafeFile) => return Ok(false),
                Err(e) => return Err(e),
            }
        }
        files.iter().for_each(drop_cache);
        Ok(proof::check(&files[0], pin, &files[1]).unwrap_or(false))
    }

    // --- erase ------------------------------------------------------------------

    fn erase(&self, root: &[u8; 32], epoch: u64) -> Result<(), Error> {
        let Some(row) = self.row(root)? else {
            return Ok(());
        };
        self.conn.execute(
            "UPDATE object SET state = 'deleting', epoch = ?2 WHERE root = ?1",
            params![root, epoch],
        )?;
        step(Step::DeleteMarked);
        self.finish_erase(
            &Pin {
                root: *root,
                len: row.len,
            },
            epoch,
        )
    }

    fn finish_erase(&self, pin: &Pin, epoch: u64) -> Result<(), Error> {
        self.unlink_all(pin)?;
        let tx = db::immediate(&self.conn)?;
        tx.execute("DELETE FROM object WHERE root = ?1", [pin.root])?;
        tx.execute(
            "INSERT OR IGNORE INTO erased VALUES (?1, ?2)",
            params![pin.root, epoch],
        )?;
        tx.commit()?;
        step(Step::Erased);
        Ok(())
    }

    /// Give up an unfinished fill and its reservation. The object may be placed
    /// here again later.
    pub(crate) fn abandon(&self, root: &[u8; 32]) -> Result<(), Error> {
        let Some(row) = self.row(root)? else {
            return Ok(());
        };
        if row.state != State::Filling {
            return Ok(());
        }
        self.unlink_all(&Pin {
            root: *root,
            len: row.len,
        })?;
        self.conn
            .execute("DELETE FROM object WHERE root = ?1", [root])?;
        Ok(())
    }

    /// Unlink, not overwrite. An SSD may keep the ciphertext in spare blocks.
    fn unlink_all(&self, pin: &Pin) -> Result<(), Error> {
        let name = name(&pin.root);
        unlink(&self.objects.join(&name))?;
        step(Step::ObjectUnlinked);
        // Only the sink knows the names of its working files.
        if let Some(sink) = self.sink(*pin, GROUP)? {
            sink.discard()?;
        }
        unlink(&self.index.join(&name))?;
        unlink(&self.index.join(format!(".{name}.tmp")))?;
        sync_dir(&self.objects)?;
        sync_dir(&self.index)
    }
}

/// The recrypt layout: `blob/b3/{base58}`.
fn name(root: &[u8; 32]) -> String {
    bs58::encode(root).into_string()
}

/// New files are `0600` and no symlink or FIFO is followed.
fn private() -> OpenOptions {
    let mut o = OpenOptions::new();
    o.mode(0o600)
        .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32);
    o
}

fn is_full(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded
    )
}

fn open_read(path: &Path) -> Result<File, Error> {
    open_with(private().read(true), path)
}

fn open_with(options: &OpenOptions, path: &Path) -> Result<File, Error> {
    let file = options.open(path).map_err(|e| {
        if e.raw_os_error() == Some(rustix::io::Errno::LOOP.raw_os_error()) {
            Error::UnsafeFile
        } else {
            Error::Io("open stored file", e)
        }
    })?;
    guard(file)
}

/// A second hard link means the bytes are also someone else's to change.
fn guard(file: File) -> Result<File, Error> {
    let m = file.metadata().map_err(at("stat stored file"))?;
    if m.is_file() && m.nlink() == 1 {
        Ok(file)
    } else {
        Err(Error::UnsafeFile)
    }
}

fn unlink(path: &Path) -> Result<(), Error> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(Error::Io("unlink", e)),
        _ => Ok(()),
    }
}

fn sync_dir(path: &Path) -> Result<(), Error> {
    File::open(path)
        .and_then(|d| d.sync_all())
        .map_err(at("sync directory"))
}

/// Ask Linux to drop clean cached pages, so a check is more likely to read the
/// device. It is a hint. macOS has no per-file equivalent here.
fn drop_cache(file: &File) {
    #[cfg(target_os = "linux")]
    let _ = rustix::fs::fadvise(file, 0, None, rustix::fs::Advice::DontNeed);
    #[cfg(not(target_os = "linux"))]
    let _ = file;
}
