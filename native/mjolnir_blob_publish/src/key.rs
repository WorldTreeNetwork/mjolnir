//! Signing seeds come from one protected file. They are not arguments.

use std::fs::File;
use std::io::Read;
use std::path::Path;

use rustix::process::geteuid;

#[derive(Debug, thiserror::Error)]
pub enum KeyError {
    #[error("key file is missing")]
    Missing,
    #[error("key file must be a regular file, not a symlink")]
    Symlink,
    #[error("key file must be mode 0600 or stricter")]
    Exposed,
    #[error("key file must be owned by this user")]
    Owner,
    #[error("key file must be 32 raw bytes or ed25519-seed plus 64 hex digits")]
    Format,
    #[error("key file could not be read")]
    Io,
}

/// Read a seed and zero the stack buffer the caller does not keep.
///
/// Accepts exactly 32 raw bytes, or `ed25519-seed:` plus 64 lowercase hex
/// digits and an optional trailing newline. Nothing else.
pub fn load_seed(path: &Path) -> Result<[u8; 32], KeyError> {
    if path.as_os_str().is_empty() || path == Path::new("-") {
        return Err(KeyError::Format);
    }
    use rustix::fs::{open, Mode, OFlags};
    let mut file = File::from(
        open(
            path,
            OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK,
            Mode::empty(),
        )
        .map_err(|err| {
            if err == rustix::io::Errno::LOOP {
                KeyError::Symlink
            } else {
                KeyError::Missing
            }
        })?,
    );
    let meta = file.metadata().map_err(|_| KeyError::Io)?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err(KeyError::Symlink);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.mode() & 0o077 != 0 || meta.nlink() != 1 {
            return Err(KeyError::Exposed);
        }
        if meta.uid() != geteuid().as_raw() {
            return Err(KeyError::Owner);
        }
    }
    if meta.len() > 80 {
        return Err(KeyError::Format);
    }

    let mut buf = [0u8; 80];
    let n = file.read(&mut buf).map_err(|_| KeyError::Io)?;
    let mut extra = [0u8; 1];
    if file.read(&mut extra).map_err(|_| KeyError::Io)? != 0 {
        buf.fill(0);
        return Err(KeyError::Format);
    }
    let seed = parse(&buf[..n]);
    buf.fill(0);
    seed
}

fn parse(bytes: &[u8]) -> Result<[u8; 32], KeyError> {
    if bytes.len() == 32 {
        let mut seed = [0u8; 32];
        seed.copy_from_slice(bytes);
        return Ok(seed);
    }
    let text = bytes.strip_suffix(b"\n").unwrap_or(bytes);
    let hex = text
        .strip_prefix(b"ed25519-seed:")
        .ok_or(KeyError::Format)?;
    if hex.len() != 64 || !hex.iter().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Err(KeyError::Format);
    }
    let mut seed = [0u8; 32];
    for (i, byte) in seed.iter_mut().enumerate() {
        *byte = (nibble(hex[i * 2]) << 4) | nibble(hex[i * 2 + 1]);
    }
    Ok(seed)
}

fn nibble(b: u8) -> u8 {
    match b {
        b'0'..=b'9' => b - b'0',
        b'a'..=b'f' => b - b'a' + 10,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;

    fn write_mode(bytes: &[u8], mode: u32) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "mjolnir-blob-publish-key-{}-{}",
            std::process::id(),
            mode
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("seed");
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .open(&path)
            .unwrap();
        file.write_all(bytes).unwrap();
        path
    }

    #[test]
    fn rejects_group_readable_and_symlink() {
        let path = write_mode(&[7; 32], 0o640);
        assert!(matches!(load_seed(&path), Err(KeyError::Exposed)));
        let link = path.parent().unwrap().join("link");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert!(matches!(load_seed(&link), Err(KeyError::Symlink)));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn accepts_raw_and_hex_line() {
        let raw = write_mode(&[9; 32], 0o600);
        assert_eq!(load_seed(&raw).unwrap(), [9; 32]);
        let mut line = b"ed25519-seed:".to_vec();
        line.extend([b'a'; 64]);
        line.push(b'\n');
        let hex = write_mode(&line, 0o600);
        let seed = load_seed(&hex).unwrap();
        assert_eq!(seed[0], 0xaa);
        assert!(load_seed(Path::new("-")).is_err());
        let _ = std::fs::remove_dir_all(raw.parent().unwrap());
        let _ = std::fs::remove_dir_all(hex.parent().unwrap());
    }
}
