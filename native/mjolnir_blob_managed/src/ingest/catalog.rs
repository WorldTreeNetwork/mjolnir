// SPDX-License-Identifier: AGPL-3.0-or-later

//! Connects ingest to the durable publication catalogs, one per namespace.
//!
//! Every catalog call can wait for a lock or a disk flush, and a record commit
//! waits for the journal store, so all of them run on blocking threads. Such a
//! call goes on after its request is cancelled. It therefore owns everything
//! that must outlive it, in particular the upload's admission.

use std::{collections::HashMap, sync::Arc};

use async_trait::async_trait;
use mjolnir_blob_catalog::{
    Admission as Hold, Catalog as Durable, Error, Outcome, ProofReady, ReceiptEvidence, Refusal,
};
use mjolnir_blob_publication::{
    AnySigned, CurrentAuthority, EnvelopeError, NamespaceId, RecordId, Signed, UploadIntent,
    VerifyError,
};
use tokio::{sync::Semaphore, task::spawn_blocking};

use super::{Admission, Catalog, IngestError, PublishError, Published, Receipt, VerifiedReceipt};

/// Record commits of one namespace that may wait at once. Commits run one at a
/// time, so a stalled store must not collect blocking threads without limit.
const MAX_COMMITS: usize = 4;

#[path = "catalog_read.rs"]
mod catalog_read;

#[derive(Clone)]
struct Namespace {
    catalog: Arc<Durable>,
    commits: Arc<Semaphore>,
    reads: Arc<Semaphore>,
}

/// The accepted namespaces. Any other namespace is unauthorized.
pub struct PublicationCatalog(HashMap<NamespaceId, Namespace>);

impl PublicationCatalog {
    /// Each catalog answers 503 until its owner has run `reconcile` on it.
    /// Fails if two catalogs hold the same namespace.
    pub fn new(catalogs: impl IntoIterator<Item = Arc<Durable>>) -> Result<Self, IngestError> {
        let mut namespaces = HashMap::new();
        for catalog in catalogs {
            let entry = Namespace {
                catalog: catalog.clone(),
                commits: Arc::new(Semaphore::new(MAX_COMMITS)),
                reads: Arc::new(Semaphore::new(32)),
            };
            if namespaces.insert(catalog.namespace(), entry).is_some() {
                return Err(IngestError::Invalid);
            }
        }
        Ok(Self(namespaces))
    }

    async fn call<T: Send + 'static>(
        &self,
        namespace: NamespaceId,
        call: impl FnOnce(&Durable) -> Result<T, Error> + Send + 'static,
    ) -> Result<T, IngestError> {
        let entry = self.0.get(&namespace).ok_or(IngestError::Unauthorized)?;
        let catalog = entry.catalog.clone();
        spawn_blocking(move || call(&catalog))
            .await
            .map_err(|_| IngestError::Unavailable)?
            .map_err(upload_error)
    }
}

#[async_trait]
impl Catalog for PublicationCatalog {
    async fn authority(&self, namespace: NamespaceId) -> Result<CurrentAuthority, IngestError> {
        self.call(namespace, Durable::authority).await
    }

    async fn admit(&self, intent: &Signed<UploadIntent>) -> Result<Admission, IngestError> {
        let intent = intent.clone();
        let hold = self
            .call(intent.record().ns, move |catalog| catalog.admit(&intent))
            .await?;
        // Shared, so that `commit` can keep it past a cancelled request.
        Ok(Box::new(Arc::new(hold)))
    }

    async fn commit(
        &self,
        intent: &Signed<UploadIntent>,
        receipt: VerifiedReceipt,
        admission: &Admission,
    ) -> Result<(), IngestError> {
        let hold = admission
            .downcast_ref::<Arc<Hold>>()
            .ok_or(IngestError::Unauthorized)?
            .clone();
        let evidence = evidence(intent, receipt)?;
        let intent = intent.clone();
        self.call(intent.record().ns, move |catalog| {
            catalog.record_receipt(&intent, &evidence, &hold)
        })
        .await?;
        Ok(())
    }

    async fn receipt(
        &self,
        namespace: NamespaceId,
        id: RecordId,
    ) -> Result<Option<Receipt>, IngestError> {
        let found = self
            .call(namespace, move |catalog| catalog.receipt(id))
            .await?;
        Ok(found.map(|found| Receipt {
            namespace: found.namespace,
            name: found.name,
            intent_id: found.intent_id,
            root: found.root,
            length: found.length,
            sha256: found.sha256,
            expires: found.expires,
        }))
    }

    async fn publish(&self, envelope: Vec<u8>) -> Result<Published, PublishError> {
        let namespace = match AnySigned::open(&envelope).map_err(envelope_error)? {
            AnySigned::Authority(signed) => signed.record().ns,
            AnySigned::Release(signed) => signed.record().ns,
            AnySigned::Head(signed) => signed.record().ns,
            AnySigned::Withdrawal(signed) => signed.record().ns,
            AnySigned::Upload(_) => return Err(PublishError::Invalid),
        };
        let Namespace {
            catalog, commits, ..
        } = self
            .0
            .get(&namespace)
            .cloned()
            .ok_or(PublishError::Unauthorized)?;
        let permit = commits
            .try_acquire_owned()
            .map_err(|_| PublishError::Capacity)?;
        let commit = spawn_blocking(move || {
            let _permit = permit;
            catalog.commit(&envelope)
        })
        .await
        .map_err(|_| PublishError::OutcomeUnknown)?
        .map_err(publish_error)?;
        Ok(Published {
            id: commit.id,
            new: commit.outcome == Outcome::New,
        })
    }
}

/// The catalog compares the evidence with the intent, but evidence carries no
/// intent ID. Check here that the receipt belongs to this very intent.
fn evidence(
    intent: &Signed<UploadIntent>,
    receipt: VerifiedReceipt,
) -> Result<ReceiptEvidence, IngestError> {
    let receipt = receipt.into_receipt();
    let record = intent.record();
    if receipt.intent_id != intent.id()
        || receipt.namespace != record.ns
        || receipt.name != record.name
        || receipt.root != record.root
        || receipt.length != record.length
    {
        return Err(IngestError::Unauthorized);
    }
    Ok(ReceiptEvidence {
        issuer: intent.signer(),
        namespace: receipt.namespace,
        name: receipt.name,
        root: receipt.root,
        length: receipt.length,
        sha256: receipt.sha256,
        expires: receipt.expires,
        // `VerifiedReceipt` exists only after ingest streamed the object and
        // its index back from the managed bucket and compared both.
        proof: ProofReady::confirmed(receipt.root, receipt.length),
    })
}

fn upload_error(error: Error) -> IngestError {
    match error {
        Error::Refused(Refusal::ByteQuota) => IngestError::Capacity,
        Error::Refused(Refusal::TooLarge) => IngestError::TooLarge,
        // These mean that ingest and the catalog disagree, for example on the
        // time. The client did nothing wrong.
        Error::Refused(Refusal::EvidenceMismatch | Refusal::ReceiptLifetime) => {
            IngestError::Unavailable
        }
        Error::Refused(_) => IngestError::Unauthorized,
        _ => IngestError::Unavailable,
    }
}

fn envelope_error(error: EnvelopeError) -> PublishError {
    match error {
        EnvelopeError::TooLarge => PublishError::TooLarge,
        EnvelopeError::BadSignature | EnvelopeError::NotOwner => PublishError::Unauthorized,
        _ => PublishError::Invalid,
    }
}

fn publish_error(error: Error) -> PublishError {
    let refusal = match error {
        Error::Refused(refusal) => refusal,
        Error::OutcomeUnknown => return PublishError::OutcomeUnknown,
        _ => return PublishError::Unavailable,
    };
    match refusal {
        Refusal::Envelope(error) => envelope_error(error),
        Refusal::NotARecord => PublishError::Invalid,
        Refusal::Verify(error) => match error {
            VerifyError::SequenceConflict {
                current_seq,
                current_id,
            } => PublishError::Sequence {
                current_seq,
                current_id,
            },
            VerifyError::NotFirst => PublishError::Refused("not-first"),
            VerifyError::WrongPredecessor => PublishError::Refused("wrong-predecessor"),
            VerifyError::ReplacementSignature => PublishError::Refused("replacement-signature"),
            VerifyError::Expired
            | VerifyError::IssuedInFuture
            | VerifyError::LifetimeTooLong
            | VerifyError::RetentionTooLong
            | VerifyError::OutlivesAuthority
            | VerifyError::OutlivesDelegate => PublishError::Refused("validity"),
            // Which right is missing is not the caller's business.
            _ => PublishError::Unauthorized,
        },
        Refusal::UnknownRelease => PublishError::Refused("unknown-release"),
        Refusal::Withdrawn => PublishError::Refused("withdrawn"),
        Refusal::NotLive => PublishError::Refused("not-live"),
        Refusal::RetentionElapsed => PublishError::Refused("validity"),
        Refusal::Restricted => PublishError::Refused("restricted"),
        Refusal::NoReceipt => PublishError::Refused("no-receipt"),
        Refusal::EvidenceMismatch => PublishError::Refused("evidence-mismatch"),
        Refusal::ByteQuota | Refusal::ReleaseQuota | Refusal::NameQuota => PublishError::Capacity,
        _ => PublishError::Unauthorized,
    }
}

#[cfg(test)]
mod tests {
    use std::{
        sync::atomic::{AtomicBool, Ordering},
        time::Duration,
    };

    use mjolnir_blob_catalog::{local::LocalStore, Config, Limits};
    use mjolnir_blob_publication::{
        Authority, BlobRoot, Nonce, Policy, PublicKey, Sha256Digest, Signer, SoftwareSigner,
    };

    use super::*;

    const NOW: u64 = 1_800_000_000;

    struct Fixture {
        catalog: Arc<PublicationCatalog>,
        owner: SoftwareSigner,
        /// While set, the catalog's clock blocks its caller.
        stalled: Arc<AtomicBool>,
        waiting: Arc<AtomicBool>,
        _dir: tempfile::TempDir,
    }

    async fn fixture() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("state")).unwrap();
        let owner = SoftwareSigner::from_ed25519_seed([1; 32]);
        let public = PublicKey::from_identikey(&owner.classical_public_key()).unwrap();
        let stalled = Arc::new(AtomicBool::new(false));
        let waiting = Arc::new(AtomicBool::new(false));
        let clock = {
            let (stalled, waiting) = (stalled.clone(), waiting.clone());
            move || {
                while stalled.load(Ordering::SeqCst) {
                    waiting.store(true, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(1));
                }
                NOW
            }
        };
        let durable = Durable::open(Config {
            state_dir: dir.path().join("state"),
            namespace: public.namespace(),
            policy: Policy::default(),
            history_policy: Policy::default(),
            limits: Limits::with_bytes(1000),
            store: Arc::new(LocalStore::open(dir.path().join("bucket")).unwrap()),
            clock: Arc::new(clock),
            on_step: None,
        })
        .unwrap();
        durable.reconcile().unwrap();
        let catalog = Arc::new(PublicationCatalog::new([Arc::new(durable)]).unwrap());
        let authority = Authority::first(&public, NOW, NOW + 172_800, vec![]);
        let authority = Signed::sign(&authority, &owner).unwrap();
        catalog.publish(authority.envelope().into()).await.unwrap();
        Fixture {
            catalog,
            owner,
            stalled,
            waiting,
            _dir: dir,
        }
    }

    impl Fixture {
        fn intent(&self, nonce: u8) -> Signed<UploadIntent> {
            let public = PublicKey::from_identikey(&self.owner.classical_public_key()).unwrap();
            let record = UploadIntent {
                ns: public.namespace(),
                name: "image".parse().unwrap(),
                aud: "https://ingest.example".parse().unwrap(),
                nonce: Nonce::from_bytes([nonce; 32]),
                root: BlobRoot::from_bytes([7; 32]),
                length: 10,
                expires: NOW + 300,
            };
            Signed::sign(&record, &self.owner).unwrap()
        }
    }

    fn receipt(intent: &Signed<UploadIntent>) -> Receipt {
        let record = intent.record();
        Receipt {
            namespace: record.ns,
            name: record.name.clone(),
            intent_id: intent.id(),
            root: record.root,
            length: record.length,
            sha256: Sha256Digest::from_bytes([8; 32]),
            expires: NOW + 86_400,
        }
    }

    #[tokio::test]
    async fn a_receipt_is_stored_only_for_its_own_intent_and_admission() {
        let f = fixture().await;
        let (a, b) = (f.intent(1), f.intent(2));
        let (hold_a, hold_b) = (
            f.catalog.admit(&a).await.unwrap(),
            f.catalog.admit(&b).await.unwrap(),
        );
        assert!(matches!(
            f.catalog.admit(&a).await,
            Err(IngestError::Unauthorized)
        ));

        let changed = |change: fn(&mut Receipt)| {
            let mut receipt = receipt(&a);
            change(&mut receipt);
            receipt
        };
        let foreign: Admission = Box::new(());
        for (receipt, hold) in [
            // Same scope and object as `a`, but another intent.
            (receipt(&b), &hold_a),
            (
                changed(|r| r.namespace = NamespaceId::from_bytes([0; 32])),
                &hold_a,
            ),
            (changed(|r| r.name = "tools".parse().unwrap()), &hold_a),
            (changed(|r| r.root = BlobRoot::from_bytes([0; 32])), &hold_a),
            (changed(|r| r.length += 1), &hold_a),
            (receipt(&a), &hold_b),
            (receipt(&a), &foreign),
        ] {
            let result = f.catalog.commit(&a, VerifiedReceipt(receipt), hold).await;
            assert!(matches!(result, Err(IngestError::Unauthorized)));
        }
        let ns = a.record().ns;
        assert_eq!(f.catalog.receipt(ns, a.id()).await.unwrap(), None);

        let good = receipt(&a);
        f.catalog
            .commit(&a, VerifiedReceipt(good.clone()), &hold_a)
            .await
            .unwrap();
        assert_eq!(f.catalog.receipt(ns, a.id()).await.unwrap(), Some(good));
        drop(hold_a);
        assert!(matches!(
            f.catalog.admit(&a).await,
            Err(IngestError::Unauthorized)
        ));
    }

    #[tokio::test]
    async fn a_cancelled_request_keeps_its_admission_until_the_commit_ends() {
        let f = fixture().await;
        let intent = f.intent(1);
        let hold = f.catalog.admit(&intent).await.unwrap();
        let weak = Arc::downgrade(hold.downcast_ref::<Arc<Hold>>().unwrap());

        f.stalled.store(true, Ordering::SeqCst);
        let request = tokio::spawn({
            let (catalog, intent) = (f.catalog.clone(), intent.clone());
            async move {
                let receipt = VerifiedReceipt(receipt(&intent));
                catalog.commit(&intent, receipt, &hold).await
            }
        });
        while !f.waiting.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        request.abort();
        assert!(request.await.unwrap_err().is_cancelled());
        assert!(weak.upgrade().is_some());

        f.stalled.store(false, Ordering::SeqCst);
        while weak.strong_count() > 0 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        // The lost answer can be recovered.
        let found = f.catalog.receipt(intent.record().ns, intent.id()).await;
        assert_eq!(found.unwrap(), Some(receipt(&intent)));
    }
}
