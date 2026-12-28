//! Per-name certificate store. The legacy `fullchain.pem`, `privkey.pem` and
//! `metadata.json` files are read by the old binary and are never written or
//! deleted here.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

const LEGACY: &[&str] = &["fullchain.pem", "privkey.pem", "metadata.json"];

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

pub fn read_attempt(root: &Path, name: &str) -> Option<AttemptRecord> {
    let bytes = fs::read(attempt_path(root, name)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Durably record the next permitted time. Failure means the caller must not order.
pub fn write_attempt(root: &Path, name: &str, record: &AttemptRecord) -> Result<(), StoreError> {
    let dir = name_dir(root, name);
    fs::create_dir_all(&dir)?;
    let bytes = serde_json::to_vec(record).map_err(|_| StoreError::Invalid("attempt json"))?;
    atomic_write(&dir.join("attempt.json"), &bytes, 0o600)?;
    Ok(())
}

pub fn clear_attempt(root: &Path, name: &str) -> Result<(), StoreError> {
    match fs::remove_file(attempt_path(root, name)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoreOutcome {
    Stored,
    /// A valid bundle for this name is already at least as new.
    KeptCurrent,
}

/// Replace the bundle only when `not_after` is strictly newer than a valid
/// bundle already stored for the same name. An unreadable bundle is missing.
pub fn store_bundle(
    root: &Path,
    name: &str,
    pem: &[u8],
    not_after: SystemTime,
) -> Result<StoreOutcome, StoreError> {
    if pem.is_empty() || !pem_has_key_and_cert(pem) {
        return Err(StoreError::Invalid(
            "bundle must hold a key and a certificate",
        ));
    }
    let dir = name_dir(root, name);
    fs::create_dir_all(&dir)?;
    let path = dir.join("bundle.pem");
    if let Some(existing) = read_bundle_not_after(&path) {
        if not_after <= existing {
            return Ok(StoreOutcome::KeptCurrent);
        }
    }
    atomic_write(&path, pem, 0o600)?;
    Ok(StoreOutcome::Stored)
}

pub fn read_bundle(root: &Path, name: &str) -> Option<Vec<u8>> {
    let path = bundle_path(root, name);
    let bytes = fs::read(&path).ok()?;
    if pem_has_key_and_cert(&bytes) {
        Some(bytes)
    } else {
        None
    }
}

/// Every stored bundle that parses. A corrupt file is skipped.
pub fn load_bundles(root: &Path) -> Vec<(String, Vec<u8>)> {
    let dir = root.join("names");
    let entries = match fs::read_dir(&dir) {
        Ok(e) => e,
        Err(_) => return Vec::new(),
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let name = name_from_dir(&entry.file_name().to_string_lossy());
        if let Some(bytes) = read_bundle(root, &name) {
            out.push((name, bytes));
        }
    }
    out
}

pub fn legacy_files_unchanged(root: &Path, before: &[(String, Option<Vec<u8>>)]) -> bool {
    before.iter().all(|(name, previous)| {
        let path = root.join(name);
        match (previous, fs::read(&path).ok()) {
            (None, None) => !path.exists(),
            (Some(a), Some(b)) => a == &b,
            _ => false,
        }
    })
}

pub fn snapshot_legacy(root: &Path) -> Vec<(String, Option<Vec<u8>>)> {
    LEGACY
        .iter()
        .map(|name| {
            let path = root.join(name);
            (name.to_string(), fs::read(&path).ok())
        })
        .collect()
}

fn read_bundle_not_after(path: &Path) -> Option<SystemTime> {
    let bytes = fs::read(path).ok()?;
    if !pem_has_key_and_cert(&bytes) {
        return None;
    }
    crate::catalog::not_after_of_pem(&bytes)
}

fn pem_has_key_and_cert(pem: &[u8]) -> bool {
    let text = String::from_utf8_lossy(pem);
    text.contains("PRIVATE KEY") && text.contains("BEGIN CERTIFICATE")
}

fn atomic_write(path: &Path, data: &[u8], mode: u32) -> Result<(), StoreError> {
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
    {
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
    }
    fs::rename(&tmp, path)?;
    if let Ok(dir) = File::open(parent) {
        let _ = dir.sync_all();
    }
    Ok(())
}

pub fn unix_secs(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

pub fn from_unix(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(secs)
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
        fs::write(root.join("fullchain.pem"), b"chain").unwrap();
        fs::write(root.join("privkey.pem"), b"key").unwrap();
        fs::write(root.join("metadata.json"), b"{}").unwrap();
        let before = snapshot_legacy(root);
        let bad = name_dir(root, "example.com").join("bundle.pem");
        fs::create_dir_all(bad.parent().unwrap()).unwrap();
        fs::write(&bad, b"not a certificate").unwrap();
        assert!(read_bundle(root, "example.com").is_none());
        store_bundle(
            root,
            "example.com",
            &pem(),
            UNIX_EPOCH + Duration::from_secs(10),
        )
        .unwrap();
        assert!(legacy_files_unchanged(root, &before));
        assert!(read_bundle(root, "example.com").is_some());
    }

    #[test]
    fn rotation_keeps_the_newer_bundle() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let older = UNIX_EPOCH + Duration::from_secs(100);
        let newer = UNIX_EPOCH + Duration::from_secs(200);
        assert_eq!(
            store_bundle(root, "a.example.com", &pem(), newer).unwrap(),
            StoreOutcome::Stored
        );
        let first = fs::read(bundle_path(root, "a.example.com")).unwrap();
        assert_eq!(
            store_bundle(root, "a.example.com", &pem(), older).unwrap(),
            StoreOutcome::KeptCurrent
        );
        assert_eq!(fs::read(bundle_path(root, "a.example.com")).unwrap(), first);
        let _ = older;
    }

    #[test]
    fn replace_of_a_missing_bundle_file_is_a_create() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!bundle_path(dir.path(), "new.example.com").exists());
        store_bundle(
            dir.path(),
            "new.example.com",
            &pem(),
            UNIX_EPOCH + Duration::from_secs(5),
        )
        .unwrap();
        assert!(bundle_path(dir.path(), "new.example.com").exists());
    }
}
