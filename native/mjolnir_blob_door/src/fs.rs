use std::path::{Component, Path, PathBuf};

use async_trait::async_trait;
use futures_util::StreamExt;
use tokio_util::io::ReaderStream;

use crate::store::{BlobStream, CanonicalStore, StoreError};

/// Durable stand-in for B2. Objects live as files under `root`, keyed by
/// the same `blob/b3/…` paths the S3 backend uses. For local development.
pub struct FsStore {
    root: PathBuf,
}

impl FsStore {
    pub async fn open(root: impl Into<PathBuf>) -> Result<Self, StoreError> {
        let root = root.into();
        tokio::fs::create_dir_all(&root)
            .await
            .map_err(|e| StoreError::Backend(format!("create {}: {e}", root.display())))?;
        let root = tokio::fs::canonicalize(&root)
            .await
            .map_err(|e| StoreError::Backend(e.to_string()))?;
        Ok(Self { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn path_for(&self, key: &str) -> Result<PathBuf, StoreError> {
        let mut out = self.root.clone();
        if key.is_empty() || key.starts_with('/') || key.contains('\0') {
            return Err(StoreError::Backend(format!("refused key {key}")));
        }
        for part in Path::new(key).components() {
            match part {
                Component::Normal(name) if name != "." && name != ".." => out.push(name),
                _ => return Err(StoreError::Backend(format!("refused key {key}"))),
            }
        }
        Ok(out)
    }
}

#[async_trait]
impl CanonicalStore for FsStore {
    async fn get(&self, key: &str) -> Result<Vec<u8>, StoreError> {
        let (len, mut stream) = self.get_stream(key).await?;
        let mut out = Vec::with_capacity(len.min(64 * 1024 * 1024) as usize);
        while let Some(chunk) = stream.next().await {
            let bytes = chunk.map_err(|e| StoreError::Backend(e.to_string()))?;
            out.extend_from_slice(&bytes);
        }
        Ok(out)
    }

    async fn get_stream(&self, key: &str) -> Result<(u64, BlobStream), StoreError> {
        let path = self.path_for(key)?;
        let file = tokio::fs::File::open(&path).await.map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                StoreError::NotFound
            } else {
                StoreError::Backend(e.to_string())
            }
        })?;
        let len = file
            .metadata()
            .await
            .map_err(|e| StoreError::Backend(e.to_string()))?
            .len();
        Ok((len, Box::pin(ReaderStream::new(file))))
    }

    async fn head(&self, key: &str) -> Result<u64, StoreError> {
        let path = self.path_for(key)?;
        match tokio::fs::metadata(&path).await {
            Ok(meta) if meta.is_file() => Ok(meta.len()),
            Ok(_) => Err(StoreError::Backend(format!(
                "{} is not a file",
                path.display()
            ))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(StoreError::NotFound),
            Err(e) => Err(StoreError::Backend(e.to_string())),
        }
    }

    async fn put(&self, key: &str, bytes: Vec<u8>) -> Result<(), StoreError> {
        let tmp = self.incoming_file().await?;
        tokio::fs::write(&tmp, &bytes)
            .await
            .map_err(|e| StoreError::Backend(e.to_string()))?;
        self.finish(key, &tmp).await
    }

    async fn put_path(&self, key: &str, path: &Path) -> Result<(), StoreError> {
        let tmp = self.incoming_file().await?;
        tokio::fs::copy(path, &tmp)
            .await
            .map_err(|e| StoreError::Backend(e.to_string()))?;
        self.finish(key, &tmp).await
    }
}

impl FsStore {
    async fn incoming_file(&self) -> Result<PathBuf, StoreError> {
        let incoming = self.root.join(".incoming");
        tokio::fs::create_dir_all(&incoming)
            .await
            .map_err(|e| StoreError::Backend(e.to_string()))?;
        let tmp = incoming.join(format!(
            "{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        Ok(tmp)
    }

    async fn finish(&self, key: &str, tmp: &Path) -> Result<(), StoreError> {
        let dest = self.path_for(key)?;
        if let Some(parent) = dest.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| StoreError::Backend(e.to_string()))?;
        }
        tokio::fs::rename(tmp, &dest)
            .await
            .map_err(|e| StoreError::Backend(e.to_string()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn round_trip_and_rejects_escape() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::open(dir.path()).await.unwrap();
        let key = "blob/b3/abc";
        store.put(key, b"hello".to_vec()).await.unwrap();
        assert_eq!(store.head(key).await.unwrap(), 5);
        assert_eq!(store.get(key).await.unwrap(), b"hello");
        assert!(matches!(
            store.put("../outside", b"no".to_vec()).await,
            Err(StoreError::Backend(_))
        ));
        assert!(matches!(
            store.head("missing").await,
            Err(StoreError::NotFound)
        ));
    }
}
