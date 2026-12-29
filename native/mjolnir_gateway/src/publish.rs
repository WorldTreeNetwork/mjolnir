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

fn digest_line(digest: &str) -> io::Result<String> {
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
    Ok(format!("{digest}\n"))
}

/// Write and chmod the temporary marker. Failure leaves the live state alone.
pub fn stage_applied(state_dir: &Path, digest: &str) -> io::Result<PathBuf> {
    let line = digest_line(digest)?;
    fs::create_dir_all(state_dir)?;
    let tmp = state_dir.join(format!(
        ".applied-config.{}.tmp",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let write = (|| -> io::Result<()> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o644);
        }
        let mut file = options.open(&tmp)?;
        file.write_all(line.as_bytes())?;
        file.sync_all()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = file.metadata()?.permissions();
            perms.set_mode(0o644);
            fs::set_permissions(&tmp, perms)?;
        }
        Ok(())
    })();
    if let Err(err) = write {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(tmp)
}

fn commit_applied(state_dir: &Path, tmp: &Path) -> io::Result<()> {
    fs::rename(tmp, applied_path(state_dir))?;
    if let Ok(dir) = File::open(state_dir) {
        let _ = dir.sync_all();
    }
    Ok(())
}

/// Stage the marker, then swap both values, then rename the marker into place.
/// An unchanged digest does not touch the marker. A failed stage keeps the
/// previous values. A failed rename puts those values back.
pub fn publish_pair<A, B>(
    routes: &ArcSwap<A>,
    catalog: &ArcSwap<B>,
    state_dir: &Path,
    next_routes: Arc<A>,
    next_catalog: Arc<B>,
    digest: &str,
) -> io::Result<()> {
    let line = digest_line(digest)?;
    if read_applied(state_dir)?.as_deref() == Some(line.as_str()) {
        routes.store(next_routes);
        catalog.store(next_catalog);
        return Ok(());
    }
    let tmp = stage_applied(state_dir, digest)?;
    let old_routes = routes.load_full();
    let old_catalog = catalog.load_full();
    routes.store(next_routes);
    catalog.store(Arc::clone(&next_catalog));
    if let Err(err) = commit_applied(state_dir, &tmp) {
        routes.store(old_routes);
        catalog.store(old_catalog);
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

/// Replace a stale startup marker. On failure the caller removes it and retries.
pub fn install_applied(state_dir: &Path, digest: &str) -> io::Result<()> {
    let line = digest_line(digest)?;
    if read_applied(state_dir)?.as_deref() == Some(line.as_str()) {
        return Ok(());
    }
    let tmp = stage_applied(state_dir, digest)?;
    if let Err(err) = commit_applied(state_dir, &tmp) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_marker_is_replaced_by_the_first_publish() {
        let dir = tempfile::tempdir().unwrap();
        write_applied(dir.path(), &"ab".repeat(32)).unwrap();
        let routes = ArcSwap::from_pointee(1u32);
        let catalog = ArcSwap::from_pointee(1u32);
        publish_pair(
            &routes,
            &catalog,
            dir.path(),
            Arc::new(2),
            Arc::new(3),
            &"cd".repeat(32),
        )
        .unwrap();
        assert_eq!(*routes.load_full(), 2);
        assert_eq!(*catalog.load_full(), 3);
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
    fn an_unchanged_digest_does_not_replace_the_marker() {
        let dir = tempfile::tempdir().unwrap();
        let digest = "11".repeat(32);
        let routes = ArcSwap::from_pointee(1u32);
        let catalog = ArcSwap::from_pointee(1u32);
        publish_pair(
            &routes,
            &catalog,
            dir.path(),
            Arc::new(1),
            Arc::new(1),
            &digest,
        )
        .unwrap();
        let inode = fs::metadata(applied_path(dir.path())).unwrap();
        publish_pair(
            &routes,
            &catalog,
            dir.path(),
            Arc::new(1),
            Arc::new(9),
            &digest,
        )
        .unwrap();
        assert_eq!(*catalog.load_full(), 9);
        assert_eq!(
            fs::metadata(applied_path(dir.path()))
                .unwrap()
                .modified()
                .ok(),
            inode.modified().ok()
        );
        assert_eq!(
            read_applied(dir.path()).unwrap().unwrap(),
            format!("{digest}\n")
        );
    }

    #[test]
    fn a_failed_stage_keeps_the_previous_state_and_marker() {
        let dir = tempfile::tempdir().unwrap();
        let routes = ArcSwap::from_pointee(1u32);
        let catalog = ArcSwap::from_pointee(1u32);
        publish_pair(
            &routes,
            &catalog,
            dir.path(),
            Arc::new(1),
            Arc::new(1),
            &"aa".repeat(32),
        )
        .unwrap();
        let err = publish_pair(
            &routes,
            &catalog,
            dir.path(),
            Arc::new(2),
            Arc::new(2),
            "not-a-digest",
        );
        assert!(err.is_err());
        assert_eq!(*routes.load_full(), 1);
        assert_eq!(*catalog.load_full(), 1);
        assert_eq!(
            read_applied(dir.path()).unwrap().unwrap(),
            format!("{}\n", "aa".repeat(32))
        );
    }
}
