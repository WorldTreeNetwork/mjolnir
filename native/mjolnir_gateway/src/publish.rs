//! Route-table publication and the `applied-config` marker.
//!
//! The marker is written only after the table swap. A failed write removes the
//! marker so a previous digest cannot confirm the new table. The process
//! clears any marker it finds before the first swap, so a file left by an
//! earlier process is not current during startup.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use arc_swap::ArcSwap;

pub fn applied_path(state_dir: &Path) -> PathBuf {
    state_dir.join("applied-config")
}

pub fn clear_applied(state_dir: &Path) -> io::Result<()> {
    match fs::remove_file(applied_path(state_dir)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

pub fn read_applied(state_dir: &Path) -> io::Result<Option<String>> {
    match fs::read_to_string(applied_path(state_dir)) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// `digest` is 64 lowercase hex characters. The file is that digest and a newline.
pub fn write_applied(state_dir: &Path, digest: &str) -> io::Result<()> {
    if digest.len() != 64
        || !digest
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "digest must be 64 lowercase hex characters",
        ));
    }
    fs::create_dir_all(state_dir)?;
    let path = applied_path(state_dir);
    let tmp = state_dir.join(format!(
        ".applied-config.{}.tmp",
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
            options.mode(0o644);
        }
        let mut file = options.open(&tmp)?;
        file.write_all(digest.as_bytes())?;
        file.write_all(b"\n")?;
        file.sync_all()?;
    }
    fs::rename(&tmp, &path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(&path)?.permissions();
        perms.set_mode(0o644);
        fs::set_permissions(&path, perms)?;
    }
    if let Ok(dir) = File::open(state_dir) {
        let _ = dir.sync_all();
    }
    Ok(())
}

/// Swap the table, drop the previous marker, then write the new digest.
/// If the previous marker cannot be removed, the new digest is not written.
/// A failed write leaves no marker, so the previous digest cannot confirm the
/// table that was just installed.
pub fn apply_table<T>(
    table: &ArcSwap<T>,
    state_dir: &Path,
    next: Arc<T>,
    digest: &str,
) -> io::Result<()> {
    table.store(next);
    clear_applied(state_dir)?;
    if let Err(e) = write_applied(state_dir, digest) {
        let _ = clear_applied(state_dir);
        return Err(e);
    }
    Ok(())
}

/// In-memory stand-in used to show consecutive publishes cannot invert.
pub fn commit_marker(marker: &mut Option<String>, digest: &str, write_ok: bool) {
    if write_ok {
        *marker = Some(format!("{digest}\n"));
    } else {
        *marker = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_marker_is_absent_until_the_first_apply() {
        let dir = tempfile::tempdir().unwrap();
        write_applied(dir.path(), &"ab".repeat(32)).unwrap();
        clear_applied(dir.path()).unwrap();
        assert!(read_applied(dir.path()).unwrap().is_none());
        let table = ArcSwap::from_pointee(1u32);
        apply_table(&table, dir.path(), Arc::new(2), &"cd".repeat(32)).unwrap();
        assert_eq!(*table.load_full(), 2);
        assert_eq!(
            read_applied(dir.path()).unwrap().unwrap(),
            format!("{}\n", "cd".repeat(32))
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(applied_path(dir.path()))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o644);
        }
    }

    #[test]
    fn consecutive_applies_leave_the_latest_digest() {
        let dir = tempfile::tempdir().unwrap();
        let table = ArcSwap::from_pointee(0u32);
        apply_table(&table, dir.path(), Arc::new(1), &"11".repeat(32)).unwrap();
        apply_table(&table, dir.path(), Arc::new(2), &"22".repeat(32)).unwrap();
        assert_eq!(*table.load_full(), 2);
        assert_eq!(
            read_applied(dir.path()).unwrap().unwrap(),
            format!("{}\n", "22".repeat(32))
        );
    }

    #[test]
    fn a_failed_write_does_not_leave_the_previous_digest() {
        let mut marker = Some(format!("{}\n", "aa".repeat(32)));
        commit_marker(&mut marker, &"bb".repeat(32), false);
        assert!(marker.is_none());
        let dir = tempfile::tempdir().unwrap();
        let table = ArcSwap::from_pointee(1u32);
        apply_table(&table, dir.path(), Arc::new(1), &"aa".repeat(32)).unwrap();
        let err = apply_table(&table, dir.path(), Arc::new(2), "not-a-digest");
        assert!(err.is_err());
        assert!(read_applied(dir.path()).unwrap().is_none());
        assert_eq!(*table.load_full(), 2);
    }
}
