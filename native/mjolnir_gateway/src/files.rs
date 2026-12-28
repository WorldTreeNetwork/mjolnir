//! Size-capped reads of regular files. A FIFO or a huge file must not stall
//! the process or exhaust memory. Opens are non-blocking so a pipe returns
//! immediately.

use std::fs::OpenOptions;
use std::io::{self, Read};
use std::path::Path;

pub const MAX_PEM: u64 = 1024 * 1024;
pub const MAX_CONFIG: u64 = 4 * 1024 * 1024;

#[cfg(target_os = "linux")]
const O_NONBLOCK: i32 = 0o4000;
#[cfg(target_os = "macos")]
const O_NONBLOCK: i32 = 0x4;
#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
const O_NONBLOCK: i32 = 0o4000;

/// Read a regular file up to `max` bytes. Anything else is an error.
pub fn read_regular(path: &Path, max: u64) -> io::Result<Vec<u8>> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let mut options = OpenOptions::new();
        options.read(true).custom_flags(O_NONBLOCK);
        let mut file = options.open(path)?;
        let meta = file.metadata()?;
        if !meta.file_type().is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{} is not a regular file", path.display()),
            ));
        }
        if meta.len() > max {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{} is larger than {max} bytes", path.display()),
            ));
        }
        let mut buf = Vec::new();
        file.read_to_end(&mut buf)?;
        if buf.len() as u64 > max {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{} is larger than {max} bytes", path.display()),
            ));
        }
        Ok(buf)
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
