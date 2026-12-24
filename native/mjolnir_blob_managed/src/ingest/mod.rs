// SPDX-License-Identifier: AGPL-3.0-or-later

//! Signed managed ingest. Construct one service per managed bucket writer.

mod catalog;
mod http;
mod storage;

pub use catalog::PublicationCatalog;
pub use http::router;
pub use storage::{DurableWriter, ManagedWriter};
mod versions;
pub use versions::VersionStore;

use std::{
    any::Any,
    collections::HashMap,
    io,
    net::IpAddr,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use async_trait::async_trait;
use mjolnir_blob_door::{proof::GROUP, store::BlobStream};
use mjolnir_blob_publication::{
    Audience, BlobRoot, CurrentAuthority, NamespaceId, Nonce, PublicationName, RecordId,
    Sha256Digest, Signed, UploadIntent, UploadRequest,
};
use tokio::{sync::Mutex as AsyncMutex, time::timeout};

const NONCE_TTL: u64 = 300;
const RECEIPT_TTL: u64 = 86_400;
const MAX_OBJECT_BYTES: u64 = mjolnir_blob_door::DEFAULT_MAX_BYTES;

#[derive(Debug, thiserror::Error)]
pub enum IngestError {
    #[error("invalid ingest request")]
    Invalid,
    #[error("upload authorization failed")]
    Unauthorized,
    #[error("ingest capacity exhausted")]
    Capacity,
    #[error("upload exceeds the object limit")]
    TooLarge,
    #[error("body does not match the signed intent")]
    Body,
    #[error("receipt unavailable")]
    MissingReceipt,
    #[error("ingest timed out")]
    Timeout,
    #[error("ingest dependency unavailable")]
    Unavailable,
    #[error("durable bytes could not be confirmed")]
    Durable,
    #[error("local spool failed")]
    Spool(#[from] io::Error),
}

/// Why a signed record was not committed. Only `OutcomeUnknown` leaves the
/// result open. Sending the same bytes again is always safe.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PublishError {
    #[error("not a publication record")]
    Invalid,
    #[error("record exceeds the size limit")]
    TooLarge,
    #[error("record authorization failed")]
    Unauthorized,
    /// The signer is authorized, but the record cannot follow the current
    /// state. The code is stable and part of the HTTP contract.
    #[error("record refused: {0}")]
    Refused(&'static str),
    #[error("record does not follow the current sequence")]
    Sequence {
        current_seq: u64,
        current_id: RecordId,
    },
    #[error("publication capacity exhausted")]
    Capacity,
    #[error("publication dependency unavailable")]
    Unavailable,
    #[error("the outcome of the commit is unknown")]
    OutcomeUnknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Published {
    pub id: RecordId,
    /// False if these exact bytes were already committed.
    pub new: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Receipt {
    pub namespace: NamespaceId,
    pub name: PublicationName,
    pub intent_id: RecordId,
    pub root: BlobRoot,
    pub length: u64,
    pub sha256: Sha256Digest,
    pub expires: u64,
}

/// Only successful managed ingest constructs this token. A catalog can persist
/// its fields without exposing a public route that accepts arbitrary receipts.
pub struct VerifiedReceipt(Receipt);

impl VerifiedReceipt {
    pub fn receipt(&self) -> &Receipt {
        &self.0
    }

    pub fn into_receipt(self) -> Receipt {
        self.0
    }
}

/// Dropping the guard releases the catalog's quota reservation/reclaim fence.
pub type Admission = Box<dyn Any + Send + Sync>;

#[async_trait]
pub trait Catalog: Send + Sync {
    /// Return the latest trusted authority or fail closed on stale state.
    async fn authority(&self, namespace: NamespaceId) -> Result<CurrentAuthority, IngestError>;

    /// Reserve namespace bytes and fence reclamation for the root until drop.
    async fn admit(&self, intent: &Signed<UploadIntent>) -> Result<Admission, IngestError>;

    /// Commit before returning success. In the commit transaction, recheck
    /// live authority, intent expiry, quota and the reclaim fence. Bind the
    /// entire receipt to its intent ID and never replace an existing receipt.
    async fn commit(
        &self,
        intent: &Signed<UploadIntent>,
        receipt: VerifiedReceipt,
        admission: &Admission,
    ) -> Result<(), IngestError>;

    async fn receipt(
        &self,
        namespace: NamespaceId,
        id: RecordId,
    ) -> Result<Option<Receipt>, IngestError>;

    /// Commit one signed authority, release, head or withdrawal, given as its
    /// exact envelope. Return success only once it is durable. The commit may
    /// go on after the returned future is dropped.
    async fn publish(&self, envelope: Vec<u8>) -> Result<Published, PublishError>;
}

#[derive(Clone, Copy)]
pub struct Limits {
    pub object_bytes: u64,
    /// Combined content and outboard scratch space of active uploads.
    pub spool_bytes: u64,
    pub timeout: Duration,
}

#[derive(Clone, Copy)]
pub struct Challenge {
    pub nonce: Nonce,
    pub expires: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Purpose(Option<RecordId>);

struct Issued {
    challenge: Challenge,
    source: IpAddr,
    purpose: Purpose,
}

#[derive(Default)]
struct State {
    nonces: HashMap<Nonce, Issued>,
    uploads: HashMap<NamespaceId, usize>,
    spool_bytes: u64,
    uploads_total: usize,
}

pub struct Ingest {
    audience: Audience,
    spool_dir: PathBuf,
    limits: Limits,
    writer: Arc<dyn DurableWriter>,
    catalog: Arc<dyn Catalog>,
    clock: Arc<dyn Fn() -> u64 + Send + Sync>,
    state: Arc<Mutex<State>>,
    roots: [AsyncMutex<()>; 256],
}

impl Ingest {
    /// The caller supplies an existing, private spool directory within managed
    /// storage and shares this instance across all ingest requests.
    pub fn new(
        audience: Audience,
        spool_dir: PathBuf,
        limits: Limits,
        writer: Arc<dyn DurableWriter>,
        catalog: Arc<dyn Catalog>,
    ) -> Result<Self, IngestError> {
        if limits.object_bytes == 0
            || limits.object_bytes > MAX_OBJECT_BYTES
            || limits.spool_bytes < scratch_bytes(limits.object_bytes)
            || limits.timeout.is_zero()
        {
            return Err(IngestError::Invalid);
        }
        Ok(Self {
            audience,
            spool_dir,
            limits,
            writer,
            catalog,
            clock: Arc::new(|| {
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(u64::MAX, |time| time.as_secs())
            }),
            state: Arc::default(),
            roots: std::array::from_fn(|_| AsyncMutex::new(())),
        })
    }

    /// Overrides wall time for deterministic integration tests.
    pub fn with_clock(mut self, clock: impl Fn() -> u64 + Send + Sync + 'static) -> Self {
        self.clock = Arc::new(clock);
        self
    }

    /// Pass a trusted peer IP. A recovery challenge binds the proof to one
    /// receipt ID and can never be used for PUT.
    pub fn challenge(
        &self,
        source: IpAddr,
        receipt: Option<RecordId>,
    ) -> Result<Challenge, IngestError> {
        let source = source.to_canonical();
        let now = (self.clock)();
        let mut state = self.state.lock().unwrap();
        state
            .nonces
            .retain(|_, entry| now < entry.challenge.expires);
        if state.nonces.len() >= 1024
            || state.nonces.values().filter(|n| n.source == source).count() >= 16
        {
            return Err(IngestError::Capacity);
        }
        let mut random = [0; 32];
        getrandom::fill(&mut random).map_err(|_| IngestError::Unavailable)?;
        let nonce = Nonce::from_bytes(random);
        let challenge = Challenge {
            nonce,
            expires: now.checked_add(NONCE_TTL).ok_or(IngestError::Unavailable)?,
        };
        if state.nonces.contains_key(&nonce) {
            return Err(IngestError::Unavailable);
        }
        state.nonces.insert(
            nonce,
            Issued {
                challenge,
                source,
                purpose: Purpose(receipt),
            },
        );
        Ok(challenge)
    }

    pub async fn upload(
        &self,
        intent: &Signed<UploadIntent>,
        root: BlobRoot,
        length: u64,
        body: BlobStream,
    ) -> Result<Receipt, IngestError> {
        if length > self.limits.object_bytes {
            return Err(IngestError::TooLarge);
        }
        timeout(
            self.limits.timeout,
            self.process(intent, root, length, body),
        )
        .await
        .map_err(|_| IngestError::Timeout)?
    }

    async fn process(
        &self,
        intent: &Signed<UploadIntent>,
        root: BlobRoot,
        length: u64,
        body: BlobStream,
    ) -> Result<Receipt, IngestError> {
        let record = intent.record();
        self.authorize(intent, root, length).await?;
        let reservation = self.reserve(record.ns, scratch_bytes(length))?;
        // Fast reject unknown/replayed nonces before reserving catalog quota.
        self.check_nonce(record, Purpose(None), false)?;
        let admission = self.catalog.admit(intent).await?;
        self.authorize(intent, root, length).await?;
        self.check_nonce(record, Purpose(None), true)?;

        let (data, sha256) = storage::spool(&self.spool_dir, body, root, length).await?;
        let (data, index) = storage::index(
            self.spool_dir.clone(),
            data,
            root,
            length,
            reservation.clone(),
        )
        .await?;

        // Serialize the missing-check/write/readback sequence for the same
        // root. A bounded stripe table needs no per-root cleanup.
        let _root_guard = self.roots[root.as_bytes()[0] as usize].lock().await;
        self.authorize(intent, root, length).await?;
        self.writer
            .persist(root, length, sha256, &data, &index)
            .await?;
        let now = self.authorize(intent, root, length).await?;
        let receipt = Receipt {
            namespace: record.ns,
            name: record.name.clone(),
            intent_id: intent.id(),
            root,
            length,
            sha256,
            expires: now
                .checked_add(RECEIPT_TTL)
                .ok_or(IngestError::Unavailable)?,
        };
        self.catalog
            .commit(intent, VerifiedReceipt(receipt.clone()), &admission)
            .await?;
        Ok(receipt)
    }

    pub async fn recover(
        &self,
        id: RecordId,
        proof: &Signed<UploadIntent>,
    ) -> Result<Receipt, IngestError> {
        timeout(self.limits.timeout, self.recover_inner(id, proof))
            .await
            .map_err(|_| IngestError::Timeout)?
    }

    async fn recover_inner(
        &self,
        id: RecordId,
        proof: &Signed<UploadIntent>,
    ) -> Result<Receipt, IngestError> {
        let record = proof.record();
        self.authorize(proof, record.root, record.length).await?;
        self.check_nonce(record, Purpose(Some(id)), true)?;
        let receipt = self.catalog.receipt(record.ns, id).await?;
        let now = self.authorize(proof, record.root, record.length).await?;
        receipt
            .filter(|r| {
                r.intent_id == id
                    && r.namespace == record.ns
                    && r.name == record.name
                    && r.root == record.root
                    && r.length == record.length
                    && now < r.expires
            })
            .ok_or(IngestError::MissingReceipt)
    }

    /// Commit one signed record. The signature is the only credential: a record
    /// names no audience and spends no nonce, and repeating it changes nothing.
    pub async fn publish(&self, envelope: Vec<u8>) -> Result<Published, PublishError> {
        timeout(self.limits.timeout, self.catalog.publish(envelope))
            .await
            .map_err(|_| PublishError::OutcomeUnknown)?
    }

    async fn authorize(
        &self,
        intent: &Signed<UploadIntent>,
        root: BlobRoot,
        length: u64,
    ) -> Result<u64, IngestError> {
        let current = self.catalog.authority(intent.record().ns).await?;
        let now = (self.clock)();
        let permit = current
            .authorize_upload(
                intent,
                &UploadRequest {
                    audience: &self.audience,
                    root,
                    length,
                },
                now,
            )
            .map_err(|_| IngestError::Unauthorized)?;
        if intent.record().expires > permit.valid_until {
            return Err(IngestError::Unauthorized);
        }
        Ok(now)
    }

    fn check_nonce(
        &self,
        record: &UploadIntent,
        purpose: Purpose,
        spend: bool,
    ) -> Result<(), IngestError> {
        let mut state = self.state.lock().unwrap();
        let now = (self.clock)();
        let valid = state.nonces.get(&record.nonce).is_some_and(|n| {
            n.purpose == purpose && now < record.expires && record.expires <= n.challenge.expires
        });
        if !valid {
            return Err(IngestError::Unauthorized);
        }
        if spend {
            state.nonces.remove(&record.nonce);
        }
        Ok(())
    }

    fn reserve(&self, ns: NamespaceId, bytes: u64) -> Result<Arc<Reservation>, IngestError> {
        let mut state = self.state.lock().unwrap();
        if state.uploads_total >= 4
            || state.uploads.get(&ns).copied().unwrap_or(0) >= 2
            || bytes > self.limits.spool_bytes - state.spool_bytes
        {
            return Err(IngestError::Capacity);
        }
        state.uploads_total += 1;
        *state.uploads.entry(ns).or_default() += 1;
        state.spool_bytes += bytes;
        Ok(Arc::new(Reservation {
            state: self.state.clone(),
            ns,
            bytes,
        }))
    }
}

fn index_bytes(length: u64) -> u64 {
    length.div_ceil(GROUP).saturating_sub(1) * 64
}

fn scratch_bytes(length: u64) -> u64 {
    length + index_bytes(length)
}

struct Reservation {
    state: Arc<Mutex<State>>,
    ns: NamespaceId,
    bytes: u64,
}

impl Drop for Reservation {
    fn drop(&mut self) {
        let mut state = self.state.lock().unwrap();
        state.uploads_total -= 1;
        state.spool_bytes -= self.bytes;
        let count = state.uploads.get_mut(&self.ns).unwrap();
        *count -= 1;
        if *count == 0 {
            state.uploads.remove(&self.ns);
        }
    }
}
