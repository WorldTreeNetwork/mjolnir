// SPDX-License-Identifier: AGPL-3.0-or-later
//! Only a sequencer entry makes an upload addressable. Never fetch "latest".
use super::{index_bytes, storage::verify_durable, DurableWriter, IngestError, ManagedWriter};
use async_trait::async_trait;
use aws_sdk_s3::{
    primitives::{ByteStream, Length},
    Client,
};
use mjolnir_blob_catalog::{Created, JournalStore, Sequencer};
use mjolnir_blob_door::{
    proof::index_key,
    s3::{S3Canonical, MULTIPART_THRESHOLD},
    store::{object_key, RangeSource, S3RangeReader},
    BlobStream, StoreError,
};
use mjolnir_blob_publication::{BlobRoot, Sha256Digest};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    ops::Range,
    sync::{Arc, Mutex},
};
use tokio::task::spawn_blocking;
use tokio_util::io::ReaderStream;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pair {
    attempt: [u8; 16],
    len: u64,
    data: String,
    index: Option<String>,
}

fn valid(v: &str) -> bool {
    !v.is_empty() && v != "null" && v.len() <= 1024 && v.bytes().all(|b| b.is_ascii_graphic())
}

impl Pair {
    fn key(&self, index: bool) -> String {
        format!(
            "managed/uploads/v1/{:032x}/{}",
            u128::from_be_bytes(self.attempt),
            if index { "index" } else { "data" }
        )
    }
    fn version(&self, index: bool) -> Option<&str> {
        if index {
            self.index.as_deref()
        } else {
            Some(&self.data)
        }
    }
    fn check(&self, len: u64) -> bool {
        self.len == len
            && valid(&self.data)
            && match &self.index {
                Some(v) => index_bytes(len) > 0 && valid(v),
                None => index_bytes(len) == 0,
            }
    }
}

pub struct VersionStore {
    client: Client,
    bucket: String,
    ranges: S3RangeReader,
    journal: Arc<Sequencer>,
}

impl VersionStore {
    pub fn new(client: Client, bucket: String, journal: Arc<Sequencer>) -> Self {
        Self {
            ranges: S3RangeReader::new(client.clone(), bucket.clone()),
            client,
            bucket,
            journal,
        }
    }
    fn name(&self, root: BlobRoot) -> String {
        format!(
            "publication/v1/{}/storage-v1/{root}",
            self.journal.namespace()
        )
    }
    async fn lookup(&self, root: BlobRoot, len: u64) -> Result<Option<Pair>, IngestError> {
        let key = self.name(root);
        let j = self.journal.clone();
        let raw = spawn_blocking(move || j.read(&key, 4096))
            .await
            .map_err(|_| IngestError::Unavailable)?
            .map_err(|_| IngestError::Unavailable)?;
        raw.map(|bytes| {
            serde_json::from_slice::<Pair>(&bytes)
                .ok()
                .filter(|p| p.check(len))
                .ok_or(IngestError::Durable)
        })
        .transpose()
    }

    async fn span(
        &self,
        root: &[u8; 32],
        len: u64,
        range: Range<u64>,
        index: bool,
        limit: u64,
    ) -> Result<BlobStream, StoreError> {
        let pair = self
            .lookup(BlobRoot::from_bytes(*root), len)
            .await
            .map_err(|_| StoreError::Backend("storage journal unavailable".into()))?
            .ok_or(StoreError::NotFound)?;
        let version = pair.version(index).ok_or(StoreError::NotFound)?;
        self.ranges
            .read_version_span(
                pair.key(index),
                Some(version),
                if index { index_bytes(len) } else { len },
                range,
                limit,
            )
            .await
    }
}

#[async_trait]
impl RangeSource for VersionStore {
    async fn read_blob(
        &self,
        r: &[u8; 32],
        n: u64,
        a: Range<u64>,
    ) -> Result<BlobStream, StoreError> {
        self.span(r, n, a, false, 16 << 20).await
    }
    async fn read_raw(
        &self,
        r: &[u8; 32],
        n: u64,
        a: Range<u64>,
    ) -> Result<BlobStream, StoreError> {
        self.span(r, n, a, false, n).await
    }
    async fn read_index(
        &self,
        r: &[u8; 32],
        n: u64,
        a: Range<u64>,
    ) -> Result<BlobStream, StoreError> {
        self.span(r, n, a, true, 256 << 10).await
    }
}

struct Attempt<'a> {
    store: &'a VersionStore,
    root: BlobRoot,
    pair: Mutex<Pair>,
    new: bool,
}

impl Attempt<'_> {
    fn index(&self, key: &str) -> Result<bool, IngestError> {
        if key == object_key(&self.root.to_string()) {
            Ok(false)
        } else if key == index_key(self.root.as_bytes()) {
            Ok(true)
        } else {
            Err(IngestError::Invalid)
        }
    }
    fn pair(&self) -> Result<Pair, IngestError> {
        self.pair
            .lock()
            .map(|p| p.clone())
            .map_err(|_| IngestError::Unavailable)
    }
}

#[async_trait]
impl ManagedWriter for Attempt<'_> {
    async fn read(&self, key: &str) -> Result<Option<(u64, BlobStream)>, IngestError> {
        let index = self.index(key)?;
        let pair = self.pair()?;
        let Some(version) = pair.version(index).filter(|v| valid(v)) else {
            return if self.new {
                Ok(None)
            } else {
                Err(IngestError::Durable)
            };
        };
        let out = self
            .store
            .client
            .get_object()
            .bucket(&self.store.bucket)
            .key(pair.key(index))
            .version_id(version)
            .send()
            .await
            .map_err(|_| IngestError::Unavailable)?;
        if out.version_id() != Some(version) {
            return Err(IngestError::Durable);
        }
        let len = out
            .content_length()
            .and_then(|n| n.try_into().ok())
            .ok_or(IngestError::Durable)?;
        Ok(Some((
            len,
            Box::pin(ReaderStream::with_capacity(
                out.body.into_async_read(),
                65536,
            )),
        )))
    }
    async fn write(&self, key: &str, file: tokio::fs::File, len: u64) -> Result<(), IngestError> {
        let index = self.index(key)?;
        let pair = self.pair()?;
        if !self.new || pair.version(index).is_some_and(|v| !v.is_empty()) {
            return Err(IngestError::Durable);
        }
        let physical = pair.key(index);
        let version = if len > MULTIPART_THRESHOLD {
            S3Canonical::put_versioned_spool(
                self.store.client.clone(),
                self.store.bucket.clone(),
                &physical,
                file,
                len,
            )
            .await
            .map_err(|_| IngestError::Unavailable)?
        } else {
            let body = ByteStream::read_from()
                .file(file)
                .length(Length::Exact(len))
                .buffer_size(65536)
                .build()
                .await
                .map_err(|_| IngestError::Unavailable)?;
            self.store
                .client
                .put_object()
                .bucket(&self.store.bucket)
                .key(physical)
                .content_length(len as i64)
                .body(body)
                .send()
                .await
                .map_err(|_| IngestError::Unavailable)?
                .version_id()
                .ok_or(IngestError::Durable)?
                .to_owned()
        };
        if !valid(&version) {
            return Err(IngestError::Durable);
        }
        let mut p = self.pair.lock().map_err(|_| IngestError::Unavailable)?;
        if index {
            p.index = Some(version)
        } else {
            p.data = version
        }
        Ok(())
    }
}

#[async_trait]
impl DurableWriter for VersionStore {
    async fn persist(
        &self,
        root: BlobRoot,
        len: u64,
        sha: Sha256Digest,
        data: &File,
        index: &File,
    ) -> Result<(), IngestError> {
        let j = self.journal.clone();
        let epoch = spawn_blocking(move || j.frontier())
            .await
            .map_err(|_| IngestError::Unavailable)?
            .map_err(|_| IngestError::Unavailable)?
            .epoch;
        let existing = self.lookup(root, len).await?;
        let new = existing.is_none();
        let pair = match existing {
            Some(pair) => pair,
            None => {
                let mut attempt = [0; 16];
                getrandom::fill(&mut attempt).map_err(|_| IngestError::Unavailable)?;
                Pair {
                    attempt,
                    len,
                    data: String::new(),
                    index: None,
                }
            }
        };
        let upload = Attempt {
            store: self,
            root,
            pair: Mutex::new(pair),
            new,
        };
        verify_durable(&upload, root, len, sha, data, index).await?;
        if new {
            let pair = upload.pair()?;
            if !pair.check(len) {
                return Err(IngestError::Durable);
            }
            let bytes = serde_json::to_vec(&pair).map_err(|_| IngestError::Durable)?;
            let key = self.name(root);
            let j = self.journal.clone();
            // A competing pair must be reverified on a new authenticated request.
            if !matches!(
                spawn_blocking(move || j.create(epoch, &key, &bytes)).await,
                Ok(Ok(Created::New))
            ) {
                return Err(IngestError::Unavailable);
            }
        }
        Ok(())
    }
}
