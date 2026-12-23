//! Trusted Bao indexes live outside the writable legacy .obao namespace.
use crate::{cache::Incoming, hash_to_base58, store::object_key};
use crate::{CanonicalStore, DiskCache, StoreError};
use bao_tree::{io::sync::outboard_post_order, BaoTree, BlockSize};
use futures_util::StreamExt;
use std::io::{self, BufWriter, Read, Seek, Write};
use tokio::sync::{Semaphore, SemaphorePermit};
use tokio_util::io::{StreamReader, SyncIoBridge};
use tokio_util::sync::CancellationToken;

pub const GROUP: u64 = 16 * 1024;
static BUILDERS: Semaphore = Semaphore::const_new(2);

pub fn index_key(root: &[u8; 32]) -> String {
    format!("proof/v1/b3/{}.obao", hash_to_base58(root))
}

fn index_len(len: u64) -> u64 {
    len.div_ceil(GROUP).saturating_sub(1) * 64
}

fn failure(err: impl std::fmt::Display) -> StoreError {
    StoreError::Backend(format!("proof index: {err}"))
}

/// Rebuild from canonical bytes, without trusting the cache or an existing
/// sidecar. A bad source cannot replace a good index. Queue at the caller.
/// Scratch is reserved before the object body is requested.
pub async fn repair<S: CanonicalStore>(
    store: &S,
    cache: &DiskCache,
    root: [u8; 32],
    max_bytes: u64,
) -> Result<(), StoreError> {
    let permit = BUILDERS.try_acquire().map_err(failure)?;
    let cancel = CancellationToken::new();
    let _guard = cancel.clone().drop_guard();
    let key = object_key(&hash_to_base58(&root));
    let len = store.head(&key).await?;
    if len > max_bytes {
        return Err(failure("oversize object"));
    }
    let scratch = Scratch::reserve(cache, len, permit, &cancel).await?;
    let (streamed, stream) = store.get_stream(&key).await?;
    if streamed != len {
        return Err(failure("object length changed"));
    }
    // Ending the stream wakes a builder that is blocked on a stalled origin.
    let stream = Box::pin(stream.take_until(cancel.clone().cancelled_owned()));
    let reader = SyncIoBridge::new(StreamReader::new(stream));
    build(store, scratch, reader, root, len, &cancel).await
}

/// Called only on the closed, hash-checked incoming file after B2 confirmation.
/// Everything slow, including the scratch reservation, runs in the background.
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
        let cancel = CancellationToken::new();
        let _guard = cancel.clone().drop_guard();
        let result = async {
            let scratch = Scratch::reserve(&cache, len, permit, &cancel).await?;
            build(&*store, scratch, reader, root, len, &cancel).await
        };
        if let Err(e) = result.await {
            tracing::warn!(error = %e, hash = %hash_to_base58(&root), "proof index requires repair");
        }
    });
    Ok(())
}

/// Index scratch that already has its final size. Fields drop in order: the
/// file is closed and unlinked before another builder may start.
struct Scratch {
    file: std::fs::File,
    incoming: Incoming,
    _permit: SemaphorePermit<'static>,
}

impl Scratch {
    async fn reserve(
        cache: &DiskCache,
        len: u64,
        permit: SemaphorePermit<'static>,
        cancel: &CancellationToken,
    ) -> Result<Self, StoreError> {
        let mut incoming = cache.create_incoming().await.map_err(failure)?;
        let file = incoming
            .take_file()
            .ok_or_else(|| failure("scratch file"))?
            .into_std()
            .await;
        let mut scratch = Self {
            file,
            incoming,
            _permit: permit,
        };
        let cancel = cancel.clone();
        tokio::task::spawn_blocking(move || {
            zero_fill(&mut scratch.file, index_len(len), &cancel)?;
            Ok::<_, io::Error>(scratch)
        })
        .await
        .map_err(failure)?
        .map_err(|e| failure(format_args!("scratch reservation: {e}")))
    }
}

/// Claim blocks by writing them, since `set_len` would only make a sparse file.
/// This holds where overwrites stay in place, so not on Btrfs or ZFS.
fn zero_fill(
    out: &mut (impl Write + Seek),
    mut len: u64,
    cancel: &CancellationToken,
) -> io::Result<()> {
    let zeros = [0; 64 * 1024];
    while len > 0 {
        check(cancel)?;
        let n = len.min(zeros.len() as u64);
        out.write_all(&zeros[..n as usize])?;
        len -= n;
    }
    out.rewind()
}

fn check(cancel: &CancellationToken) -> io::Result<()> {
    if cancel.is_cancelled() {
        // Not `Interrupted`, which `read_exact` would retry.
        return Err(io::Error::other("build cancelled"));
    }
    Ok(())
}

/// Dropping a future does not stop its blocking task, so each read checks.
struct Cancellable<R> {
    inner: R,
    cancel: CancellationToken,
}

impl<R: Read> Read for Cancellable<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        check(&self.cancel)?;
        self.inner.read(buf)
    }
}

async fn build<S: CanonicalStore>(
    store: &S,
    mut scratch: Scratch,
    reader: impl Read + Send + 'static,
    root: [u8; 32],
    len: u64,
    cancel: &CancellationToken,
) -> Result<(), StoreError> {
    let mut reader = Cancellable {
        inner: reader,
        cancel: cancel.clone(),
    };
    let scratch = tokio::task::spawn_blocking(move || {
        let tree = BaoTree::new(len, BlockSize::from_chunk_log(4));
        let mut writer = BufWriter::new(&mut scratch.file);
        let digest = outboard_post_order(&mut reader, tree, &mut writer)?;
        if digest.as_bytes() != &root || reader.read(&mut [0])? != 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "object mismatch",
            ));
        }
        writer.flush()?;
        drop(writer);
        // Leftover reserved zeros must never be uploaded as index bytes.
        if scratch.file.stream_position()? != index_len(len) {
            return Err(io::Error::other("index length mismatch"));
        }
        // Surface delayed write errors before the file is read back.
        scratch.file.sync_all()?;
        Ok(scratch)
    })
    .await
    .map_err(failure)?
    .map_err(failure)?;
    if len <= GROUP {
        return Ok(());
    }
    let key = index_key(&root);
    store.put_path(&key, &scratch.incoming.path).await?;
    if store.head(&key).await? != index_len(len) {
        return Err(failure("index length not confirmed"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, ErrorKind, SeekFrom};

    /// Accepts `room` bytes and then reports a full disk.
    struct SmallDisk {
        data: Cursor<Vec<u8>>,
        room: usize,
    }

    impl Write for SmallDisk {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            let n = buf.len().min(self.room - self.data.position() as usize);
            if n == 0 {
                return Err(ErrorKind::StorageFull.into());
            }
            self.data.write(&buf[..n])
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Seek for SmallDisk {
        fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
            self.data.seek(pos)
        }
    }

    #[test]
    fn reservation_claims_every_byte_or_fails() {
        let len = 200_000;
        for (room, fits) in [(len, true), (len - 1, false)] {
            let mut disk = SmallDisk {
                data: Cursor::default(),
                room,
            };
            let result = zero_fill(&mut disk, len as u64, &CancellationToken::new());
            assert_eq!(disk.data.get_ref().len(), room);
            if fits {
                result.unwrap();
                assert_eq!(disk.data.position(), 0);
            } else {
                assert_eq!(result.unwrap_err().kind(), ErrorKind::StorageFull);
            }
        }
    }

    #[test]
    fn cancellation_stops_reservation_and_reads() {
        let cancel = CancellationToken::new();
        let mut reader = Cancellable {
            inner: io::repeat(1),
            cancel: cancel.clone(),
        };
        reader.read_exact(&mut [0; 8]).unwrap();
        cancel.cancel();
        assert!(reader.read_exact(&mut [0; 8]).is_err());
        let mut out = Cursor::new(Vec::new());
        assert!(zero_fill(&mut out, u64::MAX, &cancel).is_err());
        assert!(out.get_ref().is_empty());
    }

    #[test]
    fn index_lengths_at_group_boundaries() {
        for (len, want) in [
            (0, 0),
            (GROUP, 0),
            (GROUP + 1, 64),
            (1 << 40, (4 << 30) - 64),
        ] {
            assert_eq!(index_len(len), want);
        }
    }
}
