//! Rollback-resistant checkpoints and one pinned release per name.
//!
//! A checkpoint file is replaced only by the same record or a higher sequence.
//! A torn write stays in a temporary file and is never loaded. A present file
//! that does not decode fails closed: it is not treated as first contact.
//!
//! SPDX-License-Identifier: MIT OR Apache-2.0

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use mjolnir_blob_publication::{
    Authority, BlobRoot, Checkpoint, FileName, Head, MediaType, NamespaceId, PublicationName,
    RecordId, Role, Sha256Digest, Signed, MAX_ENVELOPE_BYTES,
};

use crate::Error;

const CHECKPOINT_MAGIC: &[u8] = b"mjolnir-blob-resolver/checkpoint/v1\0";
const PIN_MAGIC: &[u8] = b"mjolnir-blob-resolver/pin/v1\0";
const CONFLICT_MAGIC: &[u8] = b"mjolnir-blob-resolver/conflict/v1\0";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Authority = 1,
    Head = 2,
}

/// The artifact a download must keep using. It does not name the mutable head.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinnedArtifact {
    pub namespace: NamespaceId,
    pub name: PublicationName,
    pub release_id: RecordId,
    pub role: Role,
    pub filename: FileName,
    pub media: MediaType,
    pub root: BlobRoot,
    pub length: u64,
    pub sha256: Sha256Digest,
}

pub(crate) struct Store {
    root: PathBuf,
    _lock: File,
}

impl Store {
    pub(crate) fn open(root: impl Into<PathBuf>) -> Result<Self, Error> {
        let root = root.into();
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&root).map_err(|_| Error::Store)?;
        let meta = fs::symlink_metadata(&root).map_err(|_| Error::Store)?;
        if !meta.is_dir() {
            return Err(Error::Store);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if meta.permissions().mode() & 0o022 != 0 {
                return Err(Error::Store);
            }
        }
        let lock = File::open(&root).map_err(|_| Error::Store)?;
        lock.try_lock().map_err(|error| match error {
            std::fs::TryLockError::WouldBlock => Error::Busy,
            _ => Error::Store,
        })?;
        Ok(Self { root, _lock: lock })
    }

    pub(crate) fn authority(
        &self,
        namespace: NamespaceId,
    ) -> Result<Option<SavedCheckpoint>, Error> {
        self.load_checkpoint(
            &self.authority_path(namespace)?,
            Kind::Authority,
            namespace,
            None,
        )
    }

    pub(crate) fn head(
        &self,
        namespace: NamespaceId,
        name: &PublicationName,
    ) -> Result<Option<SavedCheckpoint>, Error> {
        self.load_checkpoint(
            &self.head_path(namespace, name)?,
            Kind::Head,
            namespace,
            Some(name),
        )
    }

    pub(crate) fn pin(
        &self,
        namespace: NamespaceId,
        name: &PublicationName,
    ) -> Result<Option<PinnedArtifact>, Error> {
        let path = self.pin_path(namespace, name)?;
        let Some(bytes) = read_optional(&path)? else {
            return Ok(None);
        };
        decode_pin(&bytes, namespace, name).map(Some)
    }

    /// Advance one checkpoint. A lower sequence, or the same sequence with
    /// another id, is refused and the previous file is left untouched.
    pub(crate) fn put_authority(&self, signed: &Signed<Authority>) -> Result<(), Error> {
        let record = signed.record();
        self.put_checkpoint(CheckpointWrite {
            path: self.authority_path(record.ns)?,
            kind: Kind::Authority,
            namespace: record.ns,
            name: None,
            seq: signed.record().seq,
            id: signed.id(),
            envelope: signed.envelope(),
        })
    }

    pub(crate) fn put_head(&self, signed: &Signed<Head>) -> Result<(), Error> {
        let record = signed.record();
        self.put_checkpoint(CheckpointWrite {
            path: self.head_path(record.ns, &record.name)?,
            kind: Kind::Head,
            namespace: record.ns,
            name: Some(&record.name),
            seq: record.seq,
            id: signed.id(),
            envelope: signed.envelope(),
        })
    }

    pub(crate) fn put_pin(&self, pin: &PinnedArtifact) -> Result<(), Error> {
        let path = self.pin_path(pin.namespace, &pin.name)?;
        if let Some(current) = self.pin(pin.namespace, &pin.name)? {
            if current != *pin {
                return Err(Error::PinnedDiffers);
            }
        }
        atomic_write(&path, &encode_pin(pin))
    }

    /// Keep the accepted and received authority and head envelopes. Checkpoints
    /// are not changed.
    pub(crate) fn put_conflict(
        &self,
        namespace: NamespaceId,
        name: &PublicationName,
        accepted_authority: &[u8],
        received_authority: &[u8],
        accepted_head: &[u8],
        received_head: &[u8],
    ) -> Result<(), Error> {
        for envelope in [
            accepted_authority,
            received_authority,
            accepted_head,
            received_head,
        ] {
            if envelope.len() > MAX_ENVELOPE_BYTES {
                return Err(Error::OverLimit);
            }
        }
        let path = self.name_dir(namespace, name)?.join("conflict.bin");
        let mut bytes = Vec::new();
        bytes.extend_from_slice(CONFLICT_MAGIC);
        for envelope in [
            accepted_authority,
            received_authority,
            accepted_head,
            received_head,
        ] {
            push_blob(&mut bytes, envelope);
        }
        atomic_write(&path, &bytes)
    }

    /// Drop the pinned release so a later resolve may select the current head.
    /// Checkpoints stay, so an older head is still a rollback.
    pub(crate) fn abandon(
        &self,
        namespace: NamespaceId,
        name: &PublicationName,
    ) -> Result<(), Error> {
        let path = self.pin_path(namespace, name)?;
        match fs::remove_file(&path) {
            Ok(()) => File::open(path.parent().ok_or(Error::Store)?)
                .and_then(|f| f.sync_all())
                .map_err(|_| Error::Store),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Err(Error::NoPin),
            Err(_) => Err(Error::Store),
        }
    }

    fn put_checkpoint(&self, write: CheckpointWrite<'_>) -> Result<(), Error> {
        let CheckpointWrite {
            path,
            kind,
            namespace,
            name,
            seq,
            id,
            envelope,
        } = write;
        if envelope.len() > MAX_ENVELOPE_BYTES {
            return Err(Error::OverLimit);
        }
        if let Some(current) = self.load_checkpoint(&path, kind, namespace, name)? {
            if seq < current.checkpoint.seq {
                return Err(Error::Verify(
                    mjolnir_blob_publication::VerifyError::Rollback {
                        accepted: current.checkpoint.seq,
                        received: seq,
                    },
                ));
            }
            if seq == current.checkpoint.seq && id != current.checkpoint.id {
                return Err(Error::Verify(
                    mjolnir_blob_publication::VerifyError::Conflict,
                ));
            }
            if current.envelope == envelope {
                return Ok(());
            }
            if seq == current.checkpoint.seq {
                return Err(Error::Verify(
                    mjolnir_blob_publication::VerifyError::Conflict,
                ));
            }
        }
        let mut bytes = Vec::new();
        bytes.extend_from_slice(CHECKPOINT_MAGIC);
        bytes.push(kind as u8);
        bytes.extend_from_slice(namespace.as_bytes());
        match name {
            Some(name) => push_text(&mut bytes, name.as_str()),
            None => bytes.push(0),
        }
        bytes.extend_from_slice(&seq.to_be_bytes());
        bytes.extend_from_slice(id.as_bytes());
        push_blob(&mut bytes, envelope);
        atomic_write(&path, &bytes)
    }

    fn load_checkpoint(
        &self,
        path: &Path,
        kind: Kind,
        namespace: NamespaceId,
        name: Option<&PublicationName>,
    ) -> Result<Option<SavedCheckpoint>, Error> {
        let Some(bytes) = read_optional(path)? else {
            return Ok(None);
        };
        decode_checkpoint(&bytes, kind, namespace, name).map(Some)
    }

    fn authority_path(&self, namespace: NamespaceId) -> Result<PathBuf, Error> {
        Ok(self.namespace_dir(namespace)?.join("authority.bin"))
    }

    fn head_path(&self, namespace: NamespaceId, name: &PublicationName) -> Result<PathBuf, Error> {
        Ok(self.name_dir(namespace, name)?.join("head.bin"))
    }

    fn pin_path(&self, namespace: NamespaceId, name: &PublicationName) -> Result<PathBuf, Error> {
        Ok(self.name_dir(namespace, name)?.join("pin.bin"))
    }

    fn namespace_dir(&self, namespace: NamespaceId) -> Result<PathBuf, Error> {
        child_dir(&self.root, component(&namespace.to_string())?)
    }

    fn name_dir(&self, namespace: NamespaceId, name: &PublicationName) -> Result<PathBuf, Error> {
        child_dir(&self.namespace_dir(namespace)?, component(name.as_str())?)
    }
}

pub(crate) struct SavedCheckpoint {
    pub(crate) checkpoint: Checkpoint,
    pub(crate) envelope: Vec<u8>,
}

impl SavedCheckpoint {
    pub(crate) fn checkpoint(&self) -> Checkpoint {
        self.checkpoint
    }
}

fn component(text: &str) -> Result<&str, Error> {
    if text.is_empty()
        || text == "."
        || text == ".."
        || !text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        return Err(Error::Store);
    }
    Ok(text)
}

fn child_dir(parent: &Path, name: &str) -> Result<PathBuf, Error> {
    let path = parent.join(name);
    match fs::create_dir(&path) {
        Ok(()) => File::open(parent)
            .and_then(|f| f.sync_all())
            .map_err(|_| Error::Store)?,
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
            if !fs::symlink_metadata(&path)
                .map_err(|_| Error::Store)?
                .is_dir()
            {
                return Err(Error::Corrupt);
            }
        }
        Err(_) => return Err(Error::Store),
    }
    Ok(path)
}

fn read_optional(path: &Path) -> Result<Option<Vec<u8>>, Error> {
    use std::io::Read;
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(Error::Store),
    };
    const LIMIT: u64 = MAX_ENVELOPE_BYTES as u64 + 512;
    if !meta.is_file() || meta.len() > LIMIT {
        return Err(Error::Corrupt);
    }
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|f| f.take(LIMIT + 1).read_to_end(&mut bytes))
        .map_err(|_| Error::Store)?;
    if bytes.len() as u64 > LIMIT {
        return Err(Error::Corrupt);
    }
    Ok(Some(bytes))
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), Error> {
    let dir = path.parent().ok_or(Error::Store)?;
    fs::create_dir_all(dir).map_err(|_| Error::Store)?;
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| Error::Store)?
        .as_nanos();
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or(Error::Store)?;
    let temporary = dir.join(format!(".{name}.{}.{nanos}.tmp", std::process::id()));
    let write = (|| -> std::io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        file.write_all(bytes)?;
        file.sync_all()?;
        fs::rename(&temporary, path)?;
        File::open(dir)?.sync_all()?;
        Ok(())
    })();
    if write.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    write.map_err(|_| Error::Store)
}

fn push_text(out: &mut Vec<u8>, text: &str) {
    out.push(u8::try_from(text.len()).unwrap_or(u8::MAX));
    out.extend_from_slice(text.as_bytes());
}

fn push_blob(out: &mut Vec<u8>, bytes: &[u8]) {
    let length = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
    out.extend_from_slice(&length.to_be_bytes());
    out.extend_from_slice(bytes);
}

fn decode_checkpoint(
    mut bytes: &[u8],
    kind: Kind,
    namespace: NamespaceId,
    name: Option<&PublicationName>,
) -> Result<SavedCheckpoint, Error> {
    bytes = strip_magic(bytes, CHECKPOINT_MAGIC)?;
    let stored_kind = take(&mut bytes)?;
    if stored_kind != kind as u8 {
        return Err(Error::Corrupt);
    }
    let stored_ns = take_array(&mut bytes)?;
    if stored_ns != *namespace.as_bytes() {
        return Err(Error::Corrupt);
    }
    let stored_name = take_text(&mut bytes)?;
    match name {
        Some(name) if stored_name == name.as_str() => {}
        None if stored_name.is_empty() => {}
        _ => return Err(Error::Corrupt),
    }
    let seq = u64::from_be_bytes(take_array(&mut bytes)?);
    let id = RecordId::from_bytes(take_array(&mut bytes)?);
    let envelope = take_blob(&mut bytes)?;
    if !bytes.is_empty() || envelope.len() > MAX_ENVELOPE_BYTES {
        return Err(Error::Corrupt);
    }
    let checkpoint = match kind {
        Kind::Authority => {
            let signed = Signed::<Authority>::open(&envelope).map_err(|_| Error::Corrupt)?;
            if signed.record().ns != namespace || signed.record().seq != seq || signed.id() != id {
                return Err(Error::Corrupt);
            }
            Checkpoint::of(&signed)
        }
        Kind::Head => {
            let signed = Signed::<Head>::open(&envelope).map_err(|_| Error::Corrupt)?;
            let record = signed.record();
            if record.ns != namespace
                || name.is_some_and(|name| record.name != *name)
                || record.seq != seq
                || signed.id() != id
            {
                return Err(Error::Corrupt);
            }
            Checkpoint::of(&signed)
        }
    };
    Ok(SavedCheckpoint {
        checkpoint,
        envelope,
    })
}

fn encode_pin(pin: &PinnedArtifact) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(PIN_MAGIC);
    bytes.extend_from_slice(pin.namespace.as_bytes());
    push_text(&mut bytes, pin.name.as_str());
    bytes.extend_from_slice(pin.release_id.as_bytes());
    push_text(&mut bytes, pin.role.as_str());
    push_text(&mut bytes, pin.filename.as_str());
    push_text(&mut bytes, pin.media.as_str());
    bytes.extend_from_slice(pin.root.as_bytes());
    bytes.extend_from_slice(&pin.length.to_be_bytes());
    bytes.extend_from_slice(pin.sha256.as_bytes());
    bytes
}

fn decode_pin(
    mut bytes: &[u8],
    namespace: NamespaceId,
    name: &PublicationName,
) -> Result<PinnedArtifact, Error> {
    bytes = strip_magic(bytes, PIN_MAGIC)?;
    let stored_ns = NamespaceId::from_bytes(take_array(&mut bytes)?);
    let stored_name = PublicationName::new(take_text(&mut bytes)?).map_err(|_| Error::Corrupt)?;
    if stored_ns != namespace || stored_name != *name {
        return Err(Error::Corrupt);
    }
    let pin = PinnedArtifact {
        namespace: stored_ns,
        name: stored_name,
        release_id: RecordId::from_bytes(take_array(&mut bytes)?),
        role: Role::new(take_text(&mut bytes)?).map_err(|_| Error::Corrupt)?,
        filename: FileName::new(take_text(&mut bytes)?).map_err(|_| Error::Corrupt)?,
        media: MediaType::new(take_text(&mut bytes)?).map_err(|_| Error::Corrupt)?,
        root: BlobRoot::from_bytes(take_array(&mut bytes)?),
        length: u64::from_be_bytes(take_array(&mut bytes)?),
        sha256: Sha256Digest::from_bytes(take_array(&mut bytes)?),
    };
    if !bytes.is_empty() {
        return Err(Error::Corrupt);
    }
    Ok(pin)
}

fn strip_magic<'a>(bytes: &'a [u8], magic: &[u8]) -> Result<&'a [u8], Error> {
    bytes.strip_prefix(magic).ok_or(Error::Corrupt)
}

fn take(bytes: &mut &[u8]) -> Result<u8, Error> {
    let (first, rest) = bytes.split_first().ok_or(Error::Corrupt)?;
    *bytes = rest;
    Ok(*first)
}

fn take_array<const N: usize>(bytes: &mut &[u8]) -> Result<[u8; N], Error> {
    let (head, rest) = bytes.split_at_checked(N).ok_or(Error::Corrupt)?;
    *bytes = rest;
    head.try_into().map_err(|_| Error::Corrupt)
}

struct CheckpointWrite<'a> {
    path: PathBuf,
    kind: Kind,
    namespace: NamespaceId,
    name: Option<&'a PublicationName>,
    seq: u64,
    id: RecordId,
    envelope: &'a [u8],
}

fn take_text(bytes: &mut &[u8]) -> Result<String, Error> {
    let length = usize::from(take(bytes)?);
    let (head, rest) = bytes.split_at_checked(length).ok_or(Error::Corrupt)?;
    *bytes = rest;
    String::from_utf8(head.to_vec()).map_err(|_| Error::Corrupt)
}

fn take_blob(bytes: &mut &[u8]) -> Result<Vec<u8>, Error> {
    let length =
        usize::try_from(u32::from_be_bytes(take_array(bytes)?)).map_err(|_| Error::Corrupt)?;
    if length > MAX_ENVELOPE_BYTES {
        return Err(Error::Corrupt);
    }
    let (head, rest) = bytes.split_at_checked(length).ok_or(Error::Corrupt)?;
    *bytes = rest;
    Ok(head.to_vec())
}
