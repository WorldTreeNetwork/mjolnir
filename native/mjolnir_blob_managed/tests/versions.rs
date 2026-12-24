// SPDX-License-Identifier: AGPL-3.0-or-later
use aws_sdk_s3::config::{
    retry::RetryConfig, BehaviorVersion, Credentials, Region, RequestChecksumCalculation,
};
use futures_util::StreamExt;
use mjolnir_blob_catalog::{JournalStore, Sequencer};
use mjolnir_blob_door::store::RangeSource;
use mjolnir_blob_managed::ingest::{DurableWriter, VersionStore};
use mjolnir_blob_publication::{BlobRoot, NamespaceId, Sha256Digest};
use sha2::{Digest, Sha256};
use std::{io::Write, sync::Arc};

fn client(endpoint: String, region: String, creds: Credentials) -> aws_sdk_s3::Client {
    aws_sdk_s3::Client::from_conf(
        aws_sdk_s3::Config::builder()
            .region(Region::new(region))
            .endpoint_url(endpoint)
            .credentials_provider(creds)
            .force_path_style(true)
            .retry_config(RetryConfig::disabled())
            .request_checksum_calculation(RequestChecksumCalculation::WhenRequired)
            .behavior_version(BehaviorVersion::latest())
            .build(),
    )
}

struct Fixture {
    data: Vec<u8>,
    index: Vec<u8>,
    root: BlobRoot,
}
impl Fixture {
    fn new() -> Self {
        let data: Vec<u8> = (0..32775).map(|i| (i % 251) as u8).collect();
        let mut index = vec![];
        let tree =
            bao_tree::BaoTree::new(data.len() as u64, bao_tree::BlockSize::from_chunk_log(4));
        let digest =
            bao_tree::io::sync::outboard_post_order(data.as_slice(), tree, &mut index).unwrap();
        Self {
            data,
            index,
            root: BlobRoot::from_bytes(*digest.as_bytes()),
        }
    }
    async fn put(
        &self,
        store: &VersionStore,
    ) -> Result<(), mjolnir_blob_managed::ingest::IngestError> {
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(&self.data).unwrap();
        let mut idx = tempfile::tempfile().unwrap();
        idx.write_all(&self.index).unwrap();
        store
            .persist(
                self.root,
                self.data.len() as u64,
                Sha256Digest::from_bytes(Sha256::digest(&self.data).into()),
                &file,
                &idx,
            )
            .await
    }
    async fn check(&self, store: &VersionStore) {
        let len = self.data.len() as u64;
        let root = self.root.as_bytes();
        for (mut body, expected) in [
            (
                store.read_raw(root, len, 3..16).await.unwrap(),
                &self.data[3..16],
            ),
            (
                store.read_blob(root, len, 16384..32768).await.unwrap(),
                &self.data[16384..32768],
            ),
            (
                store.read_index(root, len, 0..128).await.unwrap(),
                self.index.as_slice(),
            ),
        ] {
            let mut bytes = vec![];
            while let Some(chunk) = body.next().await {
                bytes.extend_from_slice(&chunk.unwrap());
            }
            assert_eq!(bytes, expected);
        }
    }
}

async fn exercise(client: aws_sdk_s3::Client, bucket: String) {
    let f = Fixture::new();
    let tmp = tempfile::tempdir().unwrap();
    let ns = NamespaceId::from_bytes([9; 32]);
    for turn in 0..2 {
        let journal = Arc::new(
            if turn == 0 {
                Sequencer::provision(tmp.path(), ns)
            } else {
                Sequencer::open(tmp.path(), ns)
            }
            .unwrap(),
        );
        journal.claim_writer(None).unwrap();
        let store = VersionStore::new(client.clone(), bucket.clone(), journal.clone());
        assert_eq!(journal.frontier().unwrap().entries, turn);
        f.put(&store).await.unwrap();
        assert_eq!(journal.frontier().unwrap().entries, 1);
        f.check(&store).await;
    }
}

#[tokio::test]
#[ignore = "writes one small data/index pair to the isolated managed bucket"]
async fn managed_b2_versions() {
    let (c, bucket) = live_client();
    exercise(c, bucket).await;
}

#[tokio::test]
#[ignore = "writes one small single-part multipart fixture to managed B2"]
async fn managed_b2_multipart() {
    use mjolnir_blob_door::s3::S3Canonical;
    let (c, bucket) = live_client();
    let data = Fixture::new().data;
    let mut file = tempfile::tempfile().unwrap();
    file.write_all(&data).unwrap();
    let mut attempt = [0; 16];
    getrandom::fill(&mut attempt).unwrap();
    let key = format!(
        "managed/uploads/v1/{:032x}/data",
        u128::from_be_bytes(attempt)
    );
    let version = S3Canonical::put_versioned_spool(
        c.clone(),
        bucket.clone(),
        &key,
        tokio::fs::File::from_std(file),
        data.len() as u64,
    )
    .await
    .expect("multipart completion");
    let result = c
        .get_object()
        .bucket(bucket)
        .key(key)
        .version_id(&version)
        .send()
        .await
        .unwrap_or_else(|_| panic!("version GET"));
    assert_eq!(result.version_id(), Some(version.as_str()));
    assert_eq!(result.body.collect().await.unwrap().into_bytes(), data);
}

fn live_client() -> (aws_sdk_s3::Client, String) {
    use std::env::var;
    let bucket = var("MANAGED_B2_BUCKET").unwrap();
    assert_eq!(var("CONFIRM_MANAGED_FIXTURE_BUCKET").unwrap(), bucket);
    let region = var("MANAGED_B2_REGION").unwrap();
    assert_eq!(region, "us-west-004");
    let secret = std::fs::read_to_string(
        std::path::Path::new(&var("CREDENTIALS_DIRECTORY").unwrap()).join("b2-application-key"),
    )
    .unwrap();
    let c = client(
        format!("https://s3.{region}.backblazeb2.com"),
        region,
        Credentials::new(
            var("MANAGED_B2_KEY_ID").unwrap(),
            secret.trim(),
            None,
            None,
            "managed qualification",
        ),
    );
    (c, bucket)
}

use axum::{
    body::{to_bytes, Body},
    extract::{Request, State},
    http::{Method, Response},
    Router,
};
use std::{collections::HashMap, sync::Mutex};

#[derive(Default)]
struct Origin {
    objects: HashMap<String, Vec<u8>>,
    fault: &'static str,
    gets: usize,
}

async fn s3(State(shared): State<Arc<Mutex<Origin>>>, req: Request) -> Response<Body> {
    let (req, body) = req.into_parts();
    let path = req.uri.path().to_string();
    assert!(path.starts_with("/bucket/managed/uploads/v1/"));
    let body = to_bytes(body, 65536).await.unwrap().to_vec();
    let mut origin = shared.lock().unwrap();
    let mut response = Response::builder();
    let index = path.ends_with("/index");
    let id = if index {
        "index-version"
    } else {
        "data-version"
    };
    if req.method == Method::PUT {
        assert!(!req.headers.contains_key("if-none-match"));
        assert!(origin.objects.insert(path, body).is_none());
        if index && origin.fault == "lost-response" {
            return response.status(503).body(Body::empty()).unwrap();
        }
        if origin.fault != "absent-version" {
            response = response.header("x-amz-version-id", id);
        }
        return response.body(Body::empty()).unwrap();
    }
    assert_eq!(req.method, Method::GET);
    assert!(req
        .uri
        .query()
        .unwrap()
        .split('&')
        .any(|part| part == format!("versionId={id}")));
    origin.gets += 1;
    if origin.fault == "denied" {
        return response.status(403).body(Body::empty()).unwrap();
    }
    let mut data = origin.objects.get(&path).unwrap().clone();
    if index && origin.fault == "corrupt-index" || !index && origin.fault == "corrupt-data" {
        data[0] ^= 1;
    }
    let mut version = id;
    if let Some(range) = req.headers.get("range") {
        let (a, b) = range
            .to_str()
            .unwrap()
            .strip_prefix("bytes=")
            .unwrap()
            .split_once('-')
            .unwrap();
        response = response
            .status(206)
            .header("content-range", format!("bytes {a}-{b}/{}", data.len()));
        data = data[a.parse::<usize>().unwrap()..=b.parse::<usize>().unwrap()].to_vec();
        if origin.fault == "range-version" {
            version = "other";
        }
    }
    if origin.fault == "get-version" {
        version = "other";
    }
    response
        .header("x-amz-version-id", version)
        .body(Body::from(data))
        .unwrap()
}

async fn mock() -> (aws_sdk_s3::Client, Arc<Mutex<Origin>>) {
    let shared = Arc::new(Mutex::new(Origin::default()));
    let app = Router::new().fallback(s3).with_state(shared.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let c = client(
        format!("http://{}", listener.local_addr().unwrap()),
        "us-west-004".into(),
        Credentials::new("fake", "fake", None, None, "test"),
    );
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (c, shared)
}

#[tokio::test]
async fn restart_reuses_verified_versions_and_ranges_never_read_latest() {
    let (c, state) = mock().await;
    exercise(c, "bucket".into()).await;
    let o = state.lock().unwrap();
    assert_eq!(o.objects.len(), 2);
    assert_eq!(o.gets, 10);
}

#[tokio::test]
async fn failed_attempts_never_publish_or_replace_the_pair() {
    let (c, state) = mock().await;
    let f = Fixture::new();
    let tmp = tempfile::tempdir().unwrap();
    let journal =
        Arc::new(Sequencer::provision(tmp.path(), NamespaceId::from_bytes([1; 32])).unwrap());
    journal.claim_writer(None).unwrap();
    let store = VersionStore::new(c, "bucket".into(), journal.clone());
    for fault in [
        "lost-response",
        "absent-version",
        "get-version",
        "corrupt-index",
        "corrupt-data",
        "denied",
    ] {
        state.lock().unwrap().fault = fault;
        assert!(f.put(&store).await.is_err(), "{fault}");
        assert_eq!(journal.frontier().unwrap().entries, 0);
        assert!(store
            .read_raw(f.root.as_bytes(), 32775, 0..3)
            .await
            .is_err());
    }
    state.lock().unwrap().fault = "";
    f.put(&store).await.unwrap();
    let count = state.lock().unwrap().objects.len();
    state.lock().unwrap().fault = "denied";
    assert!(f.put(&store).await.is_err());
    assert_eq!(state.lock().unwrap().objects.len(), count);
    state.lock().unwrap().fault = "range-version";
    assert!(store
        .read_raw(f.root.as_bytes(), 32775, 0..3)
        .await
        .is_err());
    assert_eq!(journal.frontier().unwrap().entries, 1);
}

#[tokio::test]
#[ignore = "archives one tiny disposable sequencer snapshot in managed B2"]
async fn managed_b2_backup() {
    use mjolnir_blob_catalog::{envelope_key, CurrentFrontier};
    use mjolnir_blob_managed::{backup::BackupStore, host::Archive};
    let (c, bucket) = live_client();
    let backups = BackupStore::new(c, bucket);
    let source = tempfile::tempdir().unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let ns = NamespaceId::from_bytes([9; 32]);
    let journal = Arc::new(Sequencer::provision(source.path(), ns).unwrap());
    let epoch = journal.claim_writer(None).unwrap();
    let bytes = b"managed fixture journal v1";
    let name = envelope_key(ns, BlobRoot::from_bytes(*blake3::hash(bytes).as_bytes()));
    journal.create(epoch, &name, bytes).unwrap();
    let archive = Archive::create(&backups, journal.clone(), scratch.path())
        .await
        .unwrap();
    let position = journal.frontier().unwrap();
    drop(journal);
    let fresh = tempfile::tempdir().unwrap();
    let restored = archive
        .restore(
            &backups,
            scratch.path(),
            fresh.path(),
            CurrentFrontier::attested(position),
        )
        .await
        .unwrap();
    assert_eq!(restored.frontier().unwrap(), position);
    assert_eq!(restored.read(&name, 128).unwrap().unwrap(), bytes);
}
