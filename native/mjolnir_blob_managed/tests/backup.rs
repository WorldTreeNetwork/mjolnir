// SPDX-License-Identifier: AGPL-3.0-or-later

use std::{
    collections::HashMap,
    fs,
    io::Read,
    sync::{Arc, Mutex},
    time::Duration,
};

use aws_sdk_s3::config::{retry::RetryConfig, BehaviorVersion, Credentials, Region};
use axum::{
    body::{to_bytes, Body},
    extract::{Request, State},
    http::{Method, Response, StatusCode},
    Router,
};
use mjolnir_blob_managed::backup::{BackupError, BackupStore, SnapshotPin, BACKUP_PREFIX};
use mjolnir_blob_publication::NamespaceId;

const VERSION: &str = "b2+version/one=";
const VERSION_QUERY: &str = "versionId=b2%2Bversion%2Fone%3D";

#[derive(Clone, Copy, Default)]
enum Fault {
    #[default]
    None,
    MissingPutVersion,
    NullPutVersion,
    MissingGetVersion,
    WrongGetVersion,
    WrongLength,
    Corrupt,
    StalledBody,
}

#[derive(Default)]
struct Origin {
    fault: Fault,
    objects: HashMap<String, Vec<u8>>,
    requests: Vec<(Method, String)>,
}

async fn s3(State(state): State<Arc<Mutex<Origin>>>, request: Request) -> Response<Body> {
    let (parts, body) = request.into_parts();
    let path = parts.uri.path().to_owned();
    let mut response = Response::builder();
    if parts.method == Method::PUT {
        assert!(path.starts_with(&format!("/test-bucket/{BACKUP_PREFIX}")));
        assert_eq!(parts.uri.query(), Some("x-id=PutObject"));
        assert!(!parts.headers.contains_key("if-none-match"));
        assert!(!parts.headers.contains_key("x-amz-sdk-checksum-algorithm"));
        let bytes = to_bytes(body, 512 * 1024).await.unwrap().to_vec();
        assert_eq!(parts.headers["content-length"], bytes.len().to_string());
        let mut state = state.lock().unwrap();
        state.requests.push((Method::PUT, path.clone()));
        assert!(state.objects.insert(path, bytes).is_none());
        response = match state.fault {
            Fault::MissingPutVersion => response,
            Fault::NullPutVersion => response.header("x-amz-version-id", "null"),
            _ => response.header("x-amz-version-id", VERSION),
        };
        return response.body(Body::empty()).unwrap();
    }

    assert_eq!(parts.method, Method::GET);
    assert!(parts
        .uri
        .query()
        .unwrap()
        .split('&')
        .any(|part| part == VERSION_QUERY));
    let mut state = state.lock().unwrap();
    state.requests.push((Method::GET, path.clone()));
    let Some(mut bytes) = state.objects.get(&path).cloned() else {
        return response
            .status(StatusCode::NOT_FOUND)
            .body(Body::empty())
            .unwrap();
    };
    response = match state.fault {
        Fault::MissingGetVersion => response,
        Fault::WrongGetVersion => response.header("x-amz-version-id", "other-version"),
        _ => response.header("x-amz-version-id", VERSION),
    };
    if matches!(state.fault, Fault::WrongLength) {
        bytes.pop();
    }
    if matches!(state.fault, Fault::Corrupt) {
        bytes[0] ^= 1;
    }
    response = response.header("content-length", bytes.len());
    let body = if matches!(state.fault, Fault::StalledBody) {
        let prefix = futures_util::stream::iter([Ok::<_, std::io::Error>(
            axum::body::Bytes::copy_from_slice(&bytes[..1]),
        )]);
        use futures_util::StreamExt;
        Body::from_stream(prefix.chain(futures_util::stream::pending()))
    } else {
        Body::from(bytes)
    };
    response.body(body).unwrap()
}

struct Fixture {
    srv: tokio::task::JoinHandle<()>,
    state: Arc<Mutex<Origin>>,
    client: aws_sdk_s3::Client,
}

impl Fixture {
    async fn new() -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let state = Arc::new(Mutex::new(Origin::default()));
        let app = Router::new().fallback(s3).with_state(state.clone());
        let client = aws_sdk_s3::Client::from_conf(
            aws_sdk_s3::Config::builder()
                .behavior_version(BehaviorVersion::latest())
                .endpoint_url(format!("http://{}", listener.local_addr().unwrap()))
                .force_path_style(true)
                .region(Region::new("us-west-004"))
                .credentials_provider(Credentials::new("fake-id", "fake-key", None, None, "test"))
                .retry_config(RetryConfig::disabled())
                .build(),
        );
        let srv = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Self { srv, state, client }
    }

    fn store(&self) -> BackupStore {
        BackupStore::new(self.client.clone(), "test-bucket".into())
    }

    fn fault(&self, fault: Fault) {
        self.state.lock().unwrap().fault = fault;
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.srv.abort();
    }
}

fn pin(bytes: &[u8]) -> SnapshotPin {
    SnapshotPin {
        namespace: NamespaceId::from_bytes([7; 32]),
        digest: blake3::hash(bytes),
        length: bytes.len() as u64,
    }
}

#[tokio::test]
async fn upload_reads_back_exact_version_and_download_creates_fresh_file() {
    let fixture = Fixture::new().await;
    let store = fixture.store();
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("active");
    let bytes: Vec<u8> = (0..200_000).map(|offset| (offset % 251) as u8).collect();
    fs::write(&source, &bytes).unwrap();
    let pin = pin(&bytes);
    let first = store.upload(&source, pin).await.unwrap();
    let second = store.upload(&source, pin).await.unwrap();
    assert_eq!(first.version_id, VERSION);
    assert_ne!(first.backup_id, second.backup_id);

    fs::write(&source, b"active state").unwrap();
    let mut restored = store.download(dir.path(), pin, &first).await.unwrap();
    let path = restored.path().to_owned();
    assert_ne!(path, source);
    let mut contents = Vec::new();
    restored.read_to_end(&mut contents).unwrap();
    assert_eq!(contents, bytes);
    assert_eq!(fs::read(source).unwrap(), b"active state");
    drop(restored);
    assert!(!path.exists());

    let different_namespace = SnapshotPin {
        namespace: NamespaceId::from_bytes([8; 32]),
        ..pin
    };
    assert!(store
        .download(dir.path(), different_namespace, &first)
        .await
        .is_err());

    let state = fixture.state.lock().unwrap();
    let prefix = format!("/test-bucket/{BACKUP_PREFIX}{}/", pin.namespace);
    assert_eq!(state.objects.len(), 2);
    assert!(state.objects.keys().all(|key| key.starts_with(&prefix)));
    assert_eq!(
        state.requests[0],
        (Method::PUT, state.requests[1].1.clone())
    );
    assert_eq!(
        state.requests[2],
        (Method::PUT, state.requests[3].1.clone())
    );
    assert_eq!(state.requests[1].0, Method::GET);
    assert_eq!(state.requests[3].0, Method::GET);
    assert_eq!(state.requests[4], state.requests[1]);
}

#[tokio::test]
async fn fails_closed_on_bad_source_and_unverified_upload() {
    let fixture = Fixture::new().await;
    let store = fixture.store();
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("snapshot");
    fs::write(&source, b"journal").unwrap();
    assert!(matches!(
        store.upload(&source, pin(b"changed")).await,
        Err(BackupError::Digest)
    ));
    assert!(matches!(
        store.upload(&source, pin(b"short")).await,
        Err(BackupError::Length)
    ));
    assert!(fixture.state.lock().unwrap().requests.is_empty());

    let pin = pin(b"journal");
    for fault in [Fault::MissingPutVersion, Fault::NullPutVersion] {
        fixture.fault(fault);
        assert!(matches!(
            store.upload(&source, pin).await,
            Err(BackupError::Version)
        ));
    }
    assert_eq!(fixture.state.lock().unwrap().requests.len(), 2);

    fixture.fault(Fault::Corrupt);
    assert!(matches!(
        store.upload(&source, pin).await,
        Err(BackupError::Digest)
    ));
}

#[tokio::test]
async fn failed_downloads_leave_no_temporary_file() {
    let fixture = Fixture::new().await;
    let store = fixture.store();
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("snapshot");
    fs::write(&source, b"journal").unwrap();
    let pin = pin(b"journal");
    let version = store.upload(&source, pin).await.unwrap();

    for fault in [Fault::MissingGetVersion, Fault::WrongGetVersion] {
        fixture.fault(fault);
        assert!(matches!(
            store.download(dir.path(), pin, &version).await,
            Err(BackupError::Version)
        ));
    }
    fixture.fault(Fault::WrongLength);
    assert!(matches!(
        store.download(dir.path(), pin, &version).await,
        Err(BackupError::Length)
    ));
    fixture.fault(Fault::Corrupt);
    assert!(matches!(
        store.download(dir.path(), pin, &version).await,
        Err(BackupError::Digest)
    ));
    fixture.fault(Fault::StalledBody);
    let store = store.with_timeout(Duration::from_millis(250));
    assert!(matches!(
        store.download(dir.path(), pin, &version).await,
        Err(BackupError::Timeout)
    ));
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    assert_eq!(fs::read(source).unwrap(), b"journal");
}

#[tokio::test]
async fn real_sequencer_backup_restores_only_the_independently_confirmed_frontier() {
    use mjolnir_blob_catalog::{envelope_key, CurrentFrontier, JournalStore, Sequencer};
    use mjolnir_blob_managed::host::Archive;
    use mjolnir_blob_publication::BlobRoot;
    let fixture = Fixture::new().await;
    let store = fixture.store();
    let ns = NamespaceId::from_bytes([8; 32]);
    let source = tempfile::tempdir().unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let journal = Arc::new(Sequencer::provision(source.path(), ns).unwrap());
    let epoch = journal.claim_writer(None).unwrap();
    let stale = Archive::create(&store, journal.clone(), scratch.path())
        .await
        .unwrap();
    let data = b"committed envelope";
    let key = envelope_key(ns, BlobRoot::from_bytes(*blake3::hash(data).as_bytes()));
    journal.create(epoch, &key, data).unwrap();
    let latest = Archive::create(&store, journal.clone(), scratch.path())
        .await
        .unwrap();
    let trusted = CurrentFrontier::attested(journal.frontier().unwrap());
    drop(journal);
    let wrong = tempfile::tempdir().unwrap();
    assert!(stale
        .restore(&store, scratch.path(), wrong.path(), trusted)
        .await
        .is_err());
    assert!(Sequencer::open(wrong.path(), ns).is_err());
    let fresh = tempfile::tempdir().unwrap();
    let recovered = latest
        .restore(&store, scratch.path(), fresh.path(), trusted)
        .await
        .unwrap();
    assert_eq!(recovered.read(&key, 128).unwrap().unwrap(), data);
    assert!(latest
        .restore(&store, scratch.path(), fresh.path(), trusted)
        .await
        .is_err());
}
