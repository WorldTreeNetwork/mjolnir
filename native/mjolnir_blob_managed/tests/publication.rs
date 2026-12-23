// SPDX-License-Identifier: AGPL-3.0-or-later

//! The ingest router over the real publication catalog. The journal store and
//! the object store are local, and no socket is opened.

use std::{
    collections::BTreeMap,
    net::{Ipv4Addr, SocketAddr},
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use async_trait::async_trait;
use axum::{
    body::{to_bytes, Body, Bytes},
    extract::ConnectInfo,
    http::{Request, StatusCode},
    Router,
};
use futures_util::stream;
use mjolnir_blob_catalog::{local::LocalStore, Catalog, Config, ReadError, Step};
use mjolnir_blob_door::{proof::GROUP, store::BlobStream};
use mjolnir_blob_managed::ingest::{
    router, Ingest, IngestError, Limits, ManagedWriter, PublicationCatalog,
};
use mjolnir_blob_publication::*;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::io::AsyncReadExt;
use tower::ServiceExt;

const NOW: u64 = 1_800_000_000;
const DAY: u64 = 86_400;
const AUDIENCE: &str = "https://ingest.example/v1";

/// The object bucket. It outlives a service restart.
#[derive(Default)]
struct Bucket(Mutex<BTreeMap<String, Vec<u8>>>);

#[async_trait]
impl ManagedWriter for Bucket {
    async fn read(&self, key: &str) -> Result<Option<(u64, BlobStream)>, IngestError> {
        let found = self.0.lock().unwrap().get(key).cloned();
        Ok(found.map(|data| {
            let length = data.len() as u64;
            let body: BlobStream = Box::pin(stream::iter([Ok(Bytes::from(data))]));
            (length, body)
        }))
    }

    async fn write(&self, key: &str, mut file: tokio::fs::File, _: u64) -> Result<(), IngestError> {
        let mut data = Vec::new();
        file.read_to_end(&mut data).await?;
        assert!(self.0.lock().unwrap().insert(key.into(), data).is_none());
        Ok(())
    }
}

fn owner() -> SoftwareSigner {
    SoftwareSigner::from_ed25519_seed([1; 32])
}

/// May upload, release and move heads for `image` only.
fn ci() -> SoftwareSigner {
    SoftwareSigner::from_ed25519_seed([2; 32])
}

fn public(signer: &SoftwareSigner) -> PublicKey {
    PublicKey::from_identikey(&signer.classical_public_key()).unwrap()
}

fn sign<R: Record>(record: &R, signer: &SoftwareSigner) -> Signed<R> {
    Signed::sign(record, signer).unwrap()
}

fn authority() -> Signed<Authority> {
    let delegate = Delegate {
        key: public(&ci()),
        names: ["image".parse().unwrap()].into(),
        ops: [Operation::Upload, Operation::Release, Operation::Head].into(),
        nbf: NOW - 1,
        exp: NOW + 300 * DAY,
    };
    let owner = owner();
    let record = Authority::first(&public(&owner), NOW - 1, NOW + 300 * DAY, vec![delegate]);
    sign(&record, &owner)
}

fn release(name: &str, build: u64, data: &[u8], signer: &SoftwareSigner) -> Signed<Release> {
    let artifact = Artifact {
        role: "image".parse().unwrap(),
        root: root(data),
        length: data.len() as u64,
        sha256: Sha256Digest::from_bytes(Sha256::digest(data).into()),
        media: "application/octet-stream".parse().unwrap(),
        filename: "image.bin".parse().unwrap(),
        encryption: None,
    };
    let record = Release {
        ns: public(&owner()).namespace(),
        name: name.parse().unwrap(),
        version: "1".parse().unwrap(),
        build,
        created: NOW,
        commit: None,
        visibility: Visibility::Public,
        retain_until: NOW + 60 * DAY,
        artifacts: vec![artifact],
    };
    sign(&record, signer)
}

fn withdrawal(of: &Signed<Release>, signer: &SoftwareSigner) -> Signed<Withdrawal> {
    let record = Withdrawal {
        ns: of.record().ns,
        name: of.record().name.clone(),
        release: of.id(),
        issued: NOW,
        reason: "broken".parse().unwrap(),
    };
    sign(&record, signer)
}

fn root(data: &[u8]) -> BlobRoot {
    BlobRoot::from_bytes(*blake3::hash(data).as_bytes())
}

/// What survives a restart.
struct World {
    dir: tempfile::TempDir,
    bucket: Arc<Bucket>,
    clock: Arc<AtomicU64>,
}

struct Service {
    app: Router,
    catalog: Arc<Catalog>,
    journal: Arc<LocalStore>,
}

impl World {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        for name in ["state", "spool"] {
            std::fs::create_dir(dir.path().join(name)).unwrap();
        }
        Self {
            dir,
            bucket: Arc::default(),
            clock: Arc::new(AtomicU64::new(NOW)),
        }
    }

    /// Open every part anew, without reconciling.
    fn start(&self) -> Service {
        self.start_with(None, Duration::from_secs(10))
    }

    fn start_with(
        &self,
        on_step: Option<Arc<dyn Fn(Step) + Send + Sync>>,
        timeout: Duration,
    ) -> Service {
        self.start_sized(on_step, timeout, 4 * GROUP)
    }
    fn start_sized(
        &self,
        on_step: Option<Arc<dyn Fn(Step) + Send + Sync>>,
        timeout: Duration,
        object_bytes: u64,
    ) -> Service {
        let path = |name| Path::join(self.dir.path(), name);
        let journal = Arc::new(LocalStore::open(path("journal")).unwrap());
        let clock = self.clock.clone();
        let now = move || clock.load(Ordering::SeqCst);
        let catalog = Catalog::open(Config {
            state_dir: path("state"),
            namespace: public(&owner()).namespace(),
            policy: Policy::default(),
            history_policy: Policy::default(),
            limits: mjolnir_blob_catalog::Limits::with_bytes(object_bytes),
            store: journal.clone(),
            clock: Arc::new(now.clone()),
            on_step,
        });
        let catalog = Arc::new(catalog.unwrap());

        let ingest = Ingest::new(
            AUDIENCE.parse().unwrap(),
            path("spool"),
            Limits {
                object_bytes,
                spool_bytes: 4 * (object_bytes + 192),
                timeout,
            },
            self.bucket.clone(),
            Arc::new(PublicationCatalog::new([catalog.clone()]).unwrap()),
        );
        let ingest = ingest.unwrap().with_clock(now);
        Service {
            app: router(Arc::new(ingest)),
            catalog,
            journal,
        }
    }

    /// With the authority committed over HTTP.
    async fn published(&self) -> Service {
        let service = self.start();
        service.catalog.reconcile().unwrap();
        assert_eq!(service.publish(&authority()).await.0, StatusCode::CREATED);
        service
    }
}

impl Service {
    async fn send(&self, request: Request<Body>) -> (StatusCode, Value) {
        let response = self.app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.headers()["cache-control"], "no-store");
        let status = response.status();
        let body = to_bytes(response.into_body(), 4096).await.unwrap();
        let body = if body.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&body).unwrap()
        };
        (status, body)
    }

    async fn post(&self, body: impl Into<Body>) -> (StatusCode, Value) {
        let request = Request::post("/ingest/v1/records").body(body.into());
        self.send(request.unwrap()).await
    }

    async fn publish<R>(&self, record: &Signed<R>) -> (StatusCode, Value) {
        self.post(record.envelope().to_vec()).await
    }

    async fn intent(
        &self,
        name: &str,
        data: &[u8],
        receipt: Option<&str>,
        signer: &SoftwareSigner,
    ) -> Signed<UploadIntent> {
        let query = receipt.map_or(String::new(), |id| format!("?receipt={id}"));
        let request = Request::post(format!("/ingest/v1/challenges{query}"))
            .extension(ConnectInfo(SocketAddr::from((Ipv4Addr::LOCALHOST, 1))))
            .body(Body::empty());
        let (status, challenge) = self.send(request.unwrap()).await;
        assert_eq!(status, StatusCode::OK);
        let nonce: RecordId = challenge["nonce"].as_str().unwrap().parse().unwrap();
        let record = UploadIntent {
            ns: public(&owner()).namespace(),
            name: name.parse().unwrap(),
            aud: AUDIENCE.parse().unwrap(),
            nonce: Nonce::from_bytes(*nonce.as_bytes()),
            root: root(data),
            length: data.len() as u64,
            expires: challenge["expires"].as_u64().unwrap(),
        };
        sign(&record, signer)
    }

    async fn put(&self, intent: &Signed<UploadIntent>, data: &[u8]) -> (StatusCode, Value) {
        let request = Request::put(format!("/ingest/v1/objects/{}", root(data)))
            .header("content-length", data.len())
            .header("mjolnir-upload-intent", intent.to_text())
            .body(Body::from(data.to_vec()));
        self.send(request.unwrap()).await
    }

    async fn upload(&self, name: &str, data: &[u8], signer: &SoftwareSigner) -> String {
        let intent = self.intent(name, data, None, signer).await;
        let (status, body) = self.put(&intent, data).await;
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(body, json!({ "intent_id": intent.id().to_string() }));
        intent.id().to_string()
    }

    async fn recover(&self, id: &str, proof: &Signed<UploadIntent>) -> (StatusCode, Value) {
        let request = Request::get(format!("/ingest/v1/receipts/{id}"))
            .header("mjolnir-receipt-proof", proof.to_text())
            .body(Body::empty());
        self.send(request.unwrap()).await
    }
}

fn accepted<R>(record: &Signed<R>) -> Value {
    json!({ "id": record.id().to_string() })
}

#[tokio::test]
async fn owner_to_release_to_withdrawal_across_restarts() {
    let world = World::new();
    let data = vec![5; GROUP as usize * 2 + 1];
    let name: PublicationName = "image".parse().unwrap();

    // Nothing is accepted before reconciliation, or before there is an authority.
    let service = world.start();
    let unavailable = (
        StatusCode::SERVICE_UNAVAILABLE,
        json!({ "error": "unavailable" }),
    );
    assert_eq!(service.publish(&authority()).await, unavailable);
    service.catalog.reconcile().unwrap();
    let early = service.intent("image", &data, None, &owner()).await;
    assert_eq!(service.put(&early, &data).await.0, StatusCode::FORBIDDEN);

    let authority = authority();
    let created = (StatusCode::CREATED, accepted(&authority));
    assert_eq!(service.publish(&authority).await, created);

    let release = release("image", 1, &data, &ci());
    let no_receipt = (StatusCode::CONFLICT, json!({ "error": "no-receipt" }));
    assert_eq!(service.publish(&release).await, no_receipt);
    let intent = service.intent("image", &data, None, &ci()).await;
    assert_eq!(service.put(&intent, &data).await.0, StatusCode::CREATED);
    assert_eq!(service.put(&intent, &data).await.0, StatusCode::FORBIDDEN);
    let intent_id = intent.id().to_string();
    // The object and its proof index.
    assert_eq!(world.bucket.0.lock().unwrap().len(), 2);

    // The receipt survives a restart. The nonce does not.
    let unspent = service.intent("image", &data, None, &ci()).await;
    drop(service);
    let service = world.start();
    service.catalog.reconcile().unwrap();
    assert_eq!(service.put(&unspent, &data).await.0, StatusCode::FORBIDDEN);
    let proof = service
        .intent("image", &data, Some(&intent_id), &ci())
        .await;
    let (status, receipt) = service.recover(&intent_id, &proof).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(receipt["root"], root(&data).to_string());
    assert_eq!(receipt["expires"], NOW + DAY);

    let created = (StatusCode::CREATED, accepted(&release));
    assert_eq!(service.publish(&release).await, created);
    let repeated = (StatusCode::OK, accepted(&release));
    assert_eq!(service.publish(&release).await, repeated);
    let head = sign(&Head::first(&release, NOW, NOW + 30 * DAY), &ci());
    assert_eq!(service.publish(&head).await.0, StatusCode::CREATED);

    drop(service);
    let service = world.start();
    service.catalog.reconcile().unwrap();
    let snapshot = service.catalog.resolve(&name).unwrap();
    assert_eq!((snapshot.head, snapshot.release), (head, release.clone()));

    let by_ci = withdrawal(&release, &ci());
    let unauthorized = (StatusCode::FORBIDDEN, json!({ "error": "unauthorized" }));
    assert_eq!(service.publish(&by_ci).await, unauthorized);
    let by_owner = withdrawal(&release, &owner());
    assert_eq!(service.publish(&by_owner).await.0, StatusCode::CREATED);

    drop(service);
    let service = world.start();
    service.catalog.reconcile().unwrap();
    assert!(matches!(
        service.catalog.resolve(&name),
        Err(ReadError::Withdrawn)
    ));
    // Replaying the release does not bring it back.
    assert_eq!(service.publish(&release).await.0, StatusCode::OK);
    assert!(matches!(
        service.catalog.pinned(&name, release.id()),
        Err(ReadError::Withdrawn)
    ));
}

#[tokio::test]
async fn receipts_and_records_stay_within_name_namespace_and_time() {
    let world = World::new();
    let service = world.published().await;
    let data = b"fixture";
    let unauthorized = (StatusCode::FORBIDDEN, json!({ "error": "unauthorized" }));
    let id = service.upload("image", data, &ci()).await;

    // The receipt for `image` is no evidence for `tools`, even for the owner.
    let other = release("tools", 1, data, &owner());
    let no_receipt = (StatusCode::CONFLICT, json!({ "error": "no-receipt" }));
    assert_eq!(service.publish(&other).await, no_receipt);
    let by_ci = release("tools", 1, data, &ci());
    assert_eq!(service.publish(&by_ci).await, unauthorized);
    let intent = service.intent("tools", data, None, &ci()).await;
    assert_eq!(service.put(&intent, data).await.0, StatusCode::FORBIDDEN);
    let proof = service.intent("tools", data, Some(&id), &owner()).await;
    assert_eq!(service.recover(&id, &proof).await.0, StatusCode::NOT_FOUND);

    // A valid owner of a namespace that is not configured here.
    let stranger = SoftwareSigner::from_ed25519_seed([9; 32]);
    let foreign = Authority::first(&public(&stranger), NOW, NOW + DAY, vec![]);
    let foreign = sign(&foreign, &stranger);
    assert_eq!(service.publish(&foreign).await, unauthorized);
    let intent = service.intent("image", data, None, &stranger).await;
    assert_eq!(service.put(&intent, data).await.0, StatusCode::FORBIDDEN);
    let record = UploadIntent {
        ns: public(&stranger).namespace(),
        ..intent.record().clone()
    };
    let intent = sign(&record, &stranger);
    assert_eq!(service.put(&intent, data).await.0, StatusCode::FORBIDDEN);

    // The quota counts distinct held objects: 7 bytes are taken.
    let large = vec![1; GROUP as usize * 4];
    let intent = service.intent("image", &large, None, &ci()).await;
    assert_eq!(
        service.put(&intent, &large).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );

    let intent = service.intent("image", data, None, &ci()).await;
    world.clock.store(intent.record().expires, Ordering::SeqCst);
    assert_eq!(service.put(&intent, data).await.0, StatusCode::FORBIDDEN);
    // An expired receipt supports no release and cannot be recovered.
    world.clock.store(NOW + DAY, Ordering::SeqCst);
    let late = release("image", 1, data, &ci());
    assert_eq!(service.publish(&late).await, no_receipt);
    let proof = service.intent("image", data, Some(&id), &ci()).await;
    assert_eq!(service.recover(&id, &proof).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn one_of_two_racing_heads_wins_and_the_other_learns_the_current_one() {
    let world = World::new();
    let service = world.published().await;
    let data = b"fixture";
    service.upload("image", data, &ci()).await;
    let releases = [1, 2].map(|build| release("image", build, data, &ci()));
    for release in &releases {
        assert_eq!(service.publish(release).await.0, StatusCode::CREATED);
    }
    let [a, b] = releases.map(|r| sign(&Head::first(&r, NOW, NOW + DAY), &ci()));
    let (first, second) = tokio::join!(service.publish(&a), service.publish(&b));
    let (won, lost) = if first.0 == StatusCode::CREATED {
        (first, second)
    } else {
        (second, first)
    };
    assert_eq!(won.0, StatusCode::CREATED);
    let current = json!({
        "error": "sequence-conflict",
        "current_seq": 1,
        "current_id": won.1["id"],
    });
    assert_eq!(lost, (StatusCode::CONFLICT, current));
}

#[tokio::test]
async fn store_outage_and_malformed_bodies_publish_nothing() {
    let world = World::new();
    let service = world.published().await;
    let data = b"fixture";
    service.upload("image", data, &ci()).await;
    let release = release("image", 1, data, &ci());
    let pinned = |service: &Service| {
        let name = release.record().name.clone();
        service.catalog.pinned(&name, release.id()).is_ok()
    };

    service.journal.set_offline(true);
    let unavailable = (
        StatusCode::SERVICE_UNAVAILABLE,
        json!({ "error": "unavailable" }),
    );
    assert_eq!(service.publish(&release).await, unavailable);
    assert!(!pinned(&service));
    service.journal.set_offline(false);

    let invalid = (
        StatusCode::BAD_REQUEST,
        json!({ "error": "invalid-record" }),
    );
    let mut trailing = release.envelope().to_vec();
    trailing.push(0);
    let upload = service.intent("image", data, None, &ci()).await;
    for body in [vec![], trailing, upload.envelope().to_vec()] {
        assert_eq!(service.post(body).await, invalid);
    }
    let mut forged = release.envelope().to_vec();
    *forged.last_mut().unwrap() ^= 1;
    assert_eq!(service.post(forged).await.0, StatusCode::FORBIDDEN);
    let (status, _) = service.post(vec![0; MAX_ENVELOPE_BYTES + 1]).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert!(!pinned(&service));

    assert_eq!(service.publish(&release).await.0, StatusCode::CREATED);
    assert!(pinned(&service));
}

#[tokio::test]
async fn a_commit_outlives_its_request_and_waiting_commits_are_bounded() {
    let world = World::new();
    let gate = Arc::new(Mutex::new(()));
    let on_step = {
        let gate = gate.clone();
        move |step| {
            if step == Step::Reserved {
                drop(gate.lock().unwrap());
            }
        }
    };
    let service = world.start_with(Some(Arc::new(on_step)), Duration::from_millis(200));
    service.catalog.reconcile().unwrap();
    let authority = authority();

    // Hold the commit after its reservation, from a thread of its own.
    let (locked, wait) = std::sync::mpsc::channel();
    let (release, released) = std::sync::mpsc::channel::<()>();
    let holder = std::thread::spawn(move || {
        let _guard = gate.lock().unwrap();
        locked.send(()).unwrap();
        released.recv().unwrap();
    });
    wait.recv().unwrap();

    let unknown = (
        StatusCode::SERVICE_UNAVAILABLE,
        json!({ "error": "outcome-unknown" }),
    );
    for _ in 0..4 {
        assert_eq!(service.publish(&authority).await, unknown);
    }
    let capacity = (
        StatusCode::SERVICE_UNAVAILABLE,
        json!({ "error": "capacity" }),
    );
    assert_eq!(service.publish(&authority).await, capacity);

    release.send(()).unwrap();
    holder.join().unwrap();
    // The first request committed after its client had gone.
    let repeated = (StatusCode::OK, accepted(&authority));
    let mut last = service.publish(&authority).await;
    for _ in 0..100 {
        if last == repeated {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
        last = service.publish(&authority).await;
    }
    assert_eq!(last, repeated);
}

use mjolnir_blob_door::{store::RangeSource, StoreError};
use std::ops::Range;

impl Bucket {
    fn span(&self, key: &str, range: Range<u64>) -> Result<BlobStream, StoreError> {
        let storage = self.0.lock().unwrap();
        let bytes = storage.get(key).ok_or(StoreError::NotFound)?;
        let span = bytes
            .get(range.start as usize..range.end as usize)
            .ok_or(StoreError::LengthMismatch)?;
        let bytes = Bytes::copy_from_slice(span);
        Ok(Box::pin(stream::unfold(bytes, |mut rest| async move {
            if rest.is_empty() {
                None
            } else {
                Some((Ok(rest.split_to(rest.len().min(64 * 1024))), rest))
            }
        })))
    }
}

#[async_trait]
impl RangeSource for Bucket {
    async fn read_blob(
        &self,
        root: &[u8; 32],
        _: u64,
        range: Range<u64>,
    ) -> Result<BlobStream, StoreError> {
        self.span(
            &mjolnir_blob_door::store::object_key(&mjolnir_blob_door::hash_to_base58(root)),
            range,
        )
    }
    async fn read_raw(
        &self,
        root: &[u8; 32],
        len: u64,
        range: Range<u64>,
    ) -> Result<BlobStream, StoreError> {
        self.read_blob(root, len, range).await
    }
    async fn read_index(
        &self,
        root: &[u8; 32],
        _: u64,
        range: Range<u64>,
    ) -> Result<BlobStream, StoreError> {
        self.span(&mjolnir_blob_door::proof::index_key(root), range)
    }
}

#[tokio::test]
async fn withdrawal_affects_only_the_bound_release() {
    use mjolnir_blob_public_read::{LookupError, PublicationLookup};
    let world = World::new();
    let service = world.published().await;
    let data = vec![8; 32769];
    service.upload("image", &data, &ci()).await;
    let a = release("image", 1, &data, &ci());
    let b = release("image", 2, &data, &ci());
    for signed in [&a, &b] {
        assert_eq!(service.publish(signed).await.0, StatusCode::CREATED);
    }
    let lookup = PublicationCatalog::new([service.catalog.clone()]).unwrap();
    assert_eq!(
        lookup
            .live_public_root(root(&data), Some(a.id()))
            .await
            .unwrap()
            .id(),
        a.id()
    );
    assert_eq!(
        service.publish(&withdrawal(&a, &owner())).await.0,
        StatusCode::CREATED
    );
    assert_eq!(
        lookup
            .live_public_root(root(&data), Some(a.id()))
            .await
            .unwrap_err(),
        LookupError::Gone
    );
    assert_eq!(
        lookup
            .live_public_root(root(b"other"), Some(a.id()))
            .await
            .unwrap_err(),
        LookupError::Absent
    );
    assert_eq!(
        lookup
            .live_public_root(root(&data), None)
            .await
            .unwrap()
            .id(),
        b.id()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires built MJOLNIR_BLOB_CLI"]
async fn signed_upload_to_real_cli_and_withdrawal() {
    use axum::serve::Listener;
    use mjolnir_blob_door::gateway_listener::GatewayListener;
    let exe = std::env::var_os("MJOLNIR_BLOB_CLI").unwrap();
    let world = World::new();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    world.clock.store(now, Ordering::SeqCst);
    let service = world.start();
    service.catalog.reconcile().unwrap();
    let key = public(&owner());
    let authority = sign(
        &Authority::first(&key, now - 1, now + DAY * 60, vec![]),
        &owner(),
    );
    assert_eq!(service.publish(&authority).await.0, StatusCode::CREATED);
    let data = vec![42; 32769];
    service.upload("image", &data, &owner()).await;
    let mut draft = release("image", 1, &data, &owner()).record().clone();
    draft.created = now;
    draft.retain_until = now + DAY * 30;
    let record = sign(&draft, &owner());
    assert_eq!(service.publish(&record).await.0, StatusCode::CREATED);
    let head = sign(&Head::first(&record, now, now + DAY), &owner());
    assert_eq!(service.publish(&head).await.0, StatusCode::CREATED);
    drop(service);
    let service = world.start();
    service.catalog.reconcile().unwrap();
    let lookup = PublicationCatalog::new([service.catalog.clone()]).unwrap();
    let app = mjolnir_blob_public_read::router(Arc::new(lookup), world.bucket.clone(), None);
    let listener = GatewayListener::bind("127.0.0.1:0".parse().unwrap())
        .await
        .unwrap();
    let host = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            tower::service_fn(
                move |stream: axum::serve::IncomingStream<'_, GatewayListener>| {
                    let peer = *stream.remote_addr();
                    std::future::ready(Ok::<_, std::convert::Infallible>(
                        app.clone().layer(axum::Extension(ConnectInfo(peer))),
                    ))
                },
            ),
        )
        .await
        .unwrap();
    });
    for withdrawn in [false, true] {
        if withdrawn {
            let mut value = withdrawal(&record, &owner()).record().clone();
            value.issued = now;
            assert_eq!(
                service.publish(&sign(&value, &owner())).await.0,
                StatusCode::CREATED
            );
        }
        let output = world
            .dir
            .path()
            .join(if withdrawn { "after" } else { "first" });
        let mut cmd = std::process::Command::new(&exe);
        cmd.args([
            "fetch-publication",
            "--namespace",
            &key.namespace().to_string(),
            "--name",
            "image",
            "--role",
            "image",
            "--origin",
            &host,
            "--allow-loopback-fixture",
            "--wire-budget",
            "100000",
            "--window-bytes",
            "16384",
            "--state-dir",
        ])
        .arg(world.dir.path().join("client"))
        .arg("--output")
        .arg(&output);
        let result = tokio::task::spawn_blocking(move || cmd.output().unwrap())
            .await
            .unwrap();
        let stderr = String::from_utf8_lossy(&result.stderr);
        if withdrawn {
            assert!(
                !result.status.success() && !output.exists() && stderr.contains("gone"),
                "{stderr}"
            );
        } else {
            assert!(result.status.success(), "{stderr}");
            assert_eq!(std::fs::read(output).unwrap(), data);
        }
    }
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires MJOLNIR_BLOB_PUBLISH and MJOLNIR_BLOB_CLI"]
async fn edgebox_publish_then_fetch_multiwindow() {
    use std::{fs, os::unix::fs::PermissionsExt, process::Command};
    let publisher = std::env::var_os("MJOLNIR_BLOB_PUBLISH").unwrap();
    let downloader = std::env::var_os("MJOLNIR_BLOB_CLI").unwrap();
    let world = World::new();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    world.clock.store(now, Ordering::SeqCst);
    let service = world.start_sized(None, Duration::from_secs(60), 32 << 20);
    service.catalog.reconcile().unwrap();
    let key = public(&owner());
    let name: PublicationName = "edgebox-image".parse().unwrap();
    let delegate = Delegate {
        key: public(&ci()),
        names: [name.clone()].into(),
        ops: [Operation::Upload, Operation::Release, Operation::Head].into(),
        nbf: now - 1,
        exp: now + 120 * DAY,
    };
    let auth = sign(
        &Authority::first(&key, now - 1, now + 180 * DAY, vec![delegate]),
        &owner(),
    );
    assert_eq!(service.publish(&auth).await.0, StatusCode::CREATED);
    let dir = world.dir.path();
    let data = vec![49; 17 * 1024 * 1024 + 11];
    let sum = Sha256Digest::from_bytes(Sha256::digest(&data).into());
    let commit = "a".repeat(40);
    fs::write(dir.join("test-seed"), [2u8; 32]).unwrap();
    fs::set_permissions(dir.join("test-seed"), fs::Permissions::from_mode(0o600)).unwrap();
    fs::write(dir.join("auth"), auth.envelope()).unwrap();
    fs::write(dir.join("edgebox.img.xz"), &data).unwrap();
    fs::write(
        dir.join("edgebox.img.xz.sha256"),
        format!("{sum}  edgebox.img.xz\n"),
    )
    .unwrap();
    fs::write(
        dir.join("edgebox.img.xz.manifest"),
        format!(
            "format_version=1\ngit_commit={commit}\nimage=edgebox.img.xz\nimage_sha256={sum}\n"
        ),
    )
    .unwrap();
    async fn serve(app: Router) -> (String, tokio::task::JoinHandle<()>) {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        (
            url,
            tokio::spawn(async move {
                axum::serve(l, app.into_make_service_with_connect_info::<SocketAddr>())
                    .await
                    .unwrap()
            }),
        )
    }
    let lookup = PublicationCatalog::new([service.catalog.clone()]).unwrap();
    let read = mjolnir_blob_public_read::router(Arc::new(lookup), world.bucket.clone(), None);
    let (public_url, r) = serve(read).await;
    let (ingest_url, w) = serve(service.app).await;
    let ns = key.namespace().to_string();
    let result = Command::new(&publisher)
        .current_dir(dir)
        .args([
            "publish",
            "--execute",
            "--loopback",
            "--authority",
            "auth",
            "--key-file",
            "test-seed",
            "--namespace",
            &ns,
            "--version",
            "1",
            "--build",
            "1",
            "--commit",
            &commit,
            "--image",
            "edgebox.img.xz",
            "--checksum",
            "edgebox.img.xz.sha256",
            "--record",
            "edgebox.img.xz.manifest",
            "--audience",
            AUDIENCE,
            "--ingest",
            &ingest_url,
            "--public",
            &public_url,
            "--timeout-seconds",
            "60",
        ])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "publisher: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    let before = service.catalog.resolve(&name).unwrap();
    for member in &before.release.record().artifacts {
        fs::remove_file(dir.join(member.filename.as_str())).unwrap();
    }
    let renewed = Command::new(&publisher)
        .current_dir(dir)
        .args([
            "renew",
            "--execute",
            "--loopback",
            "--authority",
            "auth",
            "--key-file",
            "test-seed",
            "--namespace",
            &ns,
            "--build",
            "1",
            "--commit",
            &commit,
            "--ingest",
            &ingest_url,
            "--public",
            &public_url,
            "--head-ttl-days",
            "60",
        ])
        .output()
        .unwrap();
    assert!(
        renewed.status.success(),
        "renewal: {}",
        String::from_utf8_lossy(&renewed.stderr)
    );
    let after = service.catalog.resolve(&name).unwrap();
    assert_eq!(before.release.id(), after.release.id());
    assert_eq!(before.head.record().seq + 1, after.head.record().seq);
    let result = Command::new(downloader)
        .current_dir(dir)
        .args([
            "fetch-publication",
            "--namespace",
            &ns,
            "--name",
            "edgebox-image",
            "--role",
            "image",
            "--origin",
            &public_url,
            "--allow-loopback-fixture",
            "--state-dir",
            "client",
            "--wire-budget",
            "30000000",
            "--output",
            "download",
        ])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "download: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        blake3::hash(&fs::read(dir.join("download")).unwrap()),
        blake3::hash(&data)
    );
    r.abort();
    w.abort();
}
