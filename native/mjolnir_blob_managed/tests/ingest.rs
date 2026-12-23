// SPDX-License-Identifier: AGPL-3.0-or-later

use std::{
    collections::{BTreeMap, BTreeSet},
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use async_trait::async_trait;
use axum::{
    body::{to_bytes, Body, Bytes},
    extract::ConnectInfo,
    http::{Request, StatusCode},
};
use futures_util::stream;
use mjolnir_blob_door::{
    proof::{index_key, GROUP},
    store::{object_key, BlobStream},
};
use mjolnir_blob_managed::ingest::{
    router, Admission, Catalog, Ingest, IngestError, Limits, ManagedWriter, PublishError,
    Published, Receipt, VerifiedReceipt,
};
use mjolnir_blob_publication::*;
use sha2::{Digest, Sha256};
use tokio::io::AsyncReadExt;
use tower::ServiceExt;

const NOW: u64 = 1_800_000_000;
const PEER: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

#[derive(Default)]
struct Writer {
    objects: Mutex<BTreeMap<String, Vec<u8>>>,
    writes: AtomicUsize,
    fail_index: AtomicBool,
}

#[async_trait]
impl ManagedWriter for Writer {
    async fn read(&self, key: &str) -> Result<Option<(u64, BlobStream)>, IngestError> {
        Ok(self
            .objects
            .lock()
            .unwrap()
            .get(key)
            .map(|bytes| (bytes.len() as u64, chunks(bytes))))
    }

    async fn write(
        &self,
        key: &str,
        mut file: tokio::fs::File,
        length: u64,
    ) -> Result<(), IngestError> {
        if key.ends_with(".obao") && self.fail_index.load(Ordering::Relaxed) {
            return Err(IngestError::Unavailable);
        }
        let mut data = Vec::new();
        file.read_to_end(&mut data).await?;
        assert_eq!(data.len() as u64, length);
        assert!(self
            .objects
            .lock()
            .unwrap()
            .insert(key.into(), data)
            .is_none());
        self.writes.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
}

struct TestCatalog {
    authorities: Mutex<BTreeMap<NamespaceId, CurrentAuthority>>,
    receipts: Mutex<BTreeMap<RecordId, Receipt>>,
}

#[async_trait]
impl Catalog for TestCatalog {
    async fn authority(&self, ns: NamespaceId) -> Result<CurrentAuthority, IngestError> {
        self.authorities
            .lock()
            .unwrap()
            .get(&ns)
            .cloned()
            .ok_or(IngestError::Unauthorized)
    }

    async fn admit(&self, _: &Signed<UploadIntent>) -> Result<Admission, IngestError> {
        Ok(Box::new(()))
    }

    async fn commit(
        &self,
        intent: &Signed<UploadIntent>,
        receipt: VerifiedReceipt,
        _: &Admission,
    ) -> Result<(), IngestError> {
        let receipt = receipt.into_receipt();
        assert_eq!(receipt.intent_id, intent.id());
        assert!(self
            .receipts
            .lock()
            .unwrap()
            .insert(intent.id(), receipt)
            .is_none());
        Ok(())
    }

    async fn receipt(&self, _: NamespaceId, id: RecordId) -> Result<Option<Receipt>, IngestError> {
        Ok(self.receipts.lock().unwrap().get(&id).cloned())
    }

    async fn publish(&self, _: Vec<u8>) -> Result<Published, PublishError> {
        unreachable!("these tests publish no records")
    }
}

struct Fixture {
    ingest: Arc<Ingest>,
    writer: Arc<Writer>,
    catalog: Arc<TestCatalog>,
    clock: Arc<AtomicU64>,
    owner: SoftwareSigner,
    delegate: SoftwareSigner,
    audience: Audience,
    ns: NamespaceId,
    dir: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let owner = SoftwareSigner::from_ed25519_seed([1; 32]);
        let delegate = SoftwareSigner::from_ed25519_seed([2; 32]);
        let public = PublicKey::from_identikey(&owner.classical_public_key()).unwrap();
        let ns = public.namespace();
        let current = Authority::first(
            &public,
            NOW - 1,
            NOW + 172_800,
            vec![Delegate {
                key: PublicKey::from_identikey(&delegate.classical_public_key()).unwrap(),
                names: BTreeSet::from(["image-a".parse().unwrap()]),
                ops: BTreeSet::from([Operation::Upload]),
                nbf: NOW - 1,
                exp: NOW + 172_800,
            }],
        );
        let current = Verifier::new(ns, Policy::default())
            .authority(Signed::sign(&current, &owner).unwrap(), NOW)
            .unwrap();
        let catalog = Arc::new(TestCatalog {
            authorities: Mutex::new(BTreeMap::from([(ns, current)])),
            receipts: Mutex::default(),
        });
        let writer = Arc::new(Writer::default());
        let dir = tempfile::tempdir().unwrap();
        let clock = Arc::new(AtomicU64::new(NOW));
        let audience: Audience = "https://ingest.example/v1".parse().unwrap();
        let object_bytes = 4 * GROUP;
        let ingest = Ingest::new(
            audience.clone(),
            dir.path().into(),
            Limits {
                object_bytes,
                spool_bytes: 4 * (object_bytes + 192),
                timeout: Duration::from_secs(10),
            },
            writer.clone(),
            catalog.clone(),
        )
        .unwrap()
        .with_clock({
            let clock = clock.clone();
            move || clock.load(Ordering::Relaxed)
        });
        Self {
            ingest: Arc::new(ingest),
            writer,
            catalog,
            clock,
            owner,
            delegate,
            audience,
            ns,
            dir,
        }
    }

    fn record(&self, bytes: &[u8], name: &str, receipt: Option<RecordId>) -> UploadIntent {
        let challenge = self.ingest.challenge(PEER, receipt).unwrap();
        UploadIntent {
            ns: self.ns,
            name: name.parse().unwrap(),
            aud: self.audience.clone(),
            nonce: challenge.nonce,
            root: BlobRoot::from_bytes(*blake3::hash(bytes).as_bytes()),
            length: bytes.len() as u64,
            expires: challenge.expires,
        }
    }

    async fn upload(
        &self,
        record: &UploadIntent,
        body: BlobStream,
    ) -> Result<Receipt, IngestError> {
        let intent = Signed::sign(record, &self.owner).unwrap();
        self.ingest
            .upload(&intent, record.root, record.length, body)
            .await
    }
}

fn chunks(data: &[u8]) -> BlobStream {
    let chunks: Vec<_> = data
        .chunks(1777)
        .map(|data| Ok(Bytes::copy_from_slice(data)))
        .collect();
    Box::pin(stream::iter(chunks))
}

fn unread() -> BlobStream {
    Box::pin(stream::poll_fn(|_| panic!("unauthorized body was polled")))
}

#[tokio::test]
async fn dedup_reads_every_byte_of_both_objects_and_requires_the_whole_upload() {
    let f = Fixture::new();
    let data: Vec<_> = (0..GROUP * 2 + 1).map(|n| (n % 251) as u8).collect();
    let record = f.record(&data, "image-a", None);
    let receipt = f.upload(&record, chunks(&data)).await.unwrap();
    assert_eq!(
        receipt.sha256,
        Sha256Digest::from_bytes(Sha256::digest(&data).into())
    );
    assert_eq!(receipt.expires, NOW + 86_400);
    assert_eq!(f.writer.writes.load(Ordering::Relaxed), 2);
    let index = index_key(record.root.as_bytes());
    assert_eq!(f.writer.objects.lock().unwrap()[&index].len(), 128);
    assert!(matches!(
        f.upload(&record, unread()).await,
        Err(IngestError::Unauthorized)
    ));

    let other = f.record(&data, "image-b", None);
    assert_eq!(
        f.upload(&other, chunks(&data)).await.unwrap().name.as_str(),
        "image-b"
    );
    for incorrect in [
        &data[..data.len() - 1],
        &[data.as_slice(), b"!"].concat(),
        &vec![0; data.len()],
    ] {
        let retry = f.record(&data, "image-a", None);
        assert!(matches!(
            f.upload(&retry, chunks(incorrect)).await,
            Err(IngestError::Body)
        ));
        assert!(matches!(
            f.upload(&retry, unread()).await,
            Err(IngestError::Unauthorized)
        ));
    }
    for key in [index, object_key(&record.root.to_string())] {
        f.writer.objects.lock().unwrap().get_mut(&key).unwrap()[0] ^= 1;
        let retry = f.record(&data, "image-a", None);
        assert!(matches!(
            f.upload(&retry, chunks(&data)).await,
            Err(IngestError::Durable)
        ));
        f.writer.objects.lock().unwrap().get_mut(&key).unwrap()[0] ^= 1;
    }
    assert_eq!(f.writer.writes.load(Ordering::Relaxed), 2);
    assert_eq!(f.catalog.receipts.lock().unwrap().len(), 2);
    assert_eq!(std::fs::read_dir(f.dir.path()).unwrap().count(), 0);
}

#[tokio::test]
async fn concurrent_namespaces_share_storage_and_get_separate_receipts() {
    let f = Fixture::new();
    let owner = SoftwareSigner::from_ed25519_seed([3; 32]);
    let public = PublicKey::from_identikey(&owner.classical_public_key()).unwrap();
    let ns = public.namespace();
    let authority = Authority::first(&public, NOW - 1, NOW + 172_800, vec![]);
    let current = Verifier::new(ns, Policy::default())
        .authority(Signed::sign(&authority, &owner).unwrap(), NOW)
        .unwrap();
    f.catalog.authorities.lock().unwrap().insert(ns, current);

    let data = &[9; GROUP as usize + 1][..];
    let first = f.record(data, "image-a", None);
    let second = UploadIntent {
        ns,
        ..f.record(data, "image-a", None)
    };
    let signed = Signed::sign(&second, &owner).unwrap();
    let (first, second) = tokio::join!(
        f.upload(&first, chunks(data)),
        f.ingest
            .upload(&signed, second.root, second.length, chunks(data)),
    );
    let first = first.unwrap();
    let second = second.unwrap();
    assert_eq!(first.namespace, f.ns);
    assert_eq!(second.namespace, ns);
    assert_eq!(first.root, second.root);
    assert_eq!(f.writer.writes.load(Ordering::Relaxed), 2);
    let proof = UploadIntent {
        ns,
        ..f.record(data, "image-a", Some(first.intent_id))
    };
    let signed = Signed::sign(&proof, &owner).unwrap();
    assert!(matches!(
        f.ingest.recover(first.intent_id, &signed).await,
        Err(IngestError::MissingReceipt)
    ));
}

#[tokio::test]
async fn proof_write_failure_never_commits_and_empty_and_single_group_are_supported() {
    let f = Fixture::new();
    f.writer.fail_index.store(true, Ordering::Relaxed);
    let data = vec![3; GROUP as usize + 1];
    let record = f.record(&data, "image-a", None);
    assert!(matches!(
        f.upload(&record, chunks(&data)).await,
        Err(IngestError::Unavailable)
    ));
    assert!(f.catalog.receipts.lock().unwrap().is_empty());
    for data in [vec![], vec![2; GROUP as usize], data] {
        f.writer
            .fail_index
            .store(data.len() <= GROUP as usize, Ordering::Relaxed);
        assert!(f
            .upload(&f.record(&data, "image-a", None), chunks(&data))
            .await
            .is_ok());
    }
}

#[tokio::test]
async fn authorization_and_recovery_are_name_audience_and_purpose_bound() {
    let f = Fixture::new();
    let data = b"fixture";
    let record = f.record(data, "image-a", None);
    let intent = Signed::sign(&record, &f.delegate).unwrap();
    let receipt = f
        .ingest
        .upload(&intent, record.root, record.length, chunks(data))
        .await
        .unwrap();
    let wrong_name = f.record(data, "image-b", None);
    let signed = Signed::sign(&wrong_name, &f.delegate).unwrap();
    assert!(matches!(
        f.ingest
            .upload(&signed, wrong_name.root, wrong_name.length, unread())
            .await,
        Err(IngestError::Unauthorized)
    ));
    for (root, length) in [
        (BlobRoot::from_bytes([0; 32]), record.length),
        (record.root, 42),
    ] {
        assert!(matches!(
            f.ingest.upload(&intent, root, length, unread()).await,
            Err(IngestError::Unauthorized)
        ));
    }
    let wrong_audience = UploadIntent {
        aud: "https://elsewhere.example".parse().unwrap(),
        ..f.record(data, "image-a", None)
    };
    assert!(matches!(
        f.upload(&wrong_audience, unread()).await,
        Err(IngestError::Unauthorized)
    ));
    let id = receipt.intent_id;
    let proof = f.record(data, "image-a", Some(id));
    let signed = Signed::sign(&proof, &f.delegate).unwrap();
    let wrong_id = RecordId::from_bytes([0; 32]);
    assert!(matches!(
        f.ingest.recover(wrong_id, &signed).await,
        Err(IngestError::Unauthorized)
    ));
    assert!(matches!(
        f.upload(&proof, unread()).await,
        Err(IngestError::Unauthorized)
    ));
    let wrong_name = Signed::sign(&f.record(data, "image-b", Some(id)), &f.owner).unwrap();
    assert!(matches!(
        f.ingest.recover(id, &wrong_name).await,
        Err(IngestError::MissingReceipt)
    ));
    let put_proof = Signed::sign(&f.record(data, "image-a", None), &f.owner).unwrap();
    assert!(matches!(
        f.ingest.recover(id, &put_proof).await,
        Err(IngestError::Unauthorized)
    ));
    assert_eq!(f.ingest.recover(id, &signed).await.unwrap(), receipt);
    assert!(matches!(
        f.ingest.recover(id, &signed).await,
        Err(IngestError::Unauthorized)
    ));

    let initial = f.catalog.authority(f.ns).await.unwrap().authority().clone();
    let revoked = Authority::following(&initial, NOW, NOW + 172_800, vec![]).unwrap();
    let revoked = Verifier::new(f.ns, Policy::default())
        .authority(Signed::sign(&revoked, &f.owner).unwrap(), NOW)
        .unwrap();
    f.catalog.authorities.lock().unwrap().insert(f.ns, revoked);
    let proof = Signed::sign(&f.record(data, "image-a", Some(id)), &f.delegate).unwrap();
    assert!(matches!(
        f.ingest.recover(id, &proof).await,
        Err(IngestError::Unauthorized)
    ));
    f.clock.store(receipt.expires, Ordering::Relaxed);
    let proof = Signed::sign(&f.record(data, "image-a", Some(id)), &f.owner).unwrap();
    assert!(matches!(
        f.ingest.recover(id, &proof).await,
        Err(IngestError::MissingReceipt)
    ));
}

#[tokio::test]
async fn expiry_during_body_prevents_receipt_commit() {
    let f = Fixture::new();
    let data = b"fixture";
    let record = f.record(data, "image-a", None);
    let clock = f.clock.clone();
    let expires = record.expires;
    let body = Box::pin(stream::once(async move {
        clock.store(expires, Ordering::Relaxed);
        Ok(Bytes::from_static(data))
    }));
    assert!(matches!(
        f.upload(&record, body).await,
        Err(IngestError::Unauthorized)
    ));
    assert!(f.catalog.receipts.lock().unwrap().is_empty());
}

#[tokio::test]
async fn index_build_failure_never_commits() {
    let f = Fixture::new();
    let data = b"fixture";
    let record = f.record(data, "image-a", None);
    let dir = f.dir.path().to_owned();
    let body = Box::pin(stream::once(async move {
        // The anonymous data file is already open. Removing its containing
        // directory lets the read finish but prevents allocating the index.
        std::fs::remove_dir(dir).unwrap();
        Ok(Bytes::from_static(data))
    }));
    assert!(matches!(
        f.upload(&record, body).await,
        Err(IngestError::Spool(_))
    ));
    assert!(f.catalog.receipts.lock().unwrap().is_empty());
    assert_eq!(f.writer.writes.load(Ordering::Relaxed), 0);
}

#[tokio::test]
async fn nonce_capacity_expiry_and_concurrent_replay() {
    let f = Fixture::new();
    let data = b"fixture";
    let record = f.record(data, "image-a", None);
    for _ in 1..16 {
        f.ingest.challenge(PEER, None).unwrap();
    }
    assert!(matches!(
        f.ingest.challenge(PEER, None),
        Err(IngestError::Capacity)
    ));
    for ip in 1..64 {
        for _ in 0..16 {
            f.ingest
                .challenge(Ipv4Addr::new(10, 0, 0, ip).into(), None)
                .unwrap();
        }
    }
    assert!(matches!(
        f.ingest.challenge(Ipv4Addr::new(10, 0, 0, 64).into(), None),
        Err(IngestError::Capacity)
    ));
    f.clock.store(NOW + 300, Ordering::Relaxed);
    assert!(matches!(
        f.upload(&record, unread()).await,
        Err(IngestError::Unauthorized)
    ));
    let fresh = f.record(data, "image-a", None);
    let (a, b) = tokio::join!(
        f.upload(&fresh, chunks(data)),
        f.upload(&fresh, chunks(data))
    );
    assert_eq!(usize::from(a.is_ok()) + usize::from(b.is_ok()), 1);
    assert!(
        matches!(a, Err(IngestError::Unauthorized)) || matches!(b, Err(IngestError::Unauthorized))
    );
}

#[tokio::test]
async fn http_upload_and_recovery_use_the_injected_catalog() {
    let f = Fixture::new();
    let app = router(f.ingest.clone());
    let challenge = app
        .clone()
        .oneshot(
            Request::post("/ingest/v1/challenges")
                .extension(ConnectInfo(SocketAddr::new(PEER, 12345)))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(challenge.status(), StatusCode::OK);
    let json: serde_json::Value =
        serde_json::from_slice(&to_bytes(challenge.into_body(), 1024).await.unwrap()).unwrap();
    let nonce: RecordId = json["nonce"].as_str().unwrap().parse().unwrap();
    let data = b"fixture";
    let record = UploadIntent {
        nonce: Nonce::from_bytes(*nonce.as_bytes()),
        expires: json["expires"].as_u64().unwrap(),
        ..f.record(data, "image-a", None)
    };
    let intent = Signed::sign(&record, &f.owner).unwrap();
    let response = app
        .clone()
        .oneshot(
            Request::put(format!("/ingest/v1/objects/{}", record.root))
                .header("content-length", data.len())
                .header("mjolnir-upload-intent", intent.to_text())
                .body(Body::from(data.as_slice()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);
    assert_eq!(response.headers()["cache-control"], "no-store");
    let uri = format!("/ingest/v1/receipts/{}", intent.id());
    let unsigned = app
        .clone()
        .oneshot(Request::get(&uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(unsigned.status(), StatusCode::FORBIDDEN);
    let challenge = app
        .clone()
        .oneshot(
            Request::post(format!("/ingest/v1/challenges?receipt={}", intent.id()))
                .extension(ConnectInfo(SocketAddr::new(PEER, 12345)))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(challenge.status(), StatusCode::OK);
    let json: serde_json::Value =
        serde_json::from_slice(&to_bytes(challenge.into_body(), 1024).await.unwrap()).unwrap();
    let nonce: RecordId = json["nonce"].as_str().unwrap().parse().unwrap();
    let proof = Signed::sign(
        &UploadIntent {
            nonce: Nonce::from_bytes(*nonce.as_bytes()),
            expires: json["expires"].as_u64().unwrap(),
            ..record.clone()
        },
        &f.owner,
    )
    .unwrap();
    let recovered = app
        .oneshot(
            Request::get(uri)
                .header("mjolnir-receipt-proof", proof.to_text())
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(recovered.status(), StatusCode::OK);
    let uploaded: serde_json::Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1024).await.unwrap()).unwrap();
    let recovered: serde_json::Value =
        serde_json::from_slice(&to_bytes(recovered.into_body(), 1024).await.unwrap()).unwrap();
    assert_eq!(recovered["intent_id"], uploaded["intent_id"]);
    assert_eq!(recovered["name"], "image-a");
    assert_eq!(recovered["root"], record.root.to_string());
    assert_eq!(recovered["length"], record.length);
}
