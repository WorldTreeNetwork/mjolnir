//! Size-capped reads of regular files. A FIFO or a huge file must not stall
//! the process or exhaust memory. Opens are non-blocking so a pipe returns
//! immediately.

use std::fs::OpenOptions;
use std::io::{self, Read};
use std::path::Path;

pub const MAX_PEM: u64 = 1024 * 1024;
pub const MAX_CONFIG: u64 = 4 * 1024 * 1024;

#[cfg(target_os = "linux")]
pub(crate) const O_NONBLOCK: i32 = 0o4000;
#[cfg(target_os = "macos")]
pub(crate) const O_NONBLOCK: i32 = 0x4;
#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
pub(crate) const O_NONBLOCK: i32 = 0o4000;

/// Read a regular file up to `max` bytes. Anything else is an error.
pub fn read_regular(path: &Path, max: u64) -> io::Result<Vec<u8>> {
    #[cfg(unix)]
    {
        read_opened(path, max, 0, |_| Ok(()))
    }
    #[cfg(not(unix))]
    {
        let meta = std::fs::metadata(path)?;
        if !meta.is_file() || meta.len() > max {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "refusing a non-regular or oversized file",
            ));
        }
        let mut file = OpenOptions::new().read(true).open(path)?;
        let mut buf = Vec::new();
        file.read_to_end(&mut buf)?;
        Ok(buf)
    }
}

/// The same for a record this crate or the controller writes: a symbolic link
/// in its place is not a regular file, wherever it leads. `check` sees the
/// metadata of the file that was opened.
#[cfg(unix)]
pub fn read_record(
    path: &Path,
    max: u64,
    check: impl FnOnce(&std::fs::Metadata) -> io::Result<()>,
) -> io::Result<Vec<u8>> {
    read_opened(path, max, libc::O_NOFOLLOW, check).map_err(|err| {
        let link = std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_symlink());
        if link && err.raw_os_error() == Some(libc::ELOOP) {
            not_regular(path)
        } else {
            err
        }
    })
}

#[cfg(unix)]
fn not_regular(path: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        format!("{} is not a regular file", path.display()),
    )
}

#[cfg(unix)]
fn read_opened(
    path: &Path,
    max: u64,
    flags: i32,
    check: impl FnOnce(&std::fs::Metadata) -> io::Result<()>,
) -> io::Result<Vec<u8>> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut options = OpenOptions::new();
    options.read(true).custom_flags(O_NONBLOCK | flags);
    let file = options.open(path)?;
    let meta = file.metadata()?;
    if !meta.file_type().is_file() {
        return Err(not_regular(path));
    }
    check(&meta)?;
    let mut buf = Vec::new();
    file.take(max + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > max {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{} is larger than {max} bytes", path.display()),
        ));
    }
    Ok(buf)
}
