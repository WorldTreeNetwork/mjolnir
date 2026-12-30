//! Per-name certificate store, and the one writer of everything in it.
//!
//! `names/<name>/` holds `bundle.pem` (key and chain), `attempt.json` (the
//! wait), `txt.json` (TXT records to delete), `authority` (who may replace the
//! certificate) and `provenance.json` (what produced the stored one). Whoever
//! decides on `authority` holds [`StoreLock`] from reading it to acting on it.
//!
//! The legacy `fullchain.pem`, `privkey.pem` and
//! `metadata.json` files are read by the old binary and are never written or
//! deleted here.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::catalog::{self, Material};
use crate::files::{self, read_record, read_regular};

#[derive(Debug)]
pub enum StoreError {
    Io(std::io::Error),
    Invalid(&'static str),
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "{e}"),
            Self::Invalid(m) => write!(f, "{m}"),
        }
    }
}

impl From<std::io::Error> for StoreError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

/// Who may replace a name's certificate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Authority {
    /// DNS-01, for a name the base configuration declares.
    Dns01,
    /// HTTP-01, for a name the base configuration declares.
    Http01,
    /// HTTP-01, on behalf of a name in the requests file.
    Request,
}

impl Authority {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Dns01 => "dns-01",
            Self::Http01 => "http-01",
            Self::Request => "request",
        }
    }

    pub fn parse(word: &str) -> Option<Self> {
        [Self::Dns01, Self::Http01, Self::Request]
            .into_iter()
            .find(|authority| authority.as_str() == word)
    }
}

/// What a name's directory says about its authority.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthorityRead {
    /// No directory, or one with neither an `authority` file nor a bundle.
    Unclaimed,
    /// The word in the file. A bundle without the file is `dns-01`: every
    /// certificate stored before the file existed came from that issuer.
    Word(Authority),
    /// The file is there and does not hold one of the words. Nobody acts.
    Blocked(String),
}

/// What produced a stored certificate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProducedBy {
    By(Authority),
    /// Reserved. Read and reported; nothing here writes it.
    Adopted,
    #[default]
    Unknown,
}

impl ProducedBy {
    fn parse(word: &str) -> Self {
        match word {
            "adopted" => Self::Adopted,
            word => Authority::parse(word).map_or(Self::Unknown, Self::By),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::By(authority) => authority.as_str(),
            Self::Adopted => "adopted",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct Leaf {
    sha256: String,
    by: String,
    stored_unix: u64,
}

#[derive(Debug, Serialize, Deserialize)]
struct ProvenanceFile {
    v: u32,
    leaves: Vec<Leaf>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AttemptRecord {
    pub next_permitted_unix: u64,
    pub backoff_secs: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TxtId {
    pub zone: String,
    pub id: String,
}

/// Only `NotFound` means there is no attempt. Anything else must not be ordered.
#[derive(Debug)]
pub enum AttemptRead {
    Absent,
    Present(AttemptRecord),
    Unreadable(String),
}

pub fn bundle_dir_name(name: &str) -> String {
    match name.strip_prefix("*.") {
        Some(rest) => format!("_wildcard.{rest}"),
        None => name.to_owned(),
    }
}

pub fn name_from_dir(dir_name: &str) -> String {
    match dir_name.strip_prefix("_wildcard.") {
        Some(rest) => format!("*.{rest}"),
        None => dir_name.to_owned(),
    }
}

const AUTHORITY_MAX: u64 = 64;
const PROVENANCE_MAX: u64 = 64 * 1024;
/// The entry of the bundle in place and the one of the bundle being stored.
const PROVENANCE_ENTRIES: usize = 2;

pub fn name_dir(root: &Path, name: &str) -> PathBuf {
    root.join("names").join(bundle_dir_name(name))
}

pub fn attempt_path(root: &Path, name: &str) -> PathBuf {
    name_dir(root, name).join("attempt.json")
}

pub fn bundle_path(root: &Path, name: &str) -> PathBuf {
    name_dir(root, name).join("bundle.pem")
}

pub fn read_attempt(root: &Path, name: &str) -> AttemptRead {
    match look(&attempt_path(root, name), 64 * 1024) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => AttemptRead::Absent,
        Err(e) => AttemptRead::Unreadable(e.to_string()),
        Ok(bytes) => match serde_json::from_slice::<AttemptRecord>(&bytes) {
            Ok(record) => match from_unix(record.next_permitted_unix) {
                Some(_) => AttemptRead::Present(record),
                None => AttemptRead::Unreadable("attempt time is out of range".into()),
            },
            Err(e) => AttemptRead::Unreadable(e.to_string()),
        },
    }
}

/// Every read of a file in the store.
fn look(path: &Path, max: u64) -> std::io::Result<Vec<u8>> {
    fault::check("read", path)?;
    read_regular(path, max)
}

/// Durably record the next permitted time. Failure means the caller must not order.
///
/// Every directory from the state root down is synced on every call. That a
/// directory exists does not show its entry was ever synced: the sync may have
/// failed the last time. The ancestors come first, so one that cannot be
/// synced leaves no record behind and the name is tried again on the next pass.
pub fn write_attempt(root: &Path, name: &str, record: &AttemptRecord) -> Result<(), StoreError> {
    let dir = name_dir(root, name);
    let bytes = serde_json::to_vec(record).map_err(|_| StoreError::Invalid("attempt json"))?;
    make_name_dir(root, &dir)?;
    replace_file(&dir.join("attempt.json"), &bytes, 0o600)?;
    crate::hooks::issue_gate("attempt:renamed");
    sync_dir(&dir)
}

/// Create a name's directory and sync every directory above it.
fn make_name_dir(root: &Path, dir: &Path) -> Result<(), StoreError> {
    fs::create_dir_all(dir)?;
    if let Some(state_root) = root.parent().filter(|p| !p.as_os_str().is_empty()) {
        sync_dir(state_root)?;
    }
    sync_dir(root)?;
    sync_dir(&root.join("names"))
}

pub fn authority_path(root: &Path, name: &str) -> PathBuf {
    name_dir(root, name).join("authority")
}

pub fn provenance_path(root: &Path, name: &str) -> PathBuf {
    name_dir(root, name).join("provenance.json")
}

pub fn read_authority(root: &Path, name: &str) -> AuthorityRead {
    let path = authority_path(root, name);
    let absent = |path: &Path| match fs::symlink_metadata(path) {
        Ok(_) => Ok(false),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(true),
        Err(e) => Err(AuthorityRead::Blocked(e.to_string())),
    };
    if let Err(err) = fault::check("read", &path) {
        return AuthorityRead::Blocked(err.to_string());
    }
    match absent(&path) {
        Err(blocked) => return blocked,
        Ok(true) => {
            return match absent(&bundle_path(root, name)) {
                Err(blocked) => blocked,
                Ok(true) => AuthorityRead::Unclaimed,
                Ok(false) => AuthorityRead::Word(Authority::Dns01),
            }
        }
        Ok(false) => {}
    }
    // A link decides nothing: what it leads to is outside the store, and no
    // writer of the record would have made one.
    let bytes = match read_record(&path, AUTHORITY_MAX, |_| Ok(())) {
        Ok(bytes) => bytes,
        Err(e) => return AuthorityRead::Blocked(e.to_string()),
    };
    let word = std::str::from_utf8(&bytes)
        .ok()
        .map(|text| text.strip_suffix('\n').unwrap_or(text))
        .and_then(Authority::parse);
    match word {
        Some(authority) => AuthorityRead::Word(authority),
        None => AuthorityRead::Blocked("not one of the authority words".into()),
    }
}

/// Durably record who may replace the certificate. The caller holds the lock.
pub fn write_authority(
    _lock: &StoreLock,
    root: &Path,
    name: &str,
    authority: Authority,
) -> Result<(), StoreError> {
    let dir = name_dir(root, name);
    make_name_dir(root, &dir)?;
    crate::hooks::issue_gate("authority:directory");
    replace_file(
        &authority_path(root, name),
        format!("{}\n", authority.as_str()).as_bytes(),
        0o600,
    )?;
    crate::hooks::issue_gate("authority:renamed");
    sync_dir(&dir)
}

/// The exclusive lock on `store.lock`, held until dropped. It orders the
/// issuer's sections and `cert authority set`, which is another process. Two
/// sections of one process are kept apart by the issuer itself.
pub struct StoreLock {
    _file: File,
}

impl StoreLock {
    pub fn path(root: &Path) -> PathBuf {
        root.join("store.lock")
    }

    /// `Ok(None)` while another holder has it.
    pub fn try_take(root: &Path) -> std::io::Result<Option<Self>> {
        use std::os::fd::AsRawFd;
        use std::os::unix::fs::OpenOptionsExt;
        fs::create_dir_all(root)?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | files::O_NONBLOCK)
            .open(Self::path(root))?;
        if !file.metadata()?.is_file() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "store.lock is not a regular file",
            ));
        }
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
            return Ok(Some(Self { _file: file }));
        }
        let err = std::io::Error::last_os_error();
        if err.kind() == std::io::ErrorKind::WouldBlock {
            Ok(None)
        } else {
            Err(err)
        }
    }

    /// Wait for the lock in a process that has nothing else to do.
    pub fn take(root: &Path, limit: Duration) -> std::io::Result<Option<Self>> {
        let deadline = std::time::Instant::now() + limit;
        loop {
            let lock = Self::try_take(root)?;
            // A lock that came free too late is let go again.
            if std::time::Instant::now() >= deadline {
                return Ok(None);
            }
            if lock.is_some() {
                return Ok(lock);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// The entries of the record. No file and a file that is not such a record
/// have none. An error is a record that is there and was not read.
fn read_leaves(root: &Path, name: &str) -> std::io::Result<Vec<Leaf>> {
    use std::io::ErrorKind::{InvalidData, InvalidInput, NotFound};
    let path = provenance_path(root, name);
    let bytes = match look(&path, PROVENANCE_MAX) {
        Ok(bytes) => bytes,
        Err(e) if matches!(e.kind(), NotFound | InvalidInput | InvalidData) => {
            return Ok(Vec::new())
        }
        Err(e) => return Err(e),
    };
    Ok(serde_json::from_slice::<ProvenanceFile>(&bytes)
        .ok()
        .filter(|file| file.v == 1)
        .map(|file| file.leaves)
        .unwrap_or_default())
}

/// What produced the certificate with this fingerprint. An entry for another
/// leaf says nothing about it.
pub fn produced_by(root: &Path, name: &str, leaf_sha256: &str) -> ProducedBy {
    let word = read_leaves(root, name)
        .unwrap_or_default()
        .into_iter()
        .rev()
        .find(|leaf| leaf.sha256 == leaf_sha256)
        .map(|leaf| leaf.by);
    word.map_or(ProducedBy::Unknown, |word| ProducedBy::parse(&word))
}

/// Add the entry of a leaf about to be stored. Of the entries there, only the
/// one of the bundle in place is kept. Entries that cannot be read are not
/// written over: the one of the bundle in place may be among them.
///
/// An error means the entry is not in place. One that is there and was not
/// synced is no error: the sync after the bundle's rename is of the same
/// directory, and says whether both are durable.
fn record_leaf(
    root: &Path,
    name: &str,
    in_place: Option<&str>,
    leaf: Leaf,
) -> Result<(), StoreError> {
    let mut leaves = read_leaves(root, name)?;
    // An entry whose word says nothing is not kept either. It can be of any
    // length, and with it the record could be too long to be read back.
    leaves.retain(|entry| {
        Some(entry.sha256.as_str()) == in_place
            && entry.sha256 != leaf.sha256
            && ProducedBy::parse(&entry.by) != ProducedBy::Unknown
    });
    leaves.truncate(PROVENANCE_ENTRIES - 1);
    leaves.push(leaf);
    let bytes = serde_json::to_vec(&ProvenanceFile { v: 1, leaves })
        .map_err(|_| StoreError::Invalid("provenance json"))?;
    let dir = name_dir(root, name);
    fs::create_dir_all(&dir)?;
    replace_file(&provenance_path(root, name), &bytes, 0o600)?;
    if let Err(err) = sync_dir(&dir) {
        tracing::warn!(name, error = %err, "the record of a new certificate was not synced yet");
    }
    Ok(())
}

pub fn read_txt_ids(root: &Path, name: &str) -> Result<Vec<TxtId>, StoreError> {
    let path = name_dir(root, name).join("txt.json");
    match look(&path, 64 * 1024) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e.into()),
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| StoreError::Invalid("txt json")),
    }
}

pub fn write_txt_ids(root: &Path, name: &str, ids: &[TxtId]) -> Result<(), StoreError> {
    let dir = name_dir(root, name);
    let path = dir.join("txt.json");
    if ids.is_empty() {
        return match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        };
    }
    let bytes = serde_json::to_vec(ids).map_err(|_| StoreError::Invalid("txt json"))?;
    replace_file(&path, &bytes, 0o600)?;
    sync_dir(&dir)
}

pub fn list_name_dirs(root: &Path) -> Result<Vec<String>, StoreError> {
    let dir = root.join("names");
    let entries = match fault::check("read", &dir).and_then(|()| fs::read_dir(&dir)) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            names.push(name_from_dir(&entry.file_name().to_string_lossy()));
        }
    }
    names.sort();
    Ok(names)
}

pub fn clear_attempt(root: &Path, name: &str) -> Result<(), StoreError> {
    match fs::remove_file(attempt_path(root, name)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// Replace the bundle only when the leaf is a newer valid certificate for
/// this exact name. An incumbent that is not a certificate, is for other names
/// or is not valid yet does not stand in the way: it is the same bundle the
/// scheduler treats as missing. One that is there and cannot be read does:
/// nothing shows that the new certificate is the better one.
///
/// `served` is the certificate handshakes for the name get now. The file may
/// have become unusable since it was loaded, and the certificate is still the
/// better one: the new one has to outlast it too.
///
/// `by` is recorded for the new leaf before the bundle is replaced, and
/// without that record the bundle stays. What is said to have produced a
/// certificate is then what a restart will read. The caller holds the lock
/// from its last look at the authority to the end of this.
///
/// Returns the parsed certificate and whether the write is durable. `false`
/// means the new bundle is in place and its directory could not be synced, so
/// a crash could still lose it. An error means the bundle is not in place.
pub fn store_bundle(
    _lock: &StoreLock,
    root: &Path,
    name: &str,
    pem: &[u8],
    served: Option<&Material>,
    by: Authority,
    now: SystemTime,
) -> Result<(Material, bool), StoreError> {
    if pem.len() as u64 > files::MAX_PEM {
        return Err(StoreError::Invalid("certificate exceeds the read limit"));
    }
    let incumbent = read_incumbent(root, name).map_err(|_| {
        StoreError::Invalid("the stored certificate cannot be read; its replacement is deferred")
    })?;
    let incumbent = incumbent
        .bytes()
        .and_then(|bytes| catalog::material_from_pem(&bytes, None));
    let not_after = [incumbent.as_ref(), served]
        .into_iter()
        .flatten()
        .filter(|material| catalog::sole_san(material, name) && now >= material.not_before)
        .map(|material| material.not_after)
        .max();
    let Some(mut material) = catalog::acceptable_replacement(pem, name, not_after, now) else {
        return Err(StoreError::Invalid(
            "certificate is not a newer valid certificate for this name",
        ));
    };
    let in_place = incumbent.as_ref().or(served);
    record_leaf(
        root,
        name,
        in_place.map(|material| material.sha256.as_str()),
        Leaf {
            sha256: material.sha256.clone(),
            by: by.as_str().to_owned(),
            stored_unix: unix_secs(now),
        },
    )
    .map_err(|err| {
        tracing::error!(name, error = %err, "what produced the certificate was not recorded");
        StoreError::Invalid("the record of what produced the certificate was not written")
    })?;
    material.produced_by = ProducedBy::By(by);
    crate::hooks::issue_gate("commit:recorded");
    let path = bundle_path(root, name);
    replace_file(&path, pem, 0o600)?;
    crate::hooks::issue_gate("commit:renamed");
    let synced = sync_dir(&name_dir(root, name));
    if let Err(err) = &synced {
        tracing::error!(name, error = %err, "stored certificate is in place but its directory was not synced");
    }
    Ok((material, synced.is_ok()))
}

/// The bundle file for `name`. `Ok(None)` is no file, or one that is not a
/// certificate and key. An error is a file that is there and was not read.
pub fn try_read_bundle(root: &Path, name: &str) -> std::io::Result<Option<Vec<u8>>> {
    match look(&bundle_path(root, name), files::MAX_PEM) {
        Ok(bytes) => Ok(crate::catalog::material_from_pem(&bytes, None).map(|_| bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// The file a new certificate is compared with.
#[derive(Debug)]
pub enum Incumbent {
    /// No file, or one that is not a certificate and key. A reload serves
    /// nothing from it.
    None,
    /// Not a file, or larger than a bundle can be. It holds no certificate,
    /// and a reload keeps the one that was loaded before.
    NotABundle,
    Pem(Vec<u8>),
}

impl Incumbent {
    fn bytes(self) -> Option<Vec<u8>> {
        match self {
            Self::Pem(bytes) => Some(bytes),
            Self::None | Self::NotABundle => None,
        }
    }
}

/// An error says that there may be a certificate and it was not read.
pub fn read_incumbent(root: &Path, name: &str) -> std::io::Result<Incumbent> {
    use std::io::ErrorKind::{InvalidData, InvalidInput};
    match try_read_bundle(root, name) {
        Ok(Some(bytes)) => Ok(Incumbent::Pem(bytes)),
        Ok(None) => Ok(Incumbent::None),
        Err(e) if matches!(e.kind(), InvalidInput | InvalidData) => Ok(Incumbent::NotABundle),
        Err(e) => Err(e),
    }
}

pub fn read_bundle(root: &Path, name: &str) -> Option<Vec<u8>> {
    try_read_bundle(root, name).ok().flatten()
}

/// A name and the bytes of its bundle.
pub type Bundle = (String, Vec<u8>);

/// Every stored bundle that parses, and the names whose bundle is there and
/// could not be read. A missing directory is empty. Any other directory error
/// is returned so the caller does not order against an unknown store.
pub fn load_bundles(root: &Path) -> Result<(Vec<Bundle>, Vec<String>), StoreError> {
    let mut read = Vec::new();
    let mut unread = Vec::new();
    for name in list_name_dirs(root)? {
        match try_read_bundle(root, &name) {
            Ok(Some(bytes)) => read.push((name, bytes)),
            Ok(None) => {}
            Err(_) => unread.push(name),
        }
    }
    Ok((read, unread))
}

fn sync_dir(path: &Path) -> Result<(), StoreError> {
    fault::check("sync", path)?;
    let dir = File::open(path)?;
    dir.sync_all()?;
    Ok(())
}

/// Put `data` at `path` through a synced temporary file and a rename. An
/// error means `path` is as it was. The caller syncs the directory.
fn replace_file(path: &Path, data: &[u8], mode: u32) -> Result<(), StoreError> {
    let parent = path.parent().ok_or(StoreError::Invalid("no parent"))?;
    fs::create_dir_all(parent)?;
    let tmp = parent.join(format!(
        ".{}.{}.{}.tmp",
        path.file_name().and_then(|s| s.to_str()).unwrap_or("blob"),
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let write_result = (|| -> Result<(), StoreError> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(mode);
        }
        let mut file = options.open(&tmp)?;
        file.write_all(data)?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(err) = write_result {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    let renamed = fault::check("rename", path).and_then(|()| fs::rename(&tmp, path));
    if let Err(err) = renamed {
        let _ = fs::remove_file(&tmp);
        return Err(err.into());
    }
    Ok(())
}

/// Faults a unit test plants. A directory mode denies root nothing, and no
/// file system fails a sync on request.
#[cfg(test)]
pub(crate) mod fault {
    use std::cell::{Cell, RefCell};
    use std::path::Path;

    thread_local! {
        static PLANTED: RefCell<Vec<(&'static str, String)>> = const { RefCell::new(Vec::new()) };
        static ONCE: RefCell<Vec<(&'static str, String)>> = const { RefCell::new(Vec::new()) };
    }

    /// Until [`clear`], `step` fails for every path that ends in `end`.
    pub fn plant(step: &'static str, end: &str) {
        PLANTED.with_borrow_mut(|planted| planted.push((step, end.to_owned())));
    }

    /// The same for the next time only.
    pub fn plant_once(step: &'static str, end: &str) {
        ONCE.with_borrow_mut(|planted| planted.push((step, end.to_owned())));
    }

    /// How many of those have not happened.
    pub fn left() -> usize {
        ONCE.with_borrow(Vec::len)
    }

    pub fn clear() {
        PLANTED.with_borrow_mut(Vec::clear);
        ONCE.with_borrow_mut(Vec::clear);
    }

    thread_local! {
        static LOOKS: Cell<u64> = const { Cell::new(0) };
    }

    /// How often this thread has read something of a store.
    pub fn looks() -> u64 {
        LOOKS.get()
    }

    pub fn check(step: &str, path: &Path) -> std::io::Result<()> {
        if step == "read" {
            LOOKS.set(LOOKS.get() + 1);
        }
        let hit = PLANTED.with_borrow(|planted| {
            planted
                .iter()
                .any(|(at, end)| *at == step && path.ends_with(end))
        });
        let once = ONCE.with_borrow_mut(|planted| {
            let at = planted
                .iter()
                .position(|(at, end)| *at == step && path.ends_with(end));
            at.map(|at| planted.remove(at))
        });
        if hit || once.is_some() {
            return Err(std::io::Error::other(format!("planted: {step}")));
        }
        Ok(())
    }
}

#[cfg(not(test))]
mod fault {
    #[inline(always)]
    pub fn check(_step: &str, _path: &std::path::Path) -> std::io::Result<()> {
        Ok(())
    }
}

pub fn from_unix(secs: u64) -> Option<SystemTime> {
    UNIX_EPOCH.checked_add(Duration::from_secs(secs))
}

pub fn unix_secs(t: SystemTime) -> u64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs() + u64::from(d.subsec_nanos() > 0),
        Err(_) => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(
        root: &Path,
        name: &str,
        pem: &[u8],
    ) -> Result<(crate::catalog::Material, bool), StoreError> {
        let lock = StoreLock::try_take(root)
            .unwrap()
            .expect("the lock is free");
        store_bundle(
            &lock,
            root,
            name,
            pem,
            None,
            Authority::Dns01,
            SystemTime::now(),
        )
    }

    fn pem() -> Vec<u8> {
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let mut params = rcgen::CertificateParams::new(vec!["a.example.com".into()]).unwrap();
        params.not_before = rcgen::date_time_ymd(2020, 1, 1);
        params.not_after = rcgen::date_time_ymd(2035, 1, 1);
        let key = rcgen::KeyPair::generate().unwrap();
        let cert = params.self_signed(&key).unwrap();
        format!("{}{}", key.serialize_pem(), cert.pem()).into_bytes()
    }

    #[test]
    fn wildcard_name_is_a_safe_directory() {
        assert_eq!(bundle_dir_name("*.example.com"), "_wildcard.example.com");
        assert_eq!(name_from_dir("_wildcard.example.com"), "*.example.com");
        assert_eq!(bundle_dir_name("example.com"), "example.com");
    }

    #[test]
    fn tg42_two_names_never_share_a_directory() {
        let names = [
            "a-b.example.com",
            "a--b.example.com",
            "a.b.example.com",
            "b.example.com",
            "*.example.com",
            "example.com",
            "wildcard.example.com",
            "xn--a-b.example.com",
        ];
        let mut dirs = std::collections::HashSet::new();
        for name in names {
            let dir = bundle_dir_name(name);
            assert_eq!(name_from_dir(&dir), name);
            assert!(!dir.contains('/'));
            assert!(dirs.insert(dir), "{name} shares its directory");
        }
        // The directory of a wildcard is not a name that can be requested.
        assert!(!crate::requests::is_canonical_host(&bundle_dir_name(
            "*.example.com"
        )));
    }

    #[test]
    fn tg19_three_renewals_leave_two_entries() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let lock = StoreLock::try_take(root).unwrap().unwrap();
        let name = "a.example.com";
        let now = SystemTime::now();
        let mut leaves = Vec::new();
        for (year, by) in [
            (2030, Authority::Dns01),
            (2031, Authority::Http01),
            (2032, Authority::Request),
            (2033, Authority::Request),
        ] {
            let pem = pem_dated(year);
            let (material, _) = store_bundle(&lock, root, name, &pem, None, by, now).unwrap();
            assert_eq!(material.produced_by, ProducedBy::By(by));
            assert_eq!(
                produced_by(root, name, &material.sha256),
                ProducedBy::By(by)
            );
            leaves.push(material.sha256);
        }
        let kept: Vec<String> = read_leaves(root, name)
            .unwrap()
            .into_iter()
            .map(|leaf| leaf.sha256)
            .collect();
        assert_eq!(kept, leaves[2..], "the one in place and the one before it");
        assert_eq!(produced_by(root, name, &leaves[1]), ProducedBy::Unknown);
    }

    /// Whatever the CA sends, the certificate in place stays unless the new
    /// one is a better one for the same name.
    #[test]
    fn tg03_an_unusable_candidate_replaces_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let name = "a.example.com";
        store(root, name, &pem_dated(2030)).unwrap();
        let before = fs::read(bundle_path(root, name)).unwrap();
        let split = |pem: &[u8]| {
            let text = String::from_utf8(pem.to_vec()).unwrap();
            let at = text.find("-----BEGIN CERTIFICATE-----").unwrap();
            (text[..at].to_owned(), text[at..].to_owned())
        };
        let made = |names: &[&str], from: i32, to: i32| {
            let names: Vec<String> = names.iter().map(|n| (*n).to_owned()).collect();
            let mut params = rcgen::CertificateParams::new(names).unwrap();
            params.not_before = rcgen::date_time_ymd(from, 1, 1);
            params.not_after = rcgen::date_time_ymd(to, 1, 1);
            let key = rcgen::KeyPair::generate().unwrap();
            let cert = params.self_signed(&key).unwrap();
            format!("{}{}", key.serialize_pem(), cert.pem()).into_bytes()
        };
        let good = pem_dated(2036);
        let (key, chain) = split(&good);
        let (other_key, _) = split(&pem_dated(2036));
        let bad: [(&str, Vec<u8>); 10] = [
            ("another key", format!("{other_key}{chain}").into_bytes()),
            ("another name", made(&["b.example.com"], 2020, 2036)),
            (
                "one name more",
                made(&["a.example.com", "b.example.com"], 2020, 2036),
            ),
            ("no name", made(&[], 2020, 2036)),
            ("a start in the future", made(&[name], 2034, 2036)),
            ("an earlier end", pem_dated(2029)),
            ("the same end", pem_dated(2030)),
            ("no certificate", key.clone().into_bytes()),
            (
                "a certificate that is cut off",
                format!("{key}{}", &chain[..chain.len() / 2]).into_bytes(),
            ),
            (
                "more than is read back",
                [good.clone(), vec![b'\n'; files::MAX_PEM as usize]].concat(),
            ),
        ];
        for (what, pem) in &bad {
            assert!(store(root, name, pem).is_err(), "{what} was stored");
            assert_eq!(fs::read(bundle_path(root, name)).unwrap(), before, "{what}");
        }
        store(root, name, &good).unwrap();
        assert_eq!(fs::read(bundle_path(root, name)).unwrap(), good);
    }

    /// The file holds nothing, was made too large or is gone, and handshakes
    /// still get the certificate that was in it.
    #[test]
    fn tg03_a_certificate_that_is_served_is_not_replaced_by_an_earlier_one() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let name = "a.example.com";
        let lock = StoreLock::try_take(root).unwrap().unwrap();
        let path = bundle_path(root, name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let material = |year| catalog::material_from_pem(&pem_dated(year), None).unwrap();
        let live = material(2034);
        let now = SystemTime::now();
        let put = |year, served: Option<&Material>| {
            let pem = pem_dated(year);
            store_bundle(&lock, root, name, &pem, served, Authority::Http01, now)
        };
        let large = vec![b'\n'; files::MAX_PEM as usize + 1];
        for before in [Some(large), Some(b"junk".to_vec()), None] {
            match &before {
                Some(bytes) => fs::write(&path, bytes).unwrap(),
                None => fs::remove_file(&path).unwrap(),
            }
            assert!(put(2033, Some(&live)).is_err());
            assert_eq!(fs::read(&path).ok(), before);
        }
        put(2035, Some(&live)).unwrap();
        // The file may be the better one of the two as well.
        let worse = material(2030);
        assert!(put(2034, Some(&worse)).is_err());
        // One that is served and is for other names stands in nobody's way.
        let mut other = material(2039);
        other.sans = vec!["b.example.com".into()];
        put(2036, Some(&other)).unwrap();
    }

    /// Without the record of what produced it a certificate is not stored,
    /// and what is said about the one in place is what a restart reads.
    #[test]
    fn tg19_a_certificate_waits_for_its_record() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let name = "a.example.com";
        let lock = StoreLock::try_take(root).unwrap().unwrap();
        let now = SystemTime::now();
        let put = |pem: &[u8], by| store_bundle(&lock, root, name, pem, None, by, now);
        let old = pem_dated(2030);
        let (material, _) = put(&old, Authority::Dns01).unwrap();
        let said = || produced_by(root, name, &material.sha256);
        for step in ["read", "rename"] {
            fault::plant(step, "provenance.json");
            let new = put(&pem_dated(2033), Authority::Request);
            fault::clear();
            assert!(new.is_err(), "{step}");
            assert_eq!(fs::read(bundle_path(root, name)).unwrap(), old, "{step}");
            assert_eq!(said(), ProducedBy::By(Authority::Dns01), "{step}");
        }
        // With no sync at all both files are in place and neither is durable.
        fault::plant("sync", name);
        let (new, durable) = put(&pem_dated(2033), Authority::Request).unwrap();
        fault::clear();
        assert!(!durable);
        assert_eq!(new.produced_by, ProducedBy::By(Authority::Request));
        assert_eq!(new.produced_by, produced_by(root, name, &new.sha256));
        // Text that is no record says nothing, and is no reason to stop.
        fs::write(provenance_path(root, name), "{").unwrap();
        let (newer, _) = put(&pem_dated(2034), Authority::Request).unwrap();
        assert_eq!(newer.produced_by, produced_by(root, name, &newer.sha256));
        // The record's own sync fails and the one after the bundle does not:
        // that one is of the same directory, and both files are durable.
        fault::plant_once("sync", name);
        let (last, durable) = put(&pem_dated(2035), Authority::Http01).unwrap();
        assert!(durable, "the second sync succeeded");
        assert_eq!(fault::left(), 0, "the first one failed");
        assert_eq!(last.produced_by, produced_by(root, name, &last.sha256));
        // A directory in its place takes no record.
        fs::remove_file(provenance_path(root, name)).unwrap();
        fs::create_dir(provenance_path(root, name)).unwrap();
        assert!(put(&pem_dated(2036), Authority::Request).is_err());
    }

    /// The entry of the bundle in place has a word nobody knows, of almost the
    /// length a record may have. With it the next record could not be read.
    #[test]
    fn tg19_an_entry_that_says_nothing_does_not_cost_the_next_one() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let name = "a.example.com";
        let lock = StoreLock::try_take(root).unwrap().unwrap();
        let put = |pem: &[u8]| {
            let now = SystemTime::now();
            store_bundle(&lock, root, name, pem, None, Authority::Request, now).unwrap()
        };
        let (old, _) = put(&pem_dated(2030));
        let mut file = serde_json::json!({"v": 1, "leaves": [
            {"sha256": old.sha256, "by": "", "stored_unix": 1}
        ]});
        let bare = file.to_string().len();
        file["leaves"][0]["by"] = "x".repeat(PROVENANCE_MAX as usize - bare).into();
        fs::write(provenance_path(root, name), file.to_string()).unwrap();
        assert_eq!(read_leaves(root, name).unwrap().len(), 1, "it is read");
        assert_eq!(produced_by(root, name, &old.sha256), ProducedBy::Unknown);
        let (new, _) = put(&pem_dated(2033));
        assert_eq!(new.produced_by, ProducedBy::By(Authority::Request));
        assert_eq!(new.produced_by, produced_by(root, name, &new.sha256));
        // One that says something stays beside the next, `adopted` too.
        let kept = fs::read_to_string(provenance_path(root, name)).unwrap();
        fs::write(
            provenance_path(root, name),
            kept.replace("\"request\"", "\"adopted\""),
        )
        .unwrap();
        put(&pem_dated(2034));
        assert_eq!(produced_by(root, name, &new.sha256), ProducedBy::Adopted);
    }

    #[test]
    fn tg17_only_a_regular_file_with_a_word_is_a_record() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let name = "a.example.com";
        let path = authority_path(root, name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "request\n").unwrap();
        let word = AuthorityRead::Word(Authority::Request);
        assert_eq!(read_authority(root, name), word);
        let mode = |bits| fs::set_permissions(&path, fs::Permissions::from_mode(bits)).unwrap();
        mode(0o000);
        let read = read_authority(root, name);
        if fs::read(&path).is_ok() {
            eprintln!("SKIPPED as root, a file mode denies nothing: an unreadable record");
        } else {
            assert!(matches!(read, AuthorityRead::Blocked(_)));
        }
        mode(0o600);
        let kept = root.join("kept");
        fs::rename(&path, &kept).unwrap();
        for target in [kept, root.join("nowhere"), path.clone()] {
            symlink(&target, &path).unwrap();
            let read = read_authority(root, name);
            assert!(matches!(read, AuthorityRead::Blocked(_)), "{target:?}");
            fs::remove_file(&path).unwrap();
        }
    }

    #[test]
    fn tg47_a_lock_is_not_taken_after_the_time_to_wait_for_it() {
        let dir = tempfile::tempdir().unwrap();
        let take = |limit| StoreLock::take(dir.path(), limit).unwrap();
        assert!(take(Duration::ZERO).is_none());
        assert!(take(Duration::from_secs(5)).is_some());
    }

    /// Nothing shows that the new certificate is the better one, so it is not
    /// put in its place.
    #[test]
    fn tg03_an_incumbent_that_cannot_be_read_is_not_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let path = bundle_path(root, "a.example.com");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        // A link to itself can be opened by no user, root included.
        std::os::unix::fs::symlink(&path, &path).unwrap();
        assert!(store(root, "a.example.com", &pem()).is_err());
        assert!(fs::symlink_metadata(&path).unwrap().is_symlink());
    }

    #[test]
    fn corrupt_bundle_is_missing_and_legacy_files_stay() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let legacy = ["fullchain.pem", "privkey.pem", "metadata.json"];
        for file in legacy {
            fs::write(root.join(file), file).unwrap();
        }
        let bad = name_dir(root, "a.example.com").join("bundle.pem");
        fs::create_dir_all(bad.parent().unwrap()).unwrap();
        fs::write(&bad, b"not a certificate").unwrap();
        assert!(read_bundle(root, "a.example.com").is_none());
        store(root, "a.example.com", &pem()).unwrap();
        for file in legacy {
            assert_eq!(fs::read(root.join(file)).unwrap(), file.as_bytes());
        }
        assert!(read_bundle(root, "a.example.com").is_some());
    }

    fn pem_dated(not_after_year: i32) -> Vec<u8> {
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let mut params = rcgen::CertificateParams::new(vec!["a.example.com".into()]).unwrap();
        params.not_before = rcgen::date_time_ymd(2020, 1, 1);
        params.not_after = rcgen::date_time_ymd(not_after_year, 1, 1);
        let key = rcgen::KeyPair::generate().unwrap();
        let cert = params.self_signed(&key).unwrap();
        format!("{}{}", key.serialize_pem(), cert.pem()).into_bytes()
    }

    #[test]
    fn rotation_keeps_the_newer_bundle() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        assert!(store(root, "a.example.com", &pem_dated(2030)).unwrap().1);
        let first = fs::read(bundle_path(root, "a.example.com")).unwrap();
        assert!(store(root, "a.example.com", &pem_dated(2028)).is_err());
        assert_eq!(fs::read(bundle_path(root, "a.example.com")).unwrap(), first);
        assert!(store(root, "a.example.com", &pem_dated(2036)).unwrap().1);
        assert_ne!(fs::read(bundle_path(root, "a.example.com")).unwrap(), first);
    }

    #[test]
    fn a_wrong_name_does_not_replace_the_incumbent() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        store(root, "a.example.com", &pem()).unwrap();
        let first = fs::read(bundle_path(root, "a.example.com")).unwrap();
        let mut params = rcgen::CertificateParams::new(vec!["other.example.com".into()]).unwrap();
        params.not_before = rcgen::date_time_ymd(2020, 1, 1);
        params.not_after = rcgen::date_time_ymd(2038, 1, 1);
        let key = rcgen::KeyPair::generate().unwrap();
        let cert = params.self_signed(&key).unwrap();
        let wrong = format!("{}{}", key.serialize_pem(), cert.pem()).into_bytes();
        assert!(store(root, "a.example.com", &wrong).is_err());
        assert_eq!(fs::read(bundle_path(root, "a.example.com")).unwrap(), first);
    }

    #[test]
    fn replace_of_a_missing_bundle_file_is_a_create() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!bundle_path(dir.path(), "a.example.com").exists());
        store(dir.path(), "a.example.com", &pem()).unwrap();
        assert!(bundle_path(dir.path(), "a.example.com").exists());
    }

    /// Each directory between the record and the state root, in turn, cannot
    /// be opened for a sync. The record is refused every time, also once
    /// every directory exists.
    #[cfg(unix)]
    #[test]
    fn an_attempt_is_refused_while_any_directory_above_it_cannot_be_synced() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let state_root = dir.path().join("state");
        let root = state_root.join("acme");
        let record = AttemptRecord {
            next_permitted_unix: 1,
            backoff_secs: 3600,
        };
        write_attempt(&root, "a.example.com", &record).unwrap();
        let chain = [
            state_root.clone(),
            root.clone(),
            root.join("names"),
            name_dir(&root, "a.example.com"),
        ];
        for blocked in &chain {
            // Write and search, no read: everything below still opens.
            fs::set_permissions(blocked, fs::Permissions::from_mode(0o300)).unwrap();
            let refused_to_us = fs::read_dir(blocked).is_err();
            let first = write_attempt(&root, "a.example.com", &record);
            let second = write_attempt(&root, "a.example.com", &record);
            fs::set_permissions(blocked, fs::Permissions::from_mode(0o700)).unwrap();
            if !refused_to_us {
                eprintln!("SKIPPED as root, a directory mode denies nothing: sync chain");
                return;
            }
            assert!(first.is_err(), "{} was not synced", blocked.display());
            assert!(second.is_err(), "{} on the retry", blocked.display());
        }
        write_attempt(&root, "a.example.com", &record).unwrap();
    }

    #[test]
    fn a_bundle_that_is_there_and_cannot_be_read_is_not_a_missing_bundle() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        store(root, "a.example.com", &pem()).unwrap();
        // No file, a file that is not a certificate, and a directory where
        // the file belongs.
        fs::create_dir_all(name_dir(root, "none.example.com")).unwrap();
        fs::create_dir_all(name_dir(root, "junk.example.com")).unwrap();
        fs::write(bundle_path(root, "junk.example.com"), b"junk").unwrap();
        fs::create_dir_all(bundle_path(root, "dir.example.com")).unwrap();
        let (read, unread) = load_bundles(root).unwrap();
        let read: Vec<&str> = read.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(read, ["a.example.com"]);
        assert_eq!(unread, ["dir.example.com"]);
    }

    #[test]
    fn unreadable_attempt_is_not_absent() {
        let dir = tempfile::tempdir().unwrap();
        let path = attempt_path(dir.path(), "a.example.com");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"{").unwrap();
        assert!(matches!(
            read_attempt(dir.path(), "a.example.com"),
            AttemptRead::Unreadable(_)
        ));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::write(&path, b"{}").unwrap();
            let mut perms = fs::metadata(&path).unwrap().permissions();
            perms.set_mode(0o0);
            fs::set_permissions(&path, perms.clone()).unwrap();
            assert!(matches!(
                read_attempt(dir.path(), "a.example.com"),
                AttemptRead::Unreadable(_)
            ));
            perms.set_mode(0o600);
            fs::set_permissions(&path, perms).unwrap();
        }
    }
}
