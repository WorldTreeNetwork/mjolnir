//! The `applied-config` marker.
//!
//! The file holds the digest of the configuration whose route table is being
//! served. It is removed before a different table goes live and written after
//! it, so it never names a table that is not live. A reload that changes
//! nothing does not touch it.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn applied_path(state_dir: &Path) -> PathBuf {
    state_dir.join("applied-config")
}

/// Remove the marker. One that cannot be removed is emptied instead, so a
/// digest left by an earlier process confirms nothing. An error means the
/// earlier contents are still there. Replacing the file is not tried: a
/// rename onto it needs what the unlink was refused.
pub fn clear_applied(state_dir: &Path) -> io::Result<()> {
    let path = applied_path(state_dir);
    match fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => {
            let mut options = OpenOptions::new();
            options.write(true).truncate(true);
            #[cfg(unix)]
            {
                // A pipe with no reader must fail here, not block.
                use std::os::unix::fs::OpenOptionsExt;
                options.custom_flags(crate::files::O_NONBLOCK);
            }
            match options.open(&path) {
                Ok(_) => Ok(()),
                Err(_) => Err(e),
            }
        }
    }
}

/// Whether the marker holds exactly `digest`.
pub fn applied_is(state_dir: &Path, digest: &str) -> bool {
    digest_line(digest).is_ok_and(|line| marker_is(state_dir, &line))
}

/// `digest` is 64 lowercase hex characters. The file is that and a newline.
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

fn marker_is(state_dir: &Path, line: &str) -> bool {
    // A pipe at this path must not block the publisher.
    crate::files::read_regular(&applied_path(state_dir), 128)
        .is_ok_and(|bytes| bytes == line.as_bytes())
}

/// Write the marker beside its final place, synced and mode 0644.
fn stage(state_dir: &Path, line: &str) -> io::Result<PathBuf> {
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
        #[cfg(unix)]
        {
            // The mode above is cut by the umask.
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(0o644))?;
        }
        file.sync_all()
    })();
    if let Err(err) = write {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(tmp)
}

fn commit(state_dir: &Path, tmp: &Path) -> io::Result<()> {
    if let Err(err) = fs::rename(tmp, applied_path(state_dir)) {
        let _ = fs::remove_file(tmp);
        return Err(err);
    }
    if let Ok(dir) = File::open(state_dir) {
        let _ = dir.sync_all();
    }
    Ok(())
}

/// How a table went live.
#[derive(Debug)]
pub enum Published {
    /// The marker names this table.
    Confirmed,
    /// The table is live and there is no marker. The caller retries
    /// [`install_applied`].
    Unconfirmed(io::Error),
}

/// Make a table live with `swap` and move the marker to `digest`.
///
/// An error means `swap` did not run and the marker is as it was. The marker
/// is staged first and the old one removed before the swap, so a full disk or
/// a marker that cannot be removed refuses the reload instead of leaving the
/// old digest to vouch for the new table.
pub fn publish(state_dir: &Path, digest: &str, swap: impl FnOnce()) -> io::Result<Published> {
    let line = digest_line(digest)?;
    if marker_is(state_dir, &line) {
        swap();
        return Ok(Published::Confirmed);
    }
    let tmp = stage(state_dir, &line)?;
    crate::hooks::gate("publish:staged");
    if let Err(err) = clear_applied(state_dir) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    crate::hooks::gate("publish:cleared");
    swap();
    crate::hooks::gate("publish:swapped");
    Ok(match commit(state_dir, &tmp) {
        Ok(()) => Published::Confirmed,
        Err(err) => Published::Unconfirmed(err),
    })
}

/// Write the marker for the table that is already live.
pub fn install_applied(state_dir: &Path, digest: &str) -> io::Result<()> {
    let line = digest_line(digest)?;
    if marker_is(state_dir, &line) {
        return Ok(());
    }
    let tmp = stage(state_dir, &line)?;
    commit(state_dir, &tmp)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn marker(dir: &Path) -> Option<String> {
        fs::read_to_string(applied_path(dir)).ok()
    }

    #[test]
    fn a_new_digest_replaces_the_marker_after_the_swap() {
        let dir = tempfile::tempdir().unwrap();
        install_applied(dir.path(), &"ab".repeat(32)).unwrap();
        let swapped = Cell::new(false);
        let seen_at_swap = Cell::new(None);
        let outcome = publish(dir.path(), &"cd".repeat(32), || {
            seen_at_swap.set(Some(marker(dir.path())));
            swapped.set(true);
        })
        .unwrap();
        assert!(matches!(outcome, Published::Confirmed));
        assert!(swapped.get());
        // At the moment of the swap no marker vouched for either table.
        assert_eq!(seen_at_swap.take(), Some(None));
        assert_eq!(marker(dir.path()), Some(format!("{}\n", "cd".repeat(32))));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(applied_path(dir.path()))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o644);
        }
    }

    #[test]
    fn an_unchanged_digest_swaps_without_touching_the_marker() {
        let dir = tempfile::tempdir().unwrap();
        let digest = "11".repeat(32);
        install_applied(dir.path(), &digest).unwrap();
        let before = fs::metadata(applied_path(dir.path())).unwrap();
        let seen_at_swap = Cell::new(None);
        publish(dir.path(), &digest, || {
            seen_at_swap.set(marker(dir.path()));
        })
        .unwrap();
        assert_eq!(seen_at_swap.take(), Some(format!("{digest}\n")));
        let after = fs::metadata(applied_path(dir.path())).unwrap();
        assert_eq!(after.modified().ok(), before.modified().ok());
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            assert_eq!(after.ino(), before.ino());
        }
    }

    #[test]
    fn a_digest_that_is_not_one_swaps_nothing() {
        let dir = tempfile::tempdir().unwrap();
        install_applied(dir.path(), &"aa".repeat(32)).unwrap();
        let swapped = Cell::new(false);
        assert!(publish(dir.path(), "not-a-digest", || swapped.set(true)).is_err());
        assert!(!swapped.get());
        assert_eq!(marker(dir.path()), Some(format!("{}\n", "aa".repeat(32))));
    }

    #[test]
    fn a_marker_that_cannot_be_removed_refuses_the_swap() {
        let dir = tempfile::tempdir().unwrap();
        // A directory is neither unlinked nor truncated.
        fs::create_dir(applied_path(dir.path())).unwrap();
        fs::write(applied_path(dir.path()).join("keep"), b"").unwrap();
        let swapped = Cell::new(false);
        assert!(publish(dir.path(), &"cd".repeat(32), || swapped.set(true)).is_err());
        assert!(!swapped.get());
        let left: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(left, ["applied-config"], "the staged file was left behind");
    }

    #[cfg(unix)]
    #[test]
    fn a_marker_that_cannot_be_unlinked_is_emptied() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        install_applied(dir.path(), &"ab".repeat(32)).unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o555)).unwrap();
        let refused = fs::write(dir.path().join("probe"), b"").is_err();
        let cleared = clear_applied(dir.path());
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
        if !refused {
            // Root is not stopped by the mode.
            return;
        }
        cleared.unwrap();
        assert_eq!(marker(dir.path()), Some(String::new()));
    }
}
