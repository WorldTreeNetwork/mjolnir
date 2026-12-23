//! Trusted Bao indexes live outside the writable legacy .obao namespace.
use crate::{hash_to_base58, store::object_key, CanonicalStore, DiskCache, StoreError};
use bao_tree::{io::sync::outboard_post_order, BaoTree, BlockSize};
use std::io::{self, BufWriter, Read, Write};
use tokio::sync::Semaphore;
use tokio_util::io::{StreamReader, SyncIoBridge};

pub const GROUP: u64 = 16 * 1024;
static BUILDERS: Semaphore = Semaphore::const_new(2);

pub fn index_key(root: &[u8; 32]) -> String {
    format!("proof/v1/b3/{}.obao", hash_to_base58(root))
}

fn failure(err: impl std::fmt::Display) -> StoreError {
    StoreError::Backend(format!("proof index: {err}"))
}

/// Rebuild from canonical bytes, without trusting the cache or an existing
/// sidecar. A bad source cannot replace a good index. Queue at the caller.
pub async fn repair<S: CanonicalStore>(
    store: &S,
    cache: &DiskCache,
    root: [u8; 32],
    max_bytes: u64,
) -> Result<(), StoreError> {
    let permit = BUILDERS.try_acquire().map_err(failure)?;
    let (len, stream) = store
        .get_stream(&object_key(&hash_to_base58(&root)))
        .await?;
    if len > max_bytes {
        return Err(failure("oversize object"));
    }
    let reader = SyncIoBridge::new(StreamReader::new(stream));
    build(store, cache, reader, root, len, permit).await
}

/// Called only on the closed, hash-checked incoming file after B2 confirmation.
pub(crate) async fn ingest<S: CanonicalStore + 'static>(
    store: std::sync::Arc<S>,
    cache: std::sync::Arc<DiskCache>,
    path: &std::path::Path,
    root: [u8; 32],
    len: u64,
) -> Result<(), StoreError> {
    if len <= GROUP {
        return Ok(());
    }
    let permit = BUILDERS.try_acquire().map_err(failure)?;
    let reader = tokio::fs::File::open(path)
        .await
        .map_err(failure)?
        .into_std()
        .await;
    // An open descriptor survives promotion or eviction of the incoming path.
    tokio::spawn(async move {
        if let Err(e) = build(&*store, &cache, reader, root, len, permit).await {
            tracing::warn!(error = %e, hash = %hash_to_base58(&root), "proof index requires repair");
        }
    });
    Ok(())
}

async fn build<S: CanonicalStore>(
    store: &S,
    cache: &DiskCache,
    mut reader: impl Read + Send + 'static,
    root: [u8; 32],
    len: u64,
    permit: tokio::sync::SemaphorePermit<'static>,
) -> Result<(), StoreError> {
    let mut scratch = cache.create_incoming().await.map_err(failure)?;
    let file = scratch
        .take_file()
        .ok_or_else(|| failure("scratch file"))?
        .into_std()
        .await;
    let (scratch, _permit) = tokio::task::spawn_blocking(move || {
        let tree = BaoTree::new(len, BlockSize::from_chunk_log(4));
        let mut writer = BufWriter::new(file);
        let digest = outboard_post_order(&mut reader, tree, &mut writer)?;
        if digest.as_bytes() != &root || reader.read(&mut [0])? != 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "object mismatch",
            ));
        }
        writer.flush()?;
        Ok((scratch, permit))
    })
    .await
    .map_err(failure)?
    .map_err(failure)?;
    if len <= GROUP {
        return Ok(());
    }
    let key = index_key(&root);
    store.put_path(&key, &scratch.path).await?;
    if store.head(&key).await? != (len.div_ceil(GROUP) - 1) * 64 {
        return Err(failure("index length not confirmed"));
    }
    Ok(())
}
