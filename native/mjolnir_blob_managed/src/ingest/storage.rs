// SPDX-License-Identifier: AGPL-3.0-or-later

use std::{
    fs::File,
    io::{BufReader, BufWriter, Read, Seek, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

use async_trait::async_trait;
use bao_tree::{io::sync::outboard_post_order, BaoTree, BlockSize};
use futures_util::StreamExt;
use mjolnir_blob_door::{
    proof::index_key,
    store::{object_key, BlobStream},
};
use mjolnir_blob_publication::{BlobRoot, Sha256Digest};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

use super::{index_bytes, IngestError, Reservation};

#[async_trait]
pub trait ManagedWriter: Send + Sync {
    /// None means this exact key is absent. Permission and backend errors
    /// must remain errors.
    async fn read(&self, key: &str) -> Result<Option<(u64, BlobStream)>, IngestError>;
    /// Called only for absent keys under the ingest service's root lock.
    async fn write(&self, key: &str, file: tokio::fs::File, length: u64)
        -> Result<(), IngestError>;
}

#[async_trait]
pub trait DurableWriter: Send + Sync {
    async fn persist(
        &self,
        root: BlobRoot,
        length: u64,
        sha256: Sha256Digest,
        data: &File,
        index: &File,
    ) -> Result<(), IngestError>;
}
#[async_trait]
impl<W: ManagedWriter> DurableWriter for W {
    async fn persist(
        &self,
        root: BlobRoot,
        length: u64,
        sha256: Sha256Digest,
        data: &File,
        index: &File,
    ) -> Result<(), IngestError> {
        verify_durable(self, root, length, sha256, data, index).await
    }
}

pub(super) async fn spool(
    dir: &Path,
    mut body: BlobStream,
    root: BlobRoot,
    length: u64,
) -> Result<(File, Sha256Digest), IngestError> {
    let mut file = tokio::fs::File::from_std(tempfile::tempfile_in(dir)?);
    let mut b3 = blake3::Hasher::new();
    let mut sha = Sha256::new();
    let mut remaining = length;
    while let Some(chunk) = body.next().await {
        let chunk = chunk.map_err(|_| IngestError::Body)?;
        remaining = remaining
            .checked_sub(chunk.len() as u64)
            .ok_or(IngestError::Body)?;
        for window in chunk.chunks(64 * 1024) {
            b3.update(window);
            sha.update(window);
            file.write_all(window).await?;
        }
    }
    if remaining != 0 || b3.finalize().as_bytes() != root.as_bytes() {
        return Err(IngestError::Body);
    }
    file.flush().await?;
    Ok((
        file.into_std().await,
        Sha256Digest::from_bytes(sha.finalize().into()),
    ))
}

pub(super) async fn index(
    dir: PathBuf,
    mut data: File,
    root: BlobRoot,
    length: u64,
    reservation: Arc<Reservation>,
) -> Result<(File, File), IngestError> {
    let cancel = CancellationToken::new();
    let _cancel_on_drop = cancel.clone().drop_guard();
    tokio::task::spawn_blocking(move || {
        // Keep the scratch reservation until this task actually stops if the
        // request is cancelled during outboard generation.
        let _reservation = reservation;
        let mut index = tempfile::tempfile_in(dir)?;
        data.rewind()?;
        let mut source = CancelRead(BufReader::new(&data), cancel);
        let mut writer = BufWriter::new(&mut index);
        let tree = BaoTree::new(length, BlockSize::from_chunk_log(4));
        let digest = outboard_post_order(&mut source, tree, &mut writer)?;
        writer.flush()?;
        drop(writer);
        if digest.as_bytes() != root.as_bytes()
            || source.read(&mut [0])? != 0
            || index.metadata()?.len() != index_bytes(length)
        {
            return Err(IngestError::Durable);
        }
        Ok((data, index))
    })
    .await
    .map_err(|_| IngestError::Unavailable)?
}

struct CancelRead<R>(R, CancellationToken);

impl<R: Read> Read for CancelRead<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.1.is_cancelled() {
            return Err(std::io::Error::other("index build cancelled"));
        }
        self.0.read(buf)
    }
}

async fn persisted(
    writer: &dyn ManagedWriter,
    key: &str,
    spool: &File,
    length: u64,
) -> Result<BlobStream, IngestError> {
    let (stored, stream) = match writer.read(key).await? {
        Some(object) => object,
        None => {
            writer.write(key, start_of(spool).await?, length).await?;
            writer.read(key).await?.ok_or(IngestError::Durable)?
        }
    };
    if stored != length {
        return Err(IngestError::Durable);
    }
    Ok(stream)
}

pub(super) async fn verify_durable(
    writer: &dyn ManagedWriter,
    root: BlobRoot,
    length: u64,
    sha256: Sha256Digest,
    data: &File,
    index: &File,
) -> Result<(), IngestError> {
    let mut body = persisted(writer, &object_key(&root.to_string()), data, length).await?;
    let mut remaining = length;
    let mut b3 = blake3::Hasher::new();
    let mut sha = Sha256::new();
    while let Some(chunk) = body.next().await {
        let chunk = chunk.map_err(|_| IngestError::Durable)?;
        remaining = remaining
            .checked_sub(chunk.len() as u64)
            .ok_or(IngestError::Durable)?;
        b3.update(&chunk);
        sha.update(&chunk);
    }
    if remaining != 0
        || b3.finalize().as_bytes() != root.as_bytes()
        || Sha256Digest::from_bytes(sha.finalize().into()) != sha256
    {
        return Err(IngestError::Durable);
    }

    // A single group carries its full proof in the object itself.
    let mut remaining = index_bytes(length);
    if remaining == 0 {
        return Ok(());
    }
    let mut body = persisted(writer, &index_key(root.as_bytes()), index, remaining).await?;
    let mut local = start_of(index).await?;
    let mut buf = vec![0; 64 * 1024];
    while let Some(chunk) = body.next().await {
        let chunk = chunk.map_err(|_| IngestError::Durable)?;
        remaining = remaining
            .checked_sub(chunk.len() as u64)
            .ok_or(IngestError::Durable)?;
        for window in chunk.chunks(buf.len()) {
            local.read_exact(&mut buf[..window.len()]).await?;
            if buf[..window.len()] != *window {
                return Err(IngestError::Durable);
            }
        }
    }
    if remaining != 0 {
        return Err(IngestError::Durable);
    }
    Ok(())
}

// Each use is sequential under the root lock. Cloned descriptors share the
// spool's cursor, so rewind before giving a reader to the SDK or verifier.
async fn start_of(file: &File) -> Result<tokio::fs::File, IngestError> {
    let mut reader = tokio::fs::File::from_std(file.try_clone()?);
    reader.rewind().await?;
    Ok(reader)
}
