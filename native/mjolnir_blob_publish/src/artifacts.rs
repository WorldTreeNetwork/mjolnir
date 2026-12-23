//! The three Edgebox artifacts, checked before any signature.

use std::fs::File;
use std::io::Read;
use std::path::Path;

use blake3::Hasher;
use mjolnir_blob_publication::{BlobRoot, FileName, MediaType, Sha256Digest};
use sha2::{Digest, Sha256};

use crate::RunError;

pub const THREE: &[&str] = &["image", "checksum", "manifest"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoleKind {
    Image,
    Checksum,
    Record,
}

impl RoleKind {
    pub const fn tag(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Checksum => "checksum",
            Self::Record => "manifest",
        }
    }

    pub const fn media(self) -> &'static str {
        match self {
            Self::Image => "application/octet-stream",
            Self::Checksum | Self::Record => "text/plain",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Digests {
    pub root: BlobRoot,
    pub sha256: Sha256Digest,
    pub length: u64,
}

#[derive(Clone, Debug)]
pub struct ArtifactBytes {
    pub kind: RoleKind,
    pub filename: FileName,
    pub media: MediaType,
    /// Present only when this process opened the local artifact.
    pub(crate) file: Option<std::sync::Arc<File>>,
    pub digests: Digests,
}

/// Image, its `sha256sum` file, and the build record.
///
/// The checksum file is one `sha256sum` line whose digest is the image.
/// The build record has `git_commit=` and `image_sha256=` lines for that same image.
/// Filenames are `{image}`, `{image}.sha256` and `{image}.manifest`.
pub fn load_three(
    image: &Path,
    checksum: &Path,
    record: &Path,
    commit: &str,
    max_bytes: u64,
) -> Result<(Vec<ArtifactBytes>, String), RunError> {
    let image_name = file_name(image)?;
    let checksum_name = file_name(checksum)?;
    let record_name = file_name(record)?;
    let expected_sum = format!("{image_name}.sha256");
    let expected_record = format!("{image_name}.manifest");
    if checksum_name != expected_sum || record_name != expected_record {
        return Err(RunError::Input(
            "checksum and build record filenames must be the image name plus .sha256 and .manifest",
        ));
    }
    let image = open_file(image, max_bytes)?;
    let checksum = open_file(checksum, max_bytes.min(4096))?;
    let record = open_file(record, max_bytes.min(65536))?;
    let digest = hash_reader(&image, max_bytes)?;
    if digest.length == 0 {
        return Err(RunError::Input("image is empty"));
    }
    let sum = read_small(&checksum, 4096)?;
    let manifest = read_small(&record, 65536)?;
    check_checksum(&sum, &digest.sha256, &image_name)?;
    check_record(&manifest, commit, &digest.sha256, &image_name)?;
    let sha = digest.sha256.to_string();
    let mut artifacts = Vec::new();
    for (kind, name, file, digests) in [
        (RoleKind::Image, image_name, image, digest),
        (
            RoleKind::Checksum,
            checksum_name,
            checksum,
            hash_reader(sum.as_slice(), 4096)?,
        ),
        (
            RoleKind::Record,
            record_name,
            record,
            hash_reader(manifest.as_slice(), 65536)?,
        ),
    ] {
        artifacts.push(ArtifactBytes {
            kind,
            filename: FileName::new(name).map_err(|_| RunError::Input("invalid filename"))?,
            media: MediaType::new(kind.media()).expect("fixed media"),
            file: Some(std::sync::Arc::new(file)),
            digests,
        });
    }
    Ok((artifacts, sha))
}

pub(crate) fn hash_reader(mut input: impl Read, max: u64) -> Result<Digests, RunError> {
    let mut buf = [0u8; 65536];
    let mut b3 = Hasher::new();
    let mut sha = Sha256::new();
    let mut length = 0u64;
    loop {
        let n = input.read(&mut buf).map_err(|_| RunError::Transport)?;
        if n == 0 {
            break;
        }
        length = length
            .checked_add(n as u64)
            .filter(|v| *v <= max)
            .ok_or(RunError::Input("artifact exceeds the size cap"))?;
        b3.update(&buf[..n]);
        sha.update(&buf[..n]);
    }
    Ok(Digests {
        root: BlobRoot::from_bytes(*b3.finalize().as_bytes()),
        sha256: Sha256Digest::from_bytes(sha.finalize().into()),
        length,
    })
}

fn file_name(path: &Path) -> Result<String, RunError> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or(RunError::Input("artifact path needs a filename"))?;
    if name.contains('/') || name.contains('\\') {
        return Err(RunError::Input("artifact filename contains a separator"));
    }
    Ok(name.to_string())
}

fn open_file(path: &Path, max: u64) -> Result<File, RunError> {
    use rustix::fs::{open, Mode, OFlags};
    let file = File::from(
        open(
            path,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(|_| RunError::Input("cannot open artifact"))?,
    );
    let meta = file
        .metadata()
        .map_err(|_| RunError::Input("cannot stat artifact"))?;
    if !meta.is_file() || meta.len() > max {
        return Err(RunError::Input("invalid artifact type or size"));
    }
    Ok(file)
}
fn read_small(file: &File, limit: u64) -> Result<Vec<u8>, RunError> {
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| RunError::Input("cannot read sidecar"))?;
    if bytes.len() as u64 > limit {
        return Err(RunError::Input("sidecar too large"));
    }
    Ok(bytes)
}

fn check_checksum(file: &[u8], image_sha: &Sha256Digest, image_name: &str) -> Result<(), RunError> {
    let text = std::str::from_utf8(file).map_err(|_| RunError::Input("checksum is not utf-8"))?;
    let mut lines = text.lines();
    let line = lines
        .next()
        .ok_or(RunError::Input("checksum file is empty"))?;
    if lines.next().is_some() || !text.ends_with('\n') {
        return Err(RunError::Input(
            "checksum file must be one sha256sum line ending in a newline",
        ));
    }
    let (digest, path) = line
        .split_once("  ")
        .ok_or(RunError::Input("checksum file must be sha256sum output"))?;
    if digest != image_sha.to_string() || path != image_name {
        return Err(RunError::Input("checksum digest does not match the image"));
    }
    Ok(())
}

fn check_record(
    file: &[u8],
    commit: &str,
    image_sha: &Sha256Digest,
    image_name: &str,
) -> Result<(), RunError> {
    let text =
        std::str::from_utf8(file).map_err(|_| RunError::Input("build record is not utf-8"))?;
    if !text.ends_with('\n') {
        return Err(RunError::Input("build record must end in a newline"));
    }
    let mut fields = std::collections::BTreeMap::new();
    for line in text.lines() {
        let (key, value) = line
            .split_once('=')
            .ok_or(RunError::Input("manifest must use key=value"))?;
        if !matches!(
            key,
            "format_version"
                | "built_at"
                | "git_commit"
                | "base_url"
                | "base_sha256"
                | "base_release"
                | "architecture"
                | "profiles"
                | "image"
                | "image_sha256"
        ) || fields.insert(key, value).is_some()
            || value.len() > 2048
            || value.chars().any(char::is_control)
        {
            return Err(RunError::Input("invalid or duplicate manifest field"));
        }
    }
    if fields.get("git_commit") != Some(&commit)
        || fields.get("image") != Some(&image_name)
        || fields.get("format_version") != Some(&"1")
        || fields.get("image_sha256") != Some(&image_sha.to_string().as_str())
    {
        return Err(RunError::Input("manifest does not match image or commit"));
    }
    Ok(())
}
