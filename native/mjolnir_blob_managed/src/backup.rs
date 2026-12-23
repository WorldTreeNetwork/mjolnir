// SPDX-License-Identifier: AGPL-3.0-or-later

//! Transfer immutable journal snapshot files to and from managed B2.

use std::{io, path::Path, time::Duration};

use aws_sdk_s3::{
    config::{retry::RetryConfig, RequestChecksumCalculation},
    primitives::{ByteStream, Length},
    Client,
};
use mjolnir_blob_publication::NamespaceId;
use tempfile::NamedTempFile;
use tokio::{
    fs::File,
    io::{self as async_io, AsyncRead, AsyncReadExt, AsyncSeekExt, AsyncWrite, AsyncWriteExt},
    time::timeout,
};

const TRANSFER_TIMEOUT: Duration = Duration::from_secs(300);
const BUFFER_SIZE: usize = 64 * 1024;
/// Maximum supported snapshot size for the single-PUT transfer.
pub const MAX_SNAPSHOT_BYTES: u64 = 5_000_000_000;
pub const BACKUP_PREFIX: &str = "managed/backups/journal/v1/";

/// Obtain these values from trusted snapshot metadata independent of B2.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SnapshotPin {
    pub namespace: NamespaceId,
    pub digest: blake3::Hash,
    pub length: u64,
}

/// Persist this locator alongside the snapshot pin in trusted backup metadata.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BackupVersion {
    pub backup_id: [u8; 16],
    pub version_id: String,
}

#[derive(Debug, thiserror::Error)]
pub enum BackupError {
    #[error("snapshot exceeds the single-PUT size limit")]
    TooLarge,
    #[error("snapshot source must be a regular file")]
    Source,
    #[error("snapshot length differs from its pin")]
    Length,
    #[error("snapshot digest differs from its pin")]
    Digest,
    #[error("backup version is missing, invalid, or differs from its pin")]
    Version,
    #[error("could not generate a backup identifier")]
    Random,
    #[error("backup store {0} failed")]
    Backend(&'static str),
    #[error("snapshot transfer timed out")]
    Timeout,
    #[error("snapshot I/O failed")]
    Io(#[from] io::Error),
}

pub struct BackupStore {
    client: Client,
    bucket: String,
    transfer_timeout: Duration,
}

impl BackupStore {
    pub fn new(client: Client, bucket: String) -> Self {
        Self {
            client,
            bucket,
            transfer_timeout: TRANSFER_TIMEOUT,
        }
    }

    /// Set the deadline for the entire transfer, including upload readback.
    pub fn with_timeout(mut self, transfer_timeout: Duration) -> Self {
        self.transfer_timeout = transfer_timeout;
        self
    }

    /// Upload an immutable snapshot file and return its locator after verifying
    /// the exact stored B2 version.
    pub async fn upload(
        &self,
        source: &Path,
        pin: SnapshotPin,
    ) -> Result<BackupVersion, BackupError> {
        timeout(self.transfer_timeout, self.upload_inner(source, pin))
            .await
            .map_err(|_| BackupError::Timeout)?
    }

    async fn upload_inner(
        &self,
        source: &Path,
        pin: SnapshotPin,
    ) -> Result<BackupVersion, BackupError> {
        let length = checked_length(pin)?;
        if !tokio::fs::symlink_metadata(source).await?.is_file() {
            return Err(BackupError::Source);
        }
        let mut file = File::open(source).await?;
        let metadata = file.metadata().await?;
        if !metadata.is_file() {
            return Err(BackupError::Source);
        }
        if metadata.len() != pin.length {
            return Err(BackupError::Length);
        }
        verify(&mut file, &mut async_io::sink(), pin).await?;
        file.rewind().await?;

        let mut backup_id = [0; 16];
        getrandom::fill(&mut backup_id).map_err(|_| BackupError::Random)?;
        let body = ByteStream::read_from()
            .file(file)
            .length(Length::Exact(pin.length))
            .buffer_size(BUFFER_SIZE)
            .build()
            .await
            .map_err(|_| BackupError::Backend("upload body"))?;

        // B2 does not support conditional PUT. Each attempt gets a fresh key,
        // and SDK retries are disabled because a lost response is ambiguous.
        let response = self
            .client
            .put_object()
            .bucket(&self.bucket)
            .key(backup_key(pin.namespace, backup_id))
            .content_length(length)
            .body(body)
            .customize()
            .config_override(
                aws_sdk_s3::Config::builder()
                    .retry_config(RetryConfig::disabled())
                    .request_checksum_calculation(RequestChecksumCalculation::WhenRequired),
            )
            .send()
            .await
            .map_err(|_| BackupError::Backend("PUT"))?;
        let version = BackupVersion {
            backup_id,
            version_id: response
                .version_id()
                .filter(|version| valid_version(version))
                .ok_or(BackupError::Version)?
                .to_owned(),
        };
        let mut readback = self.read_version(pin, &version).await?.into_async_read();
        verify(&mut readback, &mut async_io::sink(), pin).await?;
        Ok(version)
    }

    /// Download into a newly created temporary file in a private scratch
    /// directory. The verified file is returned at offset zero and is removed
    /// when dropped. The caller supplies a locator and pin from trusted metadata.
    pub async fn download(
        &self,
        scratch: &Path,
        pin: SnapshotPin,
        version: &BackupVersion,
    ) -> Result<NamedTempFile, BackupError> {
        timeout(self.transfer_timeout, async {
            let mut body = self.read_version(pin, version).await?.into_async_read();
            let temporary = NamedTempFile::new_in(scratch)?;
            let mut file = File::from_std(temporary.as_file().try_clone()?);
            verify(&mut body, &mut file, pin).await?;
            file.flush().await?;
            file.rewind().await?;
            Ok(temporary)
        })
        .await
        .map_err(|_| BackupError::Timeout)?
    }

    async fn read_version(
        &self,
        pin: SnapshotPin,
        version: &BackupVersion,
    ) -> Result<ByteStream, BackupError> {
        let length = checked_length(pin)?;
        if !valid_version(&version.version_id) {
            return Err(BackupError::Version);
        }
        let output = self
            .client
            .get_object()
            .bucket(&self.bucket)
            .key(backup_key(pin.namespace, version.backup_id))
            .version_id(&version.version_id)
            .send()
            .await
            .map_err(|_| BackupError::Backend("GET"))?;
        if output.version_id() != Some(version.version_id.as_str()) {
            return Err(BackupError::Version);
        }
        if output.content_length() != Some(length) {
            return Err(BackupError::Length);
        }
        Ok(output.body)
    }
}

fn backup_key(namespace: NamespaceId, backup_id: [u8; 16]) -> String {
    format!(
        "{BACKUP_PREFIX}{namespace}/{:032x}",
        u128::from_be_bytes(backup_id)
    )
}

fn checked_length(pin: SnapshotPin) -> Result<i64, BackupError> {
    if pin.length > MAX_SNAPSHOT_BYTES {
        return Err(BackupError::TooLarge);
    }
    Ok(pin.length as i64)
}

fn valid_version(version: &str) -> bool {
    !version.is_empty() && version != "null" && version.bytes().all(|byte| byte.is_ascii_graphic())
}

async fn verify(
    source: &mut (impl AsyncRead + Unpin),
    destination: &mut (impl AsyncWrite + Unpin),
    pin: SnapshotPin,
) -> Result<(), BackupError> {
    let mut buffer = vec![0; BUFFER_SIZE];
    let mut remaining = pin.length;
    let mut digest = blake3::Hasher::new();
    while remaining > 0 {
        let limit = remaining.min(buffer.len() as u64) as usize;
        let read = source.read(&mut buffer[..limit]).await?;
        if read == 0 {
            return Err(BackupError::Length);
        }
        let bytes = &buffer[..read];
        digest.update(bytes);
        destination.write_all(bytes).await?;
        remaining -= read as u64;
    }
    if source.read(&mut buffer[..1]).await? != 0 {
        return Err(BackupError::Length);
    }
    if digest.finalize() != pin.digest {
        return Err(BackupError::Digest);
    }
    Ok(())
}
