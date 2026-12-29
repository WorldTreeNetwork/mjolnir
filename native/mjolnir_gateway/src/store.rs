//! Per-name certificate store. The legacy `fullchain.pem`, `privkey.pem` and
//! `metadata.json` files are read by the old binary and are never written or
//! deleted here.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::files::{self, read_regular};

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

fn name_dir(root: &Path, name: &str) -> PathBuf {
    root.join("names").join(bundle_dir_name(name))
}

pub fn attempt_path(root: &Path, name: &str) -> PathBuf {
    name_dir(root, name).join("attempt.json")
}

pub fn bundle_path(root: &Path, name: &str) -> PathBuf {
    name_dir(root, name).join("bundle.pem")
}

pub fn read_attempt(root: &Path, name: &str) -> AttemptRead {
    match read_regular(&attempt_path(root, name), 64 * 1024) {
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

/// Durably record the next permitted time. Failure means the caller must not order.
///
/// Every directory from the state root down is synced on every call. That a
/// directory exists does not show its entry was ever synced: the sync may have
/// failed the last time. The ancestors come first, so one that cannot be
/// synced leaves no record behind and the name is tried again on the next pass.
pub fn write_attempt(root: &Path, name: &str, record: &AttemptRecord) -> Result<(), StoreError> {
    let dir = name_dir(root, name);
    let bytes = serde_json::to_vec(record).map_err(|_| StoreError::Invalid("attempt json"))?;
    fs::create_dir_all(&dir)?;
    if let Some(state_root) = root.parent().filter(|p| !p.as_os_str().is_empty()) {
        sync_dir(state_root)?;
    }
    sync_dir(root)?;
    sync_dir(&root.join("names"))?;
    replace_file(&dir.join("attempt.json"), &bytes, 0o600)?;
    sync_dir(&dir)
}

pub fn read_txt_ids(root: &Path, name: &str) -> Result<Vec<TxtId>, StoreError> {
    let path = name_dir(root, name).join("txt.json");
    match read_regular(&path, 64 * 1024) {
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
    let entries = match fs::read_dir(&dir) {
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
/// this exact name. An incumbent that is unreadable, for other names or not
/// valid yet does not stand in the way: it is the same bundle the scheduler
/// treats as missing.
///
/// Returns the parsed certificate and whether the write is durable. `false`
/// means the new bundle is in place and its directory could not be synced, so
/// a crash could still lose it. An error means the bundle is not in place.
pub fn store_bundle(
    root: &Path,
    name: &str,
    pem: &[u8],
) -> Result<(crate::catalog::Material, bool), StoreError> {
    if pem.len() as u64 > files::MAX_PEM {
        return Err(StoreError::Invalid("certificate exceeds the read limit"));
    }
    let now = SystemTime::now();
    let incumbent = read_bundle(root, name)
        .and_then(|bytes| crate::catalog::schedule_window(&bytes, name, now))
        .map(|(_, not_after)| not_after);
    let Some(material) = crate::catalog::acceptable_replacement(pem, name, incumbent, now) else {
        return Err(StoreError::Invalid(
            "certificate is not a newer valid certificate for this name",
        ));
    };
    let path = bundle_path(root, name);
    replace_file(&path, pem, 0o600)?;
    let synced = sync_dir(&name_dir(root, name));
    if let Err(err) = &synced {
        tracing::error!(name, error = %err, "stored certificate is in place but its directory was not synced");
    }
    Ok((material, synced.is_ok()))
}

/// The bundle file for `name`. `Ok(None)` is no file, or one that is not a
/// certificate and key. An error is a file that is there and was not read.
fn try_read_bundle(root: &Path, name: &str) -> std::io::Result<Option<Vec<u8>>> {
    match read_regular(&bundle_path(root, name), files::MAX_PEM) {
        Ok(bytes) => Ok(crate::catalog::material_from_pem(&bytes, None).map(|_| bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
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
    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(err.into());
    }
    Ok(())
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
        store_bundle(root, "a.example.com", &pem()).unwrap();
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
        assert!(
            store_bundle(root, "a.example.com", &pem_dated(2030))
                .unwrap()
                .1
        );
        let first = fs::read(bundle_path(root, "a.example.com")).unwrap();
        assert!(store_bundle(root, "a.example.com", &pem_dated(2028)).is_err());
        assert_eq!(fs::read(bundle_path(root, "a.example.com")).unwrap(), first);
        assert!(
            store_bundle(root, "a.example.com", &pem_dated(2036))
                .unwrap()
                .1
        );
        assert_ne!(fs::read(bundle_path(root, "a.example.com")).unwrap(), first);
    }

    #[test]
    fn a_wrong_name_does_not_replace_the_incumbent() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        store_bundle(root, "a.example.com", &pem()).unwrap();
        let first = fs::read(bundle_path(root, "a.example.com")).unwrap();
        let mut params = rcgen::CertificateParams::new(vec!["other.example.com".into()]).unwrap();
        params.not_before = rcgen::date_time_ymd(2020, 1, 1);
        params.not_after = rcgen::date_time_ymd(2038, 1, 1);
        let key = rcgen::KeyPair::generate().unwrap();
        let cert = params.self_signed(&key).unwrap();
        let wrong = format!("{}{}", key.serialize_pem(), cert.pem()).into_bytes();
        assert!(store_bundle(root, "a.example.com", &wrong).is_err());
        assert_eq!(fs::read(bundle_path(root, "a.example.com")).unwrap(), first);
    }

    #[test]
    fn replace_of_a_missing_bundle_file_is_a_create() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!bundle_path(dir.path(), "a.example.com").exists());
        store_bundle(dir.path(), "a.example.com", &pem()).unwrap();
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
        store_bundle(root, "a.example.com", &pem()).unwrap();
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
