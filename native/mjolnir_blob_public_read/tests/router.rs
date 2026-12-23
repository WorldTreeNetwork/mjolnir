// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 World Tree Network Foundation and the Mjolnir contributors

use std::{
    collections::{HashMap, HashSet},
    net::SocketAddr,
    ops::Range,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::{SystemTime, UNIX_EPOCH},
};

use async_trait::async_trait;
use axum::{
    body::{to_bytes, Body, Bytes},
    extract::ConnectInfo,
    http::{Method, Request},
    response::Response,
    Router,
};
use dcbor::prelude::*;
use mjolnir_blob_door::{blake3_bytes, store::RangeSource, BlobStream, StoreError};
use mjolnir_blob_public_read::{
    router, EdgeboxAliases, LookupError, PublicationLookup, PublicationSnapshot,
};
use mjolnir_blob_publication::*;
use sha2::{Digest, Sha256};
use tower::ServiceExt;

const IMAGE: &str = "/edgebox/latest.img.xz";
const JSON: &str = "/edgebox/latest";
const ORIGIN: &str = "https://downloads.vm.worldtree.network";
const PEER: &str = "192.0.2.1:1234";

#[derive(Default)]
struct Entries {
    authority: Option<Signed<Authority>>,
    head: Option<Signed<Head>>,
    releases: Vec<Signed<Release>>,
    dead: HashSet<RecordId>,
}

#[derive(Default)]
struct Catalog(Mutex<Entries>);

impl Entries {
    fn live(&self, release: &Signed<Release>) -> Result<Signed<Release>, LookupError> {
        if release.record().visibility != Visibility::Public {
            Err(LookupError::Absent)
        } else if self.dead.contains(&release.id()) {
            Err(LookupError::Gone)
        } else {
            Ok(release.clone())
        }
    }
}

#[async_trait]
impl PublicationLookup for Catalog {
    async fn current(
        &self,
        ns: NamespaceId,
        name: &PublicationName,
    ) -> Result<PublicationSnapshot, LookupError> {
        let entries = self.0.lock().unwrap();
        let head = entries
            .head
            .as_ref()
            .filter(|head| head.record().ns == ns && &head.record().name == name)
            .ok_or(LookupError::Absent)?;
        let release = entries
            .releases
            .iter()
            .find(|release| release.id() == head.record().release)
            .ok_or(LookupError::Unavailable)?;
        Ok(PublicationSnapshot {
            authority: entries.authority.clone().ok_or(LookupError::Unavailable)?,
            head: head.clone(),
            release: entries.live(release)?,
        })
    }

    async fn pinned_release(
        &self,
        ns: NamespaceId,
        name: &PublicationName,
        id: RecordId,
    ) -> Result<Signed<Release>, LookupError> {
        let entries = self.0.lock().unwrap();
        let release = entries
            .releases
            .iter()
            .find(|r| r.id() == id && r.record().ns == ns && &r.record().name == name)
            .ok_or(LookupError::Absent)?;
        entries.live(release)
    }

    async fn live_public_root(
        &self,
        root: BlobRoot,
        exact_release: Option<RecordId>,
    ) -> Result<Signed<Release>, LookupError> {
        let entries = self.0.lock().unwrap();
        let matches = entries.releases.iter().filter(|release| {
            exact_release.is_none_or(|id| id == release.id())
                && release
                    .record()
                    .artifacts
                    .iter()
                    .any(|artifact| artifact.root == root)
        });
        for release in matches {
            let result = entries.live(release);
            if exact_release.is_some() || result.is_ok() {
                return result;
            }
        }
        Err(LookupError::Absent)
    }
}

#[derive(Default)]
struct Source {
    data: HashMap<BlobRoot, Bytes>,
    reads: AtomicUsize,
}

#[async_trait]
impl RangeSource for Source {
    async fn read_blob(
        &self,
        root: &[u8; 32],
        len: u64,
        range: Range<u64>,
    ) -> Result<BlobStream, StoreError> {
        self.read_raw(root, len, range).await
    }

    async fn read_raw(
        &self,
        root: &[u8; 32],
        len: u64,
        range: Range<u64>,
    ) -> Result<BlobStream, StoreError> {
        self.reads.fetch_add(1, Ordering::Relaxed);
        let bytes = self
            .data
            .get(&BlobRoot::from_bytes(*root))
            .ok_or(StoreError::NotFound)?;
        if len != bytes.len() as u64 {
            return Err(StoreError::LengthMismatch);
        }
        let chunk = bytes.slice(range.start as usize..range.end as usize);
        Ok(Box::pin(tokio_stream::once(Ok(chunk))))
    }

    async fn read_index(
        &self,
        _: &[u8; 32],
        _: u64,
        _: Range<u64>,
    ) -> Result<BlobStream, StoreError> {
        panic!("single-group fixture should not need an index")
    }
}

struct Fixture {
    now: u64,
    signer: SoftwareSigner,
    catalog: Arc<Catalog>,
    source: Arc<Source>,
    app: Router,
    a: Signed<Release>,
    b: Signed<Release>,
    private: Signed<Release>,
}

fn signed_artifact(
    source: &mut Source,
    role: &str,
    name: &str,
    media: &str,
    bytes: &'static [u8],
) -> Artifact {
    let root = BlobRoot::from_bytes(blake3_bytes(bytes));
    source.data.insert(root, Bytes::from_static(bytes));
    Artifact {
        role: role.parse().unwrap(),
        root,
        length: bytes.len() as u64,
        sha256: Sha256Digest::from_bytes(Sha256::digest(bytes).into()),
        media: media.parse().unwrap(),
        filename: name.parse().unwrap(),
        encryption: None,
    }
}

impl Fixture {
    fn new() -> Self {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let signer = SoftwareSigner::from_ed25519_seed([67; 32]);
        let owner = PublicKey::from_identikey(&signer.classical_public_key()).unwrap();
        let authority = Authority::first(&owner, now - 100, now + 1_000, vec![]);
        let mut source = Source::default();
        let release = Release {
            ns: authority.ns,
            name: "edgebox-image".parse().unwrap(),
            version: "v1".parse().unwrap(),
            build: 1,
            created: now - 50,
            commit: Some("0123456789abcdef0123456789abcdef01234567".parse().unwrap()),
            visibility: Visibility::Public,
            retain_until: now + 900,
            artifacts: vec![
                signed_artifact(
                    &mut source,
                    "image",
                    "v1.img.xz",
                    "application/octet-stream",
                    b"first image fixture\n",
                ),
                signed_artifact(
                    &mut source,
                    "checksum",
                    "v1.sha256",
                    "text/plain",
                    b"generated checksum\n",
                ),
                signed_artifact(
                    &mut source,
                    "manifest",
                    "v1.manifest",
                    "text/plain",
                    b"generated manifest\n",
                ),
            ],
        };
        let a = Signed::sign(&release, &signer).unwrap();
        let mut v2 = release.clone();
        v2.version = "v2".parse().unwrap();
        v2.build = 2;
        v2.artifacts[0] = signed_artifact(
            &mut source,
            "image",
            "v2.img.xz",
            "application/octet-stream",
            b"second image fixture\n",
        );
        let b = Signed::sign(&v2, &signer).unwrap();
        let mut restricted = release;
        restricted.name = "hidden".parse().unwrap();
        restricted.visibility = Visibility::Restricted;
        restricted.artifacts = vec![signed_artifact(
            &mut source,
            "image",
            "hidden.bin",
            "application/octet-stream",
            b"private fixture",
        )];
        restricted.artifacts[0].encryption = Some(Encryption {
            scheme: "recrypt/v1".parse().unwrap(),
            params: None,
        });
        let private = Signed::sign(&restricted, &signer).unwrap();
        let first = Signed::sign(&Head::first(&a, now - 10, now + 100), &signer).unwrap();
        let catalog = Arc::new(Catalog(Mutex::new(Entries {
            authority: Some(Signed::sign(&authority, &signer).unwrap()),
            head: Some(first),
            releases: vec![a.clone(), b.clone(), private.clone()],
            dead: HashSet::new(),
        })));
        let aliases = EdgeboxAliases::new(
            a.record().ns,
            a.record().name.clone(),
            ORIGIN.parse().unwrap(),
        )
        .unwrap();
        let source = Arc::new(source);
        let app = router(catalog.clone(), source.clone(), Some(aliases));
        Self {
            now,
            signer,
            catalog,
            source,
            app,
            a,
            b,
            private,
        }
    }

    fn point_to_b(&self) {
        let mut entries = self.catalog.0.lock().unwrap();
        let head = Head::following(
            entries.head.as_ref().unwrap(),
            &self.b,
            self.now,
            self.now + 100,
        )
        .unwrap();
        entries.head = Some(Signed::sign(&head, &self.signer).unwrap());
    }
}

fn request(method: Method, path: &str, peer: &str, headers: &[(&str, &str)]) -> Request<Body> {
    let mut request = Request::builder().method(method).uri(path);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    request
        .extension(ConnectInfo(peer.parse::<SocketAddr>().unwrap()))
        .body(Body::empty())
        .unwrap()
}

async fn send(app: &Router, method: Method, path: &str, headers: &[(&str, &str)]) -> Response {
    app.clone()
        .oneshot(request(method, path, PEER, headers))
        .await
        .unwrap()
}

async fn get(app: &Router, path: &str) -> Response {
    send(app, Method::GET, path, &[]).await
}

async fn body(response: Response) -> Bytes {
    to_bytes(response.into_body(), 100_000).await.unwrap()
}

fn name_path(release: &Signed<Release>) -> String {
    format!(
        "/publications/v1/{}/{}",
        release.record().ns,
        release.record().name
    )
}

fn pinned(release: &Signed<Release>) -> String {
    format!("{}/releases/{}", name_path(release), release.id())
}

fn raw(artifact: &Artifact) -> String {
    format!("/storage/blob/b3/{}", artifact.root)
}

fn proof(artifact: &Artifact) -> String {
    format!(
        "/storage/proof/v1/b3/{}?length={}&start=0&end={}",
        artifact.root, artifact.length, artifact.length
    )
}

#[tokio::test]
async fn resolve_and_release_use_original_canonical_envelopes() {
    let f = Fixture::new();
    let path = format!("{}/resolve", name_path(&f.a));
    let response = get(&f.app, &path).await;
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["cache-control"], "no-cache");
    assert_eq!(response.headers()["content-type"], "application/cbor");
    let length = response.headers()["content-length"].clone();
    let bytes = body(response).await;
    let decoded = CBOR::try_from_data(&bytes).unwrap();
    {
        let entries = f.catalog.0.lock().unwrap();
        let expected = [
            entries.authority.as_ref().unwrap().envelope(),
            entries.head.as_ref().unwrap().envelope(),
            f.a.envelope(),
        ];
        let CBORCase::Array(envelopes) = decoded.as_case() else {
            panic!("resolve must be a CBOR array");
        };
        assert_eq!(envelopes.len(), 3);
        for (actual, expected) in envelopes.iter().zip(expected) {
            assert_eq!(actual, &CBOR::to_byte_string(expected));
        }
        assert_eq!(decoded.to_cbor_data(), bytes);
    }

    let head = send(&f.app, Method::HEAD, &path, &[]).await;
    assert_eq!(head.status(), 200);
    assert_eq!(head.headers()["content-length"], length);
    assert!(body(head).await.is_empty());

    let response = get(&f.app, &pinned(&f.a)).await;
    assert_eq!(response.status(), 200);
    assert_eq!(
        response.headers()["cache-control"],
        "public, max-age=86400, immutable"
    );
    assert_eq!(body(response).await, f.a.envelope());
}

#[tokio::test]
async fn bound_proof_never_falls_back_when_another_release_shares_the_root() {
    let f = Fixture::new();
    let a = f.a.id().to_string();
    let b = f.b.id().to_string();
    let member = &f.a.record().artifacts[1];
    let proof = proof(member);
    let a_header = [("mjolnir-release-id", a.as_str())];
    let response = send(&f.app, Method::GET, &proof, &a_header).await;
    assert_eq!(response.status(), 200);
    assert_eq!(
        response.headers()["content-type"],
        "application/vnd.mjolnir.bao-g16-v1"
    );
    assert_eq!(
        response.headers()["mjolnir-blob-root"],
        member.root.to_string()
    );
    assert_eq!(
        response.headers()["mjolnir-blob-length"],
        member.length.to_string()
    );
    assert_eq!(
        response.headers()["mjolnir-blob-interval"],
        format!("0-{}", member.length)
    );
    assert_eq!(response.headers()["accept-ranges"], "none");
    assert!(!body(response).await.is_empty());
    assert_eq!(
        send(&f.app, Method::GET, &proof, &[a_header[0], a_header[0]])
            .await
            .status(),
        400
    );
    assert_eq!(
        send(
            &f.app,
            Method::GET,
            &proof,
            &[("mjolnir-release-id", "invalid")]
        )
        .await
        .status(),
        400
    );
    let not_a_member = self::proof(&f.b.record().artifacts[0]);
    assert_eq!(
        send(&f.app, Method::GET, &not_a_member, &a_header)
            .await
            .status(),
        404
    );

    f.catalog.0.lock().unwrap().dead.insert(f.a.id());
    let reads = f.source.reads.load(Ordering::Relaxed);
    for method in [Method::GET, Method::HEAD] {
        assert_eq!(
            send(&f.app, method.clone(), &proof, &a_header)
                .await
                .status(),
            410
        );
        assert_eq!(
            send(&f.app, method.clone(), &pinned(&f.a), &[])
                .await
                .status(),
            410
        );
        assert_eq!(send(&f.app, method.clone(), IMAGE, &[]).await.status(), 410);
        assert_eq!(
            send(&f.app, method, &format!("{}/resolve", name_path(&f.a)), &[])
                .await
                .status(),
            410
        );
    }
    assert_eq!(f.source.reads.load(Ordering::Relaxed), reads);
    assert_eq!(get(&f.app, &proof).await.status(), 200);
    assert_eq!(
        send(&f.app, Method::HEAD, &proof, &[("mjolnir-release-id", &b)])
            .await
            .status(),
        200
    );
    assert_eq!(get(&f.app, &raw(member)).await.status(), 200);
}

#[tokio::test]
async fn latest_ranges_require_a_current_strong_validator_and_pins_do_not() {
    let f = Fixture::new();
    let first = get(&f.app, IMAGE).await;
    let etag = first.headers()["etag"].to_str().unwrap().to_owned();
    assert_eq!(
        first.headers()["content-disposition"],
        "attachment; filename=\"v1.img.xz\""
    );
    assert_eq!(
        first.headers()["cache-control"],
        "public, no-cache, no-transform"
    );
    assert_eq!(first.headers()["x-content-type-options"], "nosniff");
    assert_eq!(body(first).await, b"first image fixture\n".as_slice());
    let range = ("range", "bytes=6-");
    let matched = send(&f.app, Method::GET, IMAGE, &[range, ("if-range", &etag)]).await;
    assert_eq!(matched.status(), 206);
    assert_eq!(body(matched).await, b"image fixture\n".as_slice());
    let weak = format!("W/{etag}");
    for headers in [
        vec![range],
        vec![range, ("if-range", &weak)],
        vec![range, ("if-range", "Wed, 21 Oct 2015 07:28:00 GMT")],
        vec![range, ("if-range", &etag), ("if-range", &etag)],
    ] {
        let response = send(&f.app, Method::GET, IMAGE, &headers).await;
        assert_eq!(response.status(), 200);
        assert!(!response.headers().contains_key("location"));
    }
    f.point_to_b();
    let response = send(&f.app, Method::GET, IMAGE, &[range, ("if-range", &etag)]).await;
    assert_eq!(response.status(), 200);
    assert_eq!(body(response).await, b"second image fixture\n".as_slice());
    let path = format!("{}/v1.img.xz?filename=unsafe", pinned(&f.a));
    let response = send(&f.app, Method::GET, &path, &[range]).await;
    assert_eq!(response.status(), 206);
    assert_eq!(
        response.headers()["content-disposition"],
        "attachment; filename=\"v1.img.xz\""
    );
    assert_eq!(
        response.headers()["cache-control"],
        "public, max-age=86400, immutable, no-transform"
    );
    assert_eq!(response.headers()["content-range"], "bytes 6-19/20");
    assert_eq!(body(response).await, b"image fixture\n".as_slice());
    let response = send(&f.app, Method::GET, &path, &[("range", "bytes=99-")]).await;
    assert_eq!(response.status(), 416);
    assert_eq!(response.headers()["content-range"], "bytes */20");
}

#[tokio::test]
async fn expired_current_records_do_not_expire_retained_release_urls() {
    let f = Fixture::new();
    for authority in [false, true] {
        {
            let mut entries = f.catalog.0.lock().unwrap();
            let (issued, expires) = (f.now - 100, f.now - 1);
            let mut head = entries.head.as_ref().unwrap().record().clone();
            head.issued = issued;
            head.expires = if authority { f.now + 100 } else { expires };
            entries.head = Some(Signed::sign(&head, &f.signer).unwrap());
            if authority {
                let mut record = entries.authority.as_ref().unwrap().record().clone();
                record.expires = expires;
                entries.authority = Some(Signed::sign(&record, &f.signer).unwrap());
            }
        }
        for path in [
            JSON.to_owned(),
            IMAGE.to_owned(),
            format!("{}/resolve", name_path(&f.a)),
        ] {
            assert_eq!(get(&f.app, &path).await.status(), 503);
        }
        assert_eq!(get(&f.app, &pinned(&f.a)).await.status(), 200);
        assert_eq!(
            get(&f.app, &format!("{}/v1.img.xz", pinned(&f.a)))
                .await
                .status(),
            200
        );
    }
}

#[tokio::test]
async fn aliases_without_a_head_are_missing_and_do_not_read_storage() {
    let f = Fixture::new();
    f.catalog.0.lock().unwrap().head = None;
    for path in [
        JSON,
        IMAGE,
        "/edgebox/latest.sha256",
        "/edgebox/latest.manifest",
    ] {
        for method in [Method::GET, Method::HEAD] {
            let response = send(&f.app, method, &format!("{path}?ignored=1"), &[]).await;
            assert_eq!(response.status(), 404);
        }
        assert_eq!(send(&f.app, Method::POST, path, &[]).await.status(), 405);
    }
    assert_eq!(f.source.reads.load(Ordering::Relaxed), 0);
}

#[tokio::test]
async fn restricted_and_missing_responses_are_identical_without_origin_io() {
    let f = Fixture::new();
    let unknown = RecordId::from_bytes([88; 32]);
    let artifact = &f.private.record().artifacts[0];
    let mut absent = artifact.clone();
    absent.root = BlobRoot::from_bytes([88; 32]);
    let prefix = name_path(&f.private);
    f.catalog.0.lock().unwrap().head =
        Some(Signed::sign(&Head::first(&f.private, f.now - 1, f.now + 100), &f.signer).unwrap());
    for (hidden, missing) in [
        (
            format!("{prefix}/resolve"),
            format!("{prefix}-missing/resolve"),
        ),
        (pinned(&f.private), format!("{prefix}/releases/{unknown}")),
        (
            format!("{}/hidden.bin", pinned(&f.private)),
            format!("{prefix}/releases/{unknown}/hidden.bin"),
        ),
        (raw(artifact), raw(&absent)),
        (proof(artifact), proof(&absent)),
    ] {
        for method in [Method::GET, Method::HEAD] {
            let a = send(&f.app, method.clone(), &hidden, &[]).await;
            let b = send(&f.app, method, &missing, &[]).await;
            assert_eq!(a.status(), 404);
            assert_eq!(a.headers(), b.headers());
            assert_eq!(body(a).await, body(b).await);
        }
    }
    assert_eq!(f.source.reads.load(Ordering::Relaxed), 0);
}

#[tokio::test]
async fn slots_share_transport_identity_across_routes_until_body_drop() {
    let f = Fixture::new();
    let mut held = Vec::new();
    for path in [IMAGE, JSON, "/health", &pinned(&f.a)] {
        let response = get(&f.app, path).await;
        assert_eq!(response.status(), 200);
        held.push(response);
    }
    let forged = send(
        &f.app,
        Method::GET,
        IMAGE,
        &[("x-forwarded-for", "198.51.100.2")],
    )
    .await;
    assert_eq!(forged.status(), 503);
    assert_eq!(forged.headers()["retry-after"], "1");
    assert_eq!(forged.headers()["connection"], "close");
    let trusted = || {
        request(
            Method::GET,
            IMAGE,
            "127.0.0.1:1",
            &[("x-forwarded-for", "192.0.2.1")],
        )
    };
    assert_eq!(
        f.app.clone().oneshot(trusted()).await.unwrap().status(),
        503
    );
    held.pop();
    assert_eq!(
        f.app.clone().oneshot(trusted()).await.unwrap().status(),
        200
    );

    held.clear();
    for n in 1..=32 {
        let ip = format!("198.51.100.{n}");
        let request = request(
            Method::GET,
            IMAGE,
            "127.0.0.1:1",
            &[("x-forwarded-for", &ip)],
        );
        let response = f.app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), 200);
        held.push(response);
    }
    assert_eq!(get(&f.app, IMAGE).await.status(), 503);
    held.clear();
    assert_eq!(get(&f.app, IMAGE).await.status(), 200);
}

async fn listen(app: Router) -> (SocketAddr, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });
    (addr, task)
}

#[tokio::test]
async fn http1_connection_cannot_reuse_a_forged_forwarded_address() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let f = Fixture::new();
    let (addr, server) = listen(f.app).await;
    let mut sock = tokio::net::TcpStream::connect(addr).await.unwrap();
    sock.write_all(b"GET /health HTTP/1.1\r\nHost: localhost\r\nX-Forwarded-For: 192.0.2.1\r\n\r\nGET /health HTTP/1.1\r\nHost: localhost\r\nX-Forwarded-For: 192.0.2.2\r\n\r\n").await.unwrap();
    let mut bytes = Vec::new();
    tokio::time::timeout(
        std::time::Duration::from_secs(2),
        sock.read_to_end(&mut bytes),
    )
    .await
    .unwrap()
    .unwrap();
    let message = String::from_utf8(bytes).unwrap();
    assert_eq!(message.matches("HTTP/1.1 200").count(), 1);
    assert!(message.contains("connection: close\r\n"));
    assert!(message.ends_with("\r\n\r\nok\n"));
    server.abort();
}

#[tokio::test]
#[ignore = "requires the Edgebox Git checkout and Python 3"]
async fn edgebox_parity_against_actual_image_http() {
    let f = Fixture::new();
    let (addr, server) = listen(f.app).await;
    let checkout =
        std::env::var_os("EDGEBOX_REPO").expect("set EDGEBOX_REPO to the Edgebox Git checkout");
    let result = tokio::task::spawn_blocking(move || {
        std::process::Command::new("python3")
            .arg("tests/edgebox_parity.py")
            .arg(checkout)
            .arg(addr.to_string())
            .arg(ORIGIN)
            .output()
            .expect("launch legacy parity harness")
    })
    .await
    .unwrap();
    server.abort();
    assert!(
        result.status.success(),
        "{}{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
}
