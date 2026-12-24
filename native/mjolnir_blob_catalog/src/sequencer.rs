// SPDX-License-Identifier: AGPL-3.0-or-later

//! The production [`JournalStore`]: one SQLite file on one host.
//!
//! The writer epoch and the entries share one database, so the epoch check and
//! the insert are one durable transaction. The [`Sequencer`] holds an exclusive
//! file lock for its whole life. A [`Catalog`](crate::Catalog) keeps its store
//! alive, so no replacement can open the journal while an old catalog could
//! still serve from it.
//!
//! See "The sequencer" in `README.md` for operation and recovery.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use mjolnir_blob_publication::{BlobRoot, NamespaceId, MAX_ENVELOPE_BYTES};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};

use crate::marker::{digest, MAX_MARKER_BYTES};
use crate::store::{commit_prefix, Created, JournalStore, StoreError, WriterEpoch};

const SCHEMA_VERSION: i32 = 1;
const SCHEMA: &str = include_str!("../migrations/sequencer_0001.sql");
/// Marks the file as ours: "mjsq".
const APPLICATION_ID: i32 = 0x6d6a_7371;

const JOURNAL: &str = "journal.sqlite";
/// A journal under construction. Never opened as the authority.
const PARTIAL: &str = "journal.sqlite.partial";
const LOCK: &str = "sequencer.lock";
/// In the lock file once this directory has held a journal.
const USED: &[u8] = b"provisioned\n";

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SequencerError {
    #[error("another process or handle holds this journal")]
    Locked,
    /// Never answered by creating one. Restore it, or find the right directory.
    #[error("there is no journal here")]
    Absent,
    #[error("this directory holds or held a journal")]
    AlreadyProvisioned,
    #[error("the journal belongs to another namespace")]
    WrongNamespace,
    #[error("journal schema version {0} is not supported")]
    UnsupportedSchema(i32),
    #[error("the journal is damaged: {0}")]
    Corrupt(&'static str),
    #[error("the snapshot does not have the trusted digest")]
    DigestMismatch,
    /// The snapshot is not the complete, latest state. Stay out of service.
    #[error("the snapshot is not at the attested frontier")]
    FrontierMismatch {
        snapshot: Box<Frontier>,
        attested: Box<Frontier>,
    },
    /// An earlier commit failed with an unknown result. Open the journal again.
    #[error("the journal needs to be opened again")]
    Halted,
    #[error("journal database failed")]
    Database(#[from] rusqlite::Error),
    #[error("journal file access failed")]
    Io(#[from] io::Error),
}

/// One exact state of one journal. Equal frontiers mean equal contents.
///
/// It changes with every create **and** every writer claim.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frontier {
    pub namespace: NamespaceId,
    /// Random identity given at provisioning.
    pub journal: [u8; 32],
    pub epoch: WriterEpoch,
    /// Envelopes and commit markers together.
    pub entries: u64,
    /// Covers every key and content, in insertion order.
    pub chain: BlobRoot,
}

/// Witness that a frontier is the last one the lost journal ever reached.
///
/// This crate cannot check that. It must come from a source independent of the
/// snapshot, and never from [`SnapshotManifest::frontier`], which only says what
/// the snapshot contains. The former primary must be stopped for good.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CurrentFrontier(Frontier);

impl CurrentFrontier {
    pub const fn attested(frontier: Frontier) -> Self {
        Self(frontier)
    }
}

/// Describes one exported file. Keep it apart from the file, so that whoever can
/// replace the file cannot replace the digest too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SnapshotManifest {
    /// BLAKE3 of the whole file.
    pub digest: BlobRoot,
    pub length: u64,
    /// What the snapshot contains. **Not** evidence that it is current.
    pub frontier: Frontier,
}

struct Inner {
    conn: Connection,
    /// This handle has made its one unconditional claim.
    claimed: bool,
    /// A commit failed, so memory and disk may disagree.
    halted: bool,
}

/// The durable journal of one namespace, on one host.
///
/// One handle serves one [`Catalog`](crate::Catalog). To replace the catalog,
/// drop both and open the sequencer again.
pub struct Sequencer {
    namespace: NamespaceId,
    inner: Mutex<Inner>,
    /// Released last, after the database is closed.
    _lock: Lock,
}

impl Sequencer {
    /// Create an empty journal in `dir`, an existing private directory.
    ///
    /// For the first setup of a namespace only. Never call it from a service
    /// start: an empty journal in place of a lost one forgets withdrawals. It
    /// refuses a directory that has held a journal, even if the file is gone.
    pub fn provision(dir: &Path, namespace: NamespaceId) -> Result<Self, SequencerError> {
        let lock = take_lock(dir)?;
        if was_used(&lock)? || dir.join(JOURNAL).try_exists()? {
            return Err(SequencerError::AlreadyProvisioned);
        }
        let partial = fresh_partial(dir)?;
        let mut conn = connect(&partial, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        durable(&conn)?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch(SCHEMA)?;
        tx.pragma_update(None, "application_id", APPLICATION_ID)?;
        tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        tx.execute(
            "INSERT INTO sequencer VALUES (1, ?1, randomblob(32), 0, 0, ?2)",
            params![namespace.as_bytes(), [0u8; 32]],
        )?;
        tx.commit()?;
        conn.close().map_err(|(_, error)| error)?;
        install(dir)?;
        Self::start(dir, namespace, lock)
    }

    /// Open the journal in `dir`. Never creates one.
    ///
    /// Reads and checks every entry. The result has no writer until a catalog
    /// reconciles.
    pub fn open(dir: &Path, namespace: NamespaceId) -> Result<Self, SequencerError> {
        let lock = take_lock(dir)?;
        Self::start(dir, namespace, lock)
    }

    fn start(dir: &Path, namespace: NamespaceId, lock: Lock) -> Result<Self, SequencerError> {
        let path = dir.join(JOURNAL);
        if !path.try_exists()? {
            return Err(SequencerError::Absent);
        }
        let conn = connect(&path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        durable(&conn)?;
        verify(&conn, namespace)?;
        if !was_used(&lock)? {
            (&lock.0).write_all(USED)?;
            lock.0.sync_all()?;
            sync_dir(dir)?;
        }
        Ok(Self {
            namespace,
            inner: Mutex::new(Inner {
                conn,
                claimed: false,
                halted: false,
            }),
            _lock: lock,
        })
    }

    pub fn namespace(&self) -> NamespaceId {
        self.namespace
    }

    /// The present state. See [`CurrentFrontier`] before relying on a copy.
    pub fn frontier(&self) -> Result<Frontier, SequencerError> {
        frontier(&self.running()?.conn)
    }

    /// Write one consistent copy to `dest`, which must not exist, and check it.
    ///
    /// Creates wait while the copy is made. The file is durable and closed on
    /// return, so it can be sent elsewhere. On an error `dest` is removed.
    pub fn export_snapshot(&self, dest: &Path) -> Result<SnapshotManifest, SequencerError> {
        private().create_new(true).open(dest)?;
        let exported = self.export_into(dest);
        if exported.is_err() {
            // Best effort. The first error matters more.
            let _ = fs::remove_file(dest);
        }
        exported
    }

    fn export_into(&self, dest: &Path) -> Result<SnapshotManifest, SequencerError> {
        let target = dest
            .to_str()
            .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        let expected = {
            let inner = self.running()?;
            // SQLite accepts an existing target only while it is empty.
            inner.conn.execute("VACUUM INTO ?1", [target])?;
            frontier(&inner.conn)?
        };
        File::open(dest)?.sync_all()?;
        sync_dir(match dest.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent,
            _ => Path::new("."),
        })?;
        let conn = connect(dest, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        if verify(&conn, self.namespace)? != expected {
            return Err(SequencerError::Corrupt("the snapshot differs"));
        }
        conn.close().map_err(|(_, error)| error)?;
        let (digest, length) = copy_hashed(File::open(dest)?, io::sink())?;
        Ok(SnapshotManifest {
            digest,
            length,
            frontier: expected,
        })
    }

    /// Replace a lost journal from a snapshot, or refuse.
    ///
    /// `digest` comes from the [`SnapshotManifest`], kept apart from the file.
    /// `current` is the caller's independent evidence of where the lost journal
    /// ended. Anything older, newer or different is refused, because a missing
    /// commit may be a withdrawal. There is no way to force it.
    ///
    /// `dir` must not hold a journal. Move a damaged one away first, and leave
    /// `sequencer.lock` where it is: it keeps a running former service out. After
    /// a restore, also hold reclamation for 24 hours.
    pub fn restore(
        dir: &Path,
        namespace: NamespaceId,
        snapshot: &Path,
        digest: BlobRoot,
        current: CurrentFrontier,
    ) -> Result<Self, SequencerError> {
        let lock = take_lock(dir)?;
        if dir.join(JOURNAL).try_exists()? {
            return Err(SequencerError::AlreadyProvisioned);
        }
        // A rollback journal left by the lost file must not meet the new one.
        remove_if_present(&dir.join(format!("{JOURNAL}-journal")))?;
        let partial = fresh_partial(dir)?;
        // Hash the bytes that are kept, before SQLite reads any of them.
        let mut copy = OpenOptions::new().write(true).open(&partial)?;
        let (found, _) = copy_hashed(File::open(snapshot)?, &mut copy)?;
        copy.sync_all()?;
        drop(copy);
        if found != digest {
            fs::remove_file(&partial)?;
            return Err(SequencerError::DigestMismatch);
        }
        let conn = connect(&partial, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let contents = verify(&conn, namespace)?;
        conn.close().map_err(|(_, error)| error)?;
        if contents != current.0 {
            fs::remove_file(&partial)?;
            return Err(SequencerError::FrontierMismatch {
                snapshot: Box::new(contents),
                attested: Box::new(current.0),
            });
        }
        install(dir)?;
        Self::start(dir, namespace, lock)
    }

    fn running(&self) -> Result<MutexGuard<'_, Inner>, SequencerError> {
        let inner = self.inner.lock().map_err(|_| SequencerError::Halted)?;
        if inner.halted {
            return Err(SequencerError::Halted);
        }
        Ok(inner)
    }

    fn ready(&self) -> Result<MutexGuard<'_, Inner>, StoreError> {
        self.running().map_err(|_| StoreError::Unavailable)
    }
}

// --- files -----------------------------------------------------------------------

fn private() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.read(true).write(true).mode(0o600);
    options
}

/// Unlocks explicitly. A process that is being started briefly shares our open
/// files, and closing ours would leave its copy holding the lock.
struct Lock(File);

impl Drop for Lock {
    fn drop(&mut self) {
        // Closing the file is the fallback.
        let _ = self.0.unlock();
    }
}

fn take_lock(dir: &Path) -> Result<Lock, SequencerError> {
    let lock = private()
        .create(true)
        .truncate(false)
        .open(dir.join(LOCK))?;
    match lock.try_lock() {
        Ok(()) => Ok(Lock(lock)),
        Err(TryLockError::WouldBlock) => Err(SequencerError::Locked),
        Err(TryLockError::Error(error)) => Err(error.into()),
    }
}

fn was_used(lock: &Lock) -> io::Result<bool> {
    Ok(lock.0.metadata()?.len() > 0)
}

fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// An empty file, in place of any that an interrupted attempt left. The caller
/// holds the lock.
fn fresh_partial(dir: &Path) -> io::Result<PathBuf> {
    let path = dir.join(PARTIAL);
    remove_if_present(&path)?;
    remove_if_present(&dir.join(format!("{PARTIAL}-journal")))?;
    private().create_new(true).open(&path)?;
    Ok(path)
}

/// Give a finished journal its name. The caller holds the lock and has checked
/// that the name is free.
fn install(dir: &Path) -> io::Result<()> {
    let partial = dir.join(PARTIAL);
    File::open(&partial)?.sync_all()?;
    fs::rename(&partial, dir.join(JOURNAL))?;
    remove_if_present(&dir.join(format!("{PARTIAL}-journal")))?;
    sync_dir(dir)
}

fn sync_dir(path: &Path) -> io::Result<()> {
    File::open(path)?.sync_all()
}

fn copy_hashed(mut from: impl Read, mut to: impl Write) -> io::Result<(BlobRoot, u64)> {
    let mut hasher = blake3::Hasher::new();
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let read = match from.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        hasher.update(&buffer[..read]);
        to.write_all(&buffer[..read])?;
    }
    let digest = BlobRoot::from_bytes(*hasher.finalize().as_bytes());
    Ok((digest, hasher.count()))
}

// --- database --------------------------------------------------------------------

fn connect(path: &Path, access: OpenFlags) -> Result<Connection, SequencerError> {
    // No CREATE flag, and no URI: a path is only ever a path.
    let conn = Connection::open_with_flags(path, access | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    conn.busy_timeout(Duration::ZERO)?;
    conn.pragma_update(None, "trusted_schema", false)?;
    Ok(conn)
}

/// Every commit reaches the disk before it returns.
///
/// A rollback journal, not WAL: at rest the one file holds every commit, so
/// losing a side file cannot silently drop acknowledged ones.
fn durable(conn: &Connection) -> Result<(), SequencerError> {
    conn.pragma_update(None, "locking_mode", "EXCLUSIVE")?;
    let mode: String =
        conn.pragma_update_and_check(None, "journal_mode", "TRUNCATE", |row| row.get(0))?;
    if mode != "truncate" {
        return Err(SequencerError::Corrupt("unexpected journal mode"));
    }
    conn.pragma_update(None, "synchronous", "EXTRA")?;
    // macOS needs this for a flush that reaches the disk. No effect elsewhere.
    conn.pragma_update(None, "fullfsync", true)?;
    Ok(())
}

fn frontier(conn: &Connection) -> Result<Frontier, SequencerError> {
    Ok(conn.query_row(
        "SELECT ns, journal, epoch, entries, chain FROM sequencer",
        [],
        |row| {
            Ok(Frontier {
                namespace: NamespaceId::from_bytes(row.get(0)?),
                journal: row.get(1)?,
                epoch: WriterEpoch(row.get(2)?),
                entries: row.get(3)?,
                chain: BlobRoot::from_bytes(row.get(4)?),
            })
        },
    )?)
}

/// `BLAKE3(previous chain, content digest, key)`. The first two have fixed
/// lengths, so the encoding is unambiguous.
fn link(chain: BlobRoot, content: BlobRoot, key: &str) -> BlobRoot {
    let mut bytes = Vec::with_capacity(64 + key.len());
    bytes.extend_from_slice(chain.as_bytes());
    bytes.extend_from_slice(content.as_bytes());
    bytes.extend_from_slice(key.as_bytes());
    digest(&bytes)
}

fn schema(conn: &Connection) -> rusqlite::Result<Vec<(String, Option<String>)>> {
    conn.prepare("SELECT name, sql FROM sqlite_schema ORDER BY name")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect()
}

/// Check the whole file: format, namespace, every entry and the chain.
fn verify(conn: &Connection, namespace: NamespaceId) -> Result<Frontier, SequencerError> {
    let pragma =
        |name: &str| conn.query_row(&format!("PRAGMA {name}"), [], |row| row.get::<_, i32>(0));
    if pragma("application_id")? != APPLICATION_ID {
        return Err(SequencerError::Corrupt("not a sequencer journal"));
    }
    let version = pragma("user_version")?;
    if version != SCHEMA_VERSION {
        return Err(SequencerError::UnsupportedSchema(version));
    }
    let model = Connection::open_in_memory()?;
    model.execute_batch(SCHEMA)?;
    if schema(conn)? != schema(&model)? {
        return Err(SequencerError::Corrupt("unexpected schema"));
    }
    let intact: String = conn.query_row("PRAGMA integrity_check(1)", [], |row| row.get(0))?;
    if intact != "ok" {
        return Err(SequencerError::Corrupt("the integrity check failed"));
    }
    let stored = frontier(conn)?;
    if stored.namespace != namespace {
        return Err(SequencerError::WrongNamespace);
    }

    let mut chain = BlobRoot::from_bytes([0; 32]);
    let mut count = 0;
    let mut entries = conn.prepare("SELECT seq, key, digest, bytes FROM entries ORDER BY seq")?;
    let mut rows = entries.query([])?;
    while let Some(row) = rows.next()? {
        count += 1;
        let key: String = row.get(1)?;
        let content = BlobRoot::from_bytes(row.get(2)?);
        let bytes: Vec<u8> = row.get(3)?;
        if row.get::<_, u64>(0)? != count
            || max_bytes(namespace, &key).is_none_or(|max| bytes.len() > max)
            || digest(&bytes) != content
        {
            return Err(SequencerError::Corrupt("a bad entry"));
        }
        chain = link(chain, content, &key);
    }
    if (count, chain) != (stored.entries, stored.chain) {
        return Err(SequencerError::Corrupt("the history is not complete"));
    }
    if count > 0 && stored.epoch.0 == 0 {
        return Err(SequencerError::Corrupt("entries without a writer"));
    }
    Ok(stored)
}

/// The size limit for `key`, or `None` if it is not a journal key of `ns`.
fn max_bytes(ns: NamespaceId, key: &str) -> Option<usize> {
    if let Some(index) = key.strip_prefix(&commit_prefix(ns)) {
        let index = index.len() == 20 && index.bytes().all(|b| b.is_ascii_digit());
        return index.then_some(MAX_MARKER_BYTES);
    }
    if let Some(name) = key.strip_prefix(&format!("{}storage-v1/", root(ns))) {
        return name
            .parse::<BlobRoot>()
            .ok()
            .filter(|id| id.to_string() == name)
            .map(|_| 4096);
    }
    let name = key.strip_prefix(&format!("{}envelopes/", root(ns)))?;
    let canonical = name
        .parse::<BlobRoot>()
        .is_ok_and(|root| root.to_string() == name);
    canonical.then_some(MAX_ENVELOPE_BYTES)
}

/// `publication/v1/{ns}/`
fn root(ns: NamespaceId) -> String {
    format!("publication/v1/{ns}/")
}

// --- the store -------------------------------------------------------------------

/// A failure before `COMMIT`. The transaction is rolled back, but claim no more
/// than [`StoreError::Unavailable`] after a database error.
fn failed(_: rusqlite::Error) -> StoreError {
    StoreError::Unavailable
}

/// Run `change` in one durable transaction. If the commit or the rollback itself
/// fails the result is unknown, so nothing more is answered until the file is
/// opened and checked again.
fn transact<T>(
    inner: &mut Inner,
    change: impl FnOnce(&Connection, Frontier) -> Result<T, StoreError>,
) -> Result<T, StoreError> {
    let tx = inner
        .conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(failed)?;
    let changed = frontier(&tx)
        .map_err(|_| StoreError::Unavailable)
        .and_then(|now| change(&tx, now));
    let ended = match changed {
        Ok(_) => tx.commit(),
        // Reads share this connection. They must not see what was not undone.
        Err(_) => tx.rollback(),
    };
    if ended.is_err() {
        inner.halted = true;
        return Err(StoreError::Unavailable);
    }
    changed
}

impl JournalStore for Sequencer {
    /// `None` works once per handle, for the catalog that owns it. Another one
    /// gets [`StoreError::Fenced`], so it cannot displace a catalog that is
    /// still serving.
    fn claim_writer(&self, held: Option<WriterEpoch>) -> Result<WriterEpoch, StoreError> {
        let mut inner = self.ready()?;
        if held.is_none() && inner.claimed {
            return Err(StoreError::Fenced);
        }
        let next = transact(&mut inner, |tx, now| {
            if held.is_some_and(|held| held != now.epoch) {
                return Err(StoreError::Fenced);
            }
            let next = now.epoch.0.checked_add(1);
            let next = next
                .filter(|next| i64::try_from(*next).is_ok())
                .ok_or(StoreError::NotWritten)?;
            tx.execute("UPDATE sequencer SET epoch = ?1", [next])
                .map_err(failed)?;
            Ok(WriterEpoch(next))
        })?;
        inner.claimed = true;
        Ok(next)
    }

    /// Keys outside this namespace's journal and oversized objects are
    /// [`StoreError::NotWritten`].
    fn create(&self, epoch: WriterEpoch, key: &str, bytes: &[u8]) -> Result<Created, StoreError> {
        if max_bytes(self.namespace, key).is_none_or(|max| bytes.len() > max) {
            return Err(StoreError::NotWritten);
        }
        let mut inner = self.ready()?;
        transact(&mut inner, |tx, now| {
            if epoch != now.epoch {
                return Err(StoreError::Fenced);
            }
            let exists: bool = tx
                .query_row(
                    "SELECT EXISTS (SELECT 1 FROM entries WHERE key = ?1)",
                    [key],
                    |row| row.get(0),
                )
                .map_err(failed)?;
            if exists {
                return Ok(Created::Exists);
            }
            let content = digest(bytes);
            let seq = now.entries + 1;
            tx.execute(
                "INSERT INTO entries VALUES (?1, ?2, ?3, ?4)",
                params![seq, key, content.as_bytes(), bytes],
            )
            .map_err(failed)?;
            tx.execute(
                "UPDATE sequencer SET entries = ?1, chain = ?2",
                params![seq, link(now.chain, content, key).as_bytes()],
            )
            .map_err(failed)?;
            Ok(Created::New)
        })
    }

    fn read(&self, key: &str, limit: usize) -> Result<Option<Vec<u8>>, StoreError> {
        // "Absent" would be a false answer about a key that cannot exist here.
        max_bytes(self.namespace, key).ok_or(StoreError::NotWritten)?;
        let inner = self.ready()?;
        let found = inner
            .conn
            .query_row(
                "SELECT length(bytes), digest, bytes FROM entries WHERE key = ?1",
                [key],
                |row| {
                    if row.get::<_, u64>(0)? > limit as u64 {
                        return Ok(None);
                    }
                    let content = BlobRoot::from_bytes(row.get(1)?);
                    let bytes: Vec<u8> = row.get(2)?;
                    Ok((digest(&bytes) == content).then_some(bytes))
                },
            )
            .optional()
            .map_err(failed)?;
        match found {
            None => Ok(None),
            // Too long, or damaged.
            Some(None) => Err(StoreError::Conflicting),
            Some(bytes) => Ok(bytes),
        }
    }

    fn list(
        &self,
        prefix: &str,
        after: Option<&str>,
        limit: usize,
    ) -> Result<Vec<String>, StoreError> {
        if !prefix.starts_with(&root(self.namespace)) {
            return Err(StoreError::NotWritten);
        }
        let inner = self.ready()?;
        // Keys sort by byte, so the ones under a prefix are together.
        let mut query = inner
            .conn
            .prepare("SELECT key FROM entries WHERE key >= ?1 AND key > ?2 ORDER BY key")
            .map_err(failed)?;
        let rows = query
            .query_map([prefix, after.unwrap_or("")], |row| row.get::<_, String>(0))
            .map_err(failed)?;
        rows.take_while(|key| key.as_ref().map_or(true, |key| key.starts_with(prefix)))
            .take(limit)
            .collect::<Result<_, _>>()
            .map_err(failed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_commit_halts_everything_until_opened_again() {
        let dir = tempfile::tempdir().unwrap();
        let ns = NamespaceId::from_bytes([1; 32]);
        let sequencer = Sequencer::provision(dir.path(), ns).unwrap();
        let epoch = sequencer.claim_writer(None).unwrap();
        let before = sequencer.frontier().unwrap();
        {
            let mut inner = sequencer.inner.lock().unwrap();
            // A violated deferred constraint fails at COMMIT, like a full disk.
            inner
                .conn
                .execute_batch(
                    "PRAGMA foreign_keys = ON;
                     CREATE TEMP TABLE parent (id INTEGER PRIMARY KEY);
                     CREATE TEMP TABLE child (
                       id INTEGER REFERENCES parent DEFERRABLE INITIALLY DEFERRED);",
                )
                .unwrap();
            let result = transact(&mut inner, |tx, _| {
                tx.execute("UPDATE sequencer SET epoch = 9", []).unwrap();
                tx.execute("INSERT INTO child VALUES (1)", []).unwrap();
                Ok(())
            });
            assert_eq!(result, Err(StoreError::Unavailable));
        }
        let key = format!("{}{:020}", commit_prefix(ns), 1);
        let unavailable = StoreError::Unavailable;
        assert_eq!(sequencer.create(epoch, &key, b"x"), Err(unavailable));
        assert_eq!(sequencer.read(&key, 9), Err(unavailable));
        assert_eq!(
            sequencer.list(&commit_prefix(ns), None, 9),
            Err(unavailable)
        );
        assert_eq!(sequencer.claim_writer(Some(epoch)), Err(unavailable));
        assert!(matches!(
            sequencer.export_snapshot(&dir.path().join("copy")),
            Err(SequencerError::Halted)
        ));
        assert!(!dir.path().join("copy").exists());
        drop(sequencer);
        let sequencer = Sequencer::open(dir.path(), ns).unwrap();
        assert_eq!(sequencer.frontier().unwrap(), before);
    }

    #[test]
    fn dropping_frees_the_journal_even_while_processes_start() {
        let dir = tempfile::tempdir().unwrap();
        let ns = NamespaceId::from_bytes([1; 32]);
        drop(Sequencer::provision(dir.path(), ns).unwrap());
        let done = std::sync::atomic::AtomicBool::new(false);
        let failure = std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    while !done.load(std::sync::atomic::Ordering::Relaxed) {
                        let _ = std::process::Command::new("true").status();
                    }
                });
            }
            let failure = (0..200).find_map(|_| Sequencer::open(dir.path(), ns).err());
            done.store(true, std::sync::atomic::Ordering::Relaxed);
            failure
        });
        assert!(failure.is_none(), "{failure:?}");
    }

    #[test]
    fn commits_are_flushed_and_the_file_is_exclusive() {
        let dir = tempfile::tempdir().unwrap();
        let ns = NamespaceId::from_bytes([1; 32]);
        drop(Sequencer::provision(dir.path(), ns).unwrap());
        let sequencer = Sequencer::open(dir.path(), ns).unwrap();
        sequencer.claim_writer(None).unwrap();
        let inner = sequencer.inner.lock().unwrap();
        let pragma = |name: &str| {
            let value = |row: &rusqlite::Row<'_>| row.get::<_, rusqlite::types::Value>(0);
            let value = inner.conn.query_row(&format!("PRAGMA {name}"), [], value);
            format!("{:?}", value.unwrap())
        };
        assert_eq!(pragma("journal_mode"), "Text(\"truncate\")");
        assert_eq!(pragma("synchronous"), "Integer(3)");
        assert_eq!(pragma("fullfsync"), "Integer(1)");
        assert_eq!(pragma("locking_mode"), "Text(\"exclusive\")");
        // Tools that ignore our lock file are kept out by SQLite's own lock.
        let other = Connection::open(dir.path().join(JOURNAL)).unwrap();
        assert!(frontier(&other).is_err());
    }

    #[test]
    fn an_error_inside_a_transaction_leaves_nothing_behind() {
        let dir = tempfile::tempdir().unwrap();
        let ns = NamespaceId::from_bytes([1; 32]);
        let sequencer = Sequencer::provision(dir.path(), ns).unwrap();
        let before = sequencer.frontier().unwrap();
        let result = transact(&mut sequencer.inner.lock().unwrap(), |tx, _| {
            tx.execute("UPDATE sequencer SET epoch = 9", []).unwrap();
            Err::<(), _>(StoreError::Fenced)
        });
        assert_eq!(result, Err(StoreError::Fenced));
        assert_eq!(sequencer.frontier().unwrap(), before);
        assert_eq!(sequencer.claim_writer(None), Ok(WriterEpoch(1)));
    }

    #[test]
    fn the_last_epoch_is_never_wrapped() {
        let dir = tempfile::tempdir().unwrap();
        let ns = NamespaceId::from_bytes([1; 32]);
        let sequencer = Sequencer::provision(dir.path(), ns).unwrap();
        let last = WriterEpoch(i64::MAX as u64);
        transact(&mut sequencer.inner.lock().unwrap(), |tx, _| {
            tx.execute("UPDATE sequencer SET epoch = ?1", [last.0])
                .map_err(failed)
        })
        .unwrap();
        assert_eq!(sequencer.claim_writer(None), Err(StoreError::NotWritten));
        assert_eq!(sequencer.frontier().unwrap().epoch, last);
    }
}
