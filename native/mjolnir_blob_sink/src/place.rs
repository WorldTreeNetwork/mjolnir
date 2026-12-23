//! Names, opens and renames. Everything is relative to one directory handle
//! that is opened once, and no final component is ever followed.
//!
//! SPDX-License-Identifier: MIT OR Apache-2.0

use std::ffi::{OsStr, OsString};
use std::fs::{File, TryLockError};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use rustix::fs::{self, AtFlags, Mode, OFlags, RenameFlags, CWD};
use rustix::io::Errno;

use crate::SinkError;

pub(crate) struct Dir {
    pub(crate) handle: File,
}

fn at(what: &'static str) -> impl Fn(Errno) -> SinkError {
    move |e| SinkError::Io(what, e.into())
}

/// Split a destination into its open directory and final name.
pub(crate) fn split(destination: &Path) -> Result<(Dir, OsString), SinkError> {
    let name = destination
        .file_name()
        .ok_or(SinkError::InvalidDestination)?;
    // `file_name` accepts "a/" and "a/.".
    if !destination
        .as_os_str()
        .as_bytes()
        .ends_with(name.as_bytes())
    {
        return Err(SinkError::InvalidDestination);
    }
    let parent = match destination.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
    let handle =
        fs::openat(CWD, parent, flags, Mode::empty()).map_err(at("open destination directory"))?;
    Ok((
        Dir {
            handle: File::from(handle),
        },
        name.to_owned(),
    ))
}

impl Dir {
    /// Device and inode of `name` itself, not of a symlink's target.
    pub(crate) fn identity(&self, name: &OsStr) -> Result<Option<(u64, u64)>, SinkError> {
        match fs::statat(&self.handle, name, AtFlags::SYMLINK_NOFOLLOW) {
            // Field widths differ between Linux and macOS.
            #[allow(clippy::unnecessary_cast)]
            Ok(st) => Ok(Some((st.st_dev as u64, st.st_ino as u64))),
            Err(Errno::NOENT) => Ok(None),
            Err(e) => Err(at("stat")(e)),
        }
    }

    pub(crate) fn is(&self, name: &OsStr, file: &File) -> Result<bool, SinkError> {
        Ok(self.identity(name)? == Some(inode(file)?))
    }

    fn open(&self, name: &OsStr, flags: OFlags) -> Result<Option<File>, SinkError> {
        // NONBLOCK keeps a planted FIFO from hanging the open.
        let flags = flags | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
        match fs::openat(&self.handle, name, flags, Mode::RUSR | Mode::WUSR) {
            Ok(fd) => Ok(Some(File::from(fd))),
            Err(Errno::NOENT) => Ok(None),
            Err(Errno::LOOP | Errno::ISDIR | Errno::NXIO) => Err(unsafe_file(name)),
            Err(e) => Err(at("open")(e)),
        }
    }

    /// Open a finished file for reading.
    pub(crate) fn open_read(&self, name: &OsStr) -> Result<Option<File>, SinkError> {
        let Some(file) = self.open(name, OFlags::RDONLY)? else {
            return Ok(None);
        };
        if !meta(&file)?.is_file() {
            return Err(unsafe_file(name));
        }
        Ok(Some(file))
    }

    /// Open or create one of our working files.
    pub(crate) fn open_private(
        &self,
        name: &OsStr,
        create: bool,
    ) -> Result<Option<File>, SinkError> {
        let mut flags = OFlags::RDWR;
        if create {
            flags |= OFlags::CREATE;
        }
        let Some(file) = self.open(name, flags)? else {
            return Ok(None);
        };
        check_private(name, &file)?;
        Ok(Some(file))
    }

    /// Open and exclusively lock `name`. The holder unlinks the file while it
    /// still holds the lock, so a lock on an inode that has lost its name is
    /// worthless and the open is repeated.
    pub(crate) fn open_locked(
        &self,
        name: &OsStr,
        create: bool,
    ) -> Result<Option<File>, SinkError> {
        let mut flags = OFlags::RDWR;
        if create {
            flags |= OFlags::CREATE;
        }
        for _ in 0..16 {
            let Some(file) = self.open(name, flags)? else {
                return Ok(None);
            };
            match file.try_lock() {
                Ok(()) => {}
                Err(TryLockError::WouldBlock) => return Err(SinkError::Busy),
                Err(TryLockError::Error(e)) => return Err(SinkError::Io("lock journal", e)),
            }
            if self.is(name, &file)? {
                check_private(name, &file)?;
                return Ok(Some(file));
            }
        }
        Err(SinkError::Busy)
    }

    /// Atomic rename that fails if `to` exists.
    pub(crate) fn publish(&self, from: &OsStr, to: &OsStr) -> Result<(), SinkError> {
        let d = &self.handle;
        let done = match fs::renameat_with(d, from, d, to, RenameFlags::NOREPLACE) {
            // No exclusive rename on this filesystem. `link` is also atomic
            // and also refuses an existing name.
            Err(Errno::INVAL | Errno::NOSYS | Errno::NOTSUP) => {
                fs::linkat(d, from, d, to, AtFlags::empty())
                    .and_then(|()| fs::unlinkat(d, from, AtFlags::empty()))
            }
            other => other,
        };
        match done {
            Ok(()) => Ok(()),
            Err(Errno::EXIST) => Err(SinkError::DestinationExists),
            Err(e) => Err(at("publish")(e)),
        }
    }

    pub(crate) fn unlink(&self, name: &OsStr) -> Result<(), SinkError> {
        match fs::unlinkat(&self.handle, name, AtFlags::empty()) {
            Ok(()) | Err(Errno::NOENT) => Ok(()),
            Err(e) => Err(at("unlink")(e)),
        }
    }
}

pub(crate) fn meta(file: &File) -> Result<std::fs::Metadata, SinkError> {
    file.metadata().map_err(|e| SinkError::Io("stat", e))
}

pub(crate) fn inode(file: &File) -> Result<(u64, u64), SinkError> {
    let m = meta(file)?;
    Ok((m.dev(), m.ino()))
}

pub(crate) fn chmod(file: &File, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    file.set_permissions(std::fs::Permissions::from_mode(mode))
}

fn unsafe_file(name: &OsStr) -> SinkError {
    SinkError::UnsafeFile(name.to_string_lossy().into_owned())
}

/// A second hard link means writes would also land in someone else's file.
fn check_private(name: &OsStr, file: &File) -> Result<(), SinkError> {
    let m = meta(file)?;
    let ours = m.is_file()
        && m.nlink() == 1
        && m.uid() == rustix::process::geteuid().as_raw()
        && m.mode() & 0o022 == 0;
    if ours {
        Ok(())
    } else {
        Err(unsafe_file(name))
    }
}
