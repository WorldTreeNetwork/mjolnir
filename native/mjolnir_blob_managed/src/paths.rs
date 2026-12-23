// SPDX-License-Identifier: AGPL-3.0-or-later

use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

use crate::{Config, StartupError};

const CACHE: &str = "MANAGED_CACHE_DIR";
const STATE: &str = "MANAGED_STATE_DIR";
const LEGACY: &str = "MANAGED_LEGACY_CACHE_DIR";
const BTRFS: &str = "MANAGED_BTRFS_ROOT";

pub(crate) fn validate_layout(config: &Config, credential: &Path) -> Result<(), StartupError> {
    let cache = resolve_directory(&config.cache_dir, CACHE, true)?;
    let state = resolve_directory(&config.state_dir, STATE, true)?;
    let guest = resolve_directory(&config.legacy_cache_dir, LEGACY, false)?;
    let btrfs = resolve_directory(&config.btrfs_root, BTRFS, false)?;
    check_overlap((&cache, CACHE), (&state, STATE))?;
    for managed in [(cache.as_path(), CACHE), (state.as_path(), STATE)] {
        for protected in [(guest.as_path(), LEGACY), (btrfs.as_path(), BTRFS)] {
            check_overlap(managed, protected)?;
        }
    }

    // Resolve the credential's parent separately. A root-controlled
    // credential must never be read from any of these storage trees.
    let credential_parent = credential
        .parent()
        .filter(|p| p.is_absolute())
        .ok_or(StartupError::Credential)?;
    let credential_dir = resolve_directory(credential_parent, "CREDENTIALS_DIRECTORY", true)?;
    for (root, name) in [
        (&cache, CACHE),
        (&state, STATE),
        (&guest, LEGACY),
        (&btrfs, BTRFS),
    ] {
        if credential_dir.starts_with(root) {
            return Err(StartupError::Overlap("CREDENTIALS_DIRECTORY", name));
        }
    }

    // Validate both trees before DiskCache::open creates or sweeps anything.
    for (path, name) in [(&cache, CACHE), (&state, STATE)] {
        let metadata = fs::metadata(path).map_err(|e| StartupError::Inspect(name, e))?;
        if metadata.mode() & 0o077 != 0 {
            return Err(StartupError::UnsafePath(name));
        }
        check_tree(path, name)?;
    }
    for child in [cache.join("incoming"), cache.join("objects")] {
        match fs::symlink_metadata(child) {
            Ok(meta) if !meta.is_dir() => return Err(StartupError::UnsafePath(CACHE)),
            Err(e) if e.kind() != io::ErrorKind::NotFound => {
                return Err(StartupError::Inspect(CACHE, e))
            }
            _ => {}
        }
    }
    Ok(())
}

fn resolve_directory(
    path: &Path,
    name: &'static str,
    managed: bool,
) -> Result<PathBuf, StartupError> {
    if path.components().any(|part| part == Component::ParentDir) {
        return Err(StartupError::UnsafePath(name));
    }
    for part in path.ancestors() {
        match fs::symlink_metadata(part) {
            Ok(meta) if meta.is_dir() => {}
            Ok(meta) if meta.is_symlink() && !managed => {
                let target = fs::metadata(part).map_err(|e| StartupError::Inspect(name, e))?;
                if !target.is_dir() {
                    return Err(StartupError::UnsafePath(name));
                }
            }
            Ok(_) => return Err(StartupError::UnsafePath(name)),
            Err(e) if e.kind() == io::ErrorKind::NotFound && (!managed || part != path) => {}
            Err(e) => return Err(StartupError::Inspect(name, e)),
        }
    }
    mjolnir_blob_door::resolve_path(path).map_err(|e| StartupError::Inspect(name, e))
}

fn check_overlap(
    (left, left_name): (&Path, &'static str),
    (right, right_name): (&Path, &'static str),
) -> Result<(), StartupError> {
    if left.starts_with(right) || right.starts_with(left) {
        return Err(StartupError::Overlap(left_name, right_name));
    }
    Ok(())
}

fn check_tree(root: &Path, name: &'static str) -> Result<(), StartupError> {
    let uid = rustix::process::geteuid().as_raw();
    let mut directories = vec![root.to_path_buf()];
    while let Some(path) = directories.pop() {
        let meta = fs::symlink_metadata(&path).map_err(|e| StartupError::Inspect(name, e))?;
        if meta.uid() != uid || meta.mode() & 0o022 != 0 {
            return Err(StartupError::UnsafePath(name));
        }
        if meta.is_dir() {
            for entry in fs::read_dir(path).map_err(|e| StartupError::Inspect(name, e))? {
                directories.push(entry.map_err(|e| StartupError::Inspect(name, e))?.path());
            }
        } else if !meta.is_file() || meta.nlink() != 1 {
            return Err(StartupError::UnsafePath(name));
        }
    }
    Ok(())
}

pub(crate) fn service_key(path: &Path) -> Result<String, StartupError> {
    let meta = fs::symlink_metadata(path).map_err(|_| StartupError::Credential)?;
    if !meta.is_file()
        || meta.nlink() != 1
        || meta.mode() & 0o077 != 0
        || (meta.uid() != 0 && meta.uid() != rustix::process::geteuid().as_raw())
    {
        return Err(StartupError::Credential);
    }
    let mut key = String::new();
    File::open(path)
        .and_then(|file| file.take(1025).read_to_string(&mut key))
        .map_err(|_| StartupError::Credential)?;
    let key = key.strip_suffix('\n').unwrap_or(&key);
    if key.is_empty() || key.len() > 1024 || !key.bytes().all(|c| c.is_ascii_graphic()) {
        return Err(StartupError::Credential);
    }
    Ok(key.to_owned())
}
