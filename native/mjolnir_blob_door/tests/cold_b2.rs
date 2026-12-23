//! Run from native/ with the existing B2_* configuration supplied by the operator.
//! Prefer a dedicated bucket. Live seeding requires explicit approval for both fixture keys.
//! If conditional PUT returns 501, an exclusive fixture writer may also set
//! MJOLNIR_COLD_B2_AFTER_404=1 for this deterministic pair only. A standard
//! PUT after a typed 404 is not atomic. Never run competing seed jobs.
//! Allow about 1 GiB of temporary disk space for seed. Run each command separately.
//!
//! cargo test --offline -p mjolnir-blob-door --test cold_b2 offline_fixture
//! MJOLNIR_COLD_B2_SEED=1 cargo test -p mjolnir-blob-door --test cold_b2 seed_cold_b2 -- --ignored --exact --nocapture
//! MJOLNIR_COLD_B2_READ=1 cargo test -p mjolnir-blob-door --test cold_b2 read_cold_b2 -- --ignored --exact --nocapture
//!
//! "Cold" means a fresh process with no door cache. SDK retries are disabled so
//! every range attempt is counted. Linux RSS is process-wide (VmRSS baseline, VmHWM peak).

use std::io::{self, Read, Seek};
use std::ops::Range;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use async_trait::async_trait;
use aws_sdk_s3::config::{BehaviorVersion, Credentials, Region};
use aws_sdk_s3::{primitives::ByteStream, Client};
use bao_tree::{io::sync::outboard_post_order, BaoTree, BlockSize};
use bytes::Bytes;
use futures_util::{stream, StreamExt};
use mjolnir_blob_door::proof::{index_key, GROUP};
use mjolnir_blob_door::proof_stream::prepare;
use mjolnir_blob_door::s3::S3Canonical;
use mjolnir_blob_door::store::{object_key, RangeSource, S3RangeReader};
use mjolnir_blob_door::{hash_to_base58, BlobStream, CanonicalStore, StoreError};
use mjolnir_blob_transfer::{decode_range, GroupSink, Pin, SinkReject};

const LEN: u64 = 1 << 30;
const MIB: u64 = 1 << 20;
const SEED: &[u8] = b"mjolnir-weew.3/cold-b2/public-fixture/v1";

fn pattern(offset: u64) -> blake3::OutputReader {
    let mut output = blake3::Hasher::new().update(SEED).finalize_xof();
    output.set_position(offset);
    output
}

fn pattern_root(len: u64) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    let mut input = pattern(0).take(len);
    let mut block = [0; 64 * 1024];
    while input.limit() != 0 {
        let size = input.limit().min(block.len() as u64) as usize;
        input.read_exact(&mut block[..size]).unwrap();
        hasher.update(&block[..size]);
    }
    *hasher.finalize().as_bytes()
}

fn build_index(input: impl Read, len: u64, root: &[u8; 32]) -> Vec<u8> {
    let tree = BaoTree::new(len, BlockSize::from_chunk_log(4));
    let mut index = Vec::new();
    let digest = outboard_post_order(input, tree, &mut index).unwrap();
    assert_eq!(digest.as_bytes(), root);
    assert_eq!(
        index.len() as u64,
        len.div_ceil(GROUP).saturating_sub(1) * 64
    );
    index
}

fn require_opt_in(name: &str) {
    assert_eq!(
        std::env::var(name).as_deref(),
        Ok("1"),
        "set {name}=1 explicitly"
    );
}

// S3Canonical's public write methods are unconditional. Use a harness-local
// client for typed absence checks and fixture puts against the same target.
fn fixture_client() -> (Client, String) {
    let required = |name| std::env::var(name).unwrap_or_else(|_| panic!("set {name}"));
    let config = aws_sdk_s3::Config::builder()
        .endpoint_url(required("B2_ENDPOINT"))
        .region(Region::new(
            std::env::var("B2_REGION").unwrap_or_else(|_| "us-west-004".into()),
        ))
        .credentials_provider(Credentials::new(
            required("B2_KEY_ID"),
            required("B2_APPLICATION_KEY"),
            None,
            None,
            "cold-b2",
        ))
        .force_path_style(true)
        .request_checksum_calculation(aws_sdk_s3::config::RequestChecksumCalculation::WhenRequired)
        .retry_config(aws_sdk_s3::config::retry::RetryConfig::disabled())
        .behavior_version(BehaviorVersion::latest())
        .build();
    (Client::from_conf(config), required("B2_BUCKET"))
}

async fn seed_if_missing(
    canonical: &S3Canonical,
    client: &Client,
    bucket: &str,
    key: &str,
    len: u64,
    path: &Path,
) {
    match client.head_object().bucket(bucket).key(key).send().await {
        Ok(existing) => assert_eq!(existing.content_length(), Some(len as i64), "{key}"),
        Err(error) => {
            assert!(
                error.as_service_error().is_some_and(|e| e.is_not_found())
                    && error
                        .raw_response()
                        .is_some_and(|r| r.status().as_u16() == 404),
                "could not confirm absence of {key}"
            );
            eprintln!("confirmed absent, creating {key} length={len}");
            let after_404 = std::env::var("MJOLNIR_COLD_B2_AFTER_404").as_deref() == Ok("1");
            client
                .put_object()
                .bucket(bucket)
                .key(key)
                .set_if_none_match((!after_404).then(|| "*".to_owned()))
                .content_length(len as i64)
                .body(ByteStream::from_path(path).await.unwrap())
                .send()
                .await
                .unwrap_or_else(|err| {
                    use aws_sdk_s3::error::ProvideErrorMetadata;
                    let status = err.raw_response().map(|r| r.status().as_u16());
                    let code = err.as_service_error().and_then(|e| e.code());
                    panic!("fixture PUT failed for {key}: {status:?} {code:?}");
                });
        }
    }
    assert_eq!(canonical.head(key).await.ok(), Some(len), "{key}");
    eprintln!("confirmed {key} length={len}");
}

#[tokio::test]
#[ignore = "seeds two deterministic B2 fixture keys; requires MJOLNIR_COLD_B2_SEED=1"]
async fn seed_cold_b2() {
    require_opt_in("MJOLNIR_COLD_B2_SEED");
    let root = pattern_root(LEN);
    let mut object = tempfile::NamedTempFile::new().unwrap();
    assert_eq!(
        io::copy(&mut pattern(0).take(LEN), &mut object).unwrap(),
        LEN
    );
    object.rewind().unwrap();
    let index = build_index(io::BufReader::new(object.as_file()), LEN, &root);
    let mut index_file = tempfile::NamedTempFile::new().unwrap();
    io::copy(&mut index.as_slice(), &mut index_file).unwrap();

    let canonical = S3Canonical::from_env().await.expect("B2 configuration");
    let (client, bucket) = fixture_client();
    for (key, len, path) in [
        (object_key(&hash_to_base58(&root)), LEN, object.path()),
        (index_key(&root), index.len() as u64, index_file.path()),
    ] {
        seed_if_missing(&canonical, &client, &bucket, &key, len, path).await;
    }
}

#[derive(Debug, Default)]
struct Count {
    requests: u64,
    bytes: u64,
}

#[derive(Default)]
struct Counts {
    blob: Arc<Mutex<Count>>,
    index: Arc<Mutex<Count>>,
}

fn count_request(counter: &Mutex<Count>, kind: &str, range: &Range<u64>) {
    counter.lock().unwrap().requests += 1;
    eprintln!("logical {kind} request {}..{}", range.start, range.end);
}

fn count_body(counter: Arc<Mutex<Count>>, body: BlobStream) -> BlobStream {
    Box::pin(body.inspect(move |chunk| {
        if let Ok(bytes) = chunk {
            counter.lock().unwrap().bytes += bytes.len() as u64;
        }
    }))
}

struct Counted<S> {
    source: S,
    counts: Counts,
}

#[async_trait]
impl<S: RangeSource> RangeSource for Counted<S> {
    async fn read_blob(
        &self,
        root: &[u8; 32],
        len: u64,
        range: Range<u64>,
    ) -> Result<BlobStream, StoreError> {
        count_request(&self.counts.blob, "blob", &range);
        let body = self.source.read_blob(root, len, range).await?;
        Ok(count_body(self.counts.blob.clone(), body))
    }

    async fn read_index(
        &self,
        root: &[u8; 32],
        len: u64,
        range: Range<u64>,
    ) -> Result<BlobStream, StoreError> {
        count_request(&self.counts.index, "index", &range);
        let body = self.source.read_index(root, len, range).await?;
        Ok(count_body(self.counts.index.clone(), body))
    }

    async fn read_raw(
        &self,
        _: &[u8; 32],
        _: u64,
        _: Range<u64>,
    ) -> Result<BlobStream, StoreError> {
        panic!("the benchmark must use the proof range path");
    }
}

struct Compare {
    next: u64,
    expected: blake3::OutputReader,
}

impl GroupSink for Compare {
    fn write_group(&mut self, offset: u64, data: &[u8]) -> Result<(), SinkReject> {
        assert_eq!(offset, self.next);
        let mut expected = [0; GROUP as usize];
        self.expected.fill(&mut expected[..data.len()]);
        assert_eq!(data, &expected[..data.len()]);
        self.next += data.len() as u64;
        Ok(())
    }
}

async fn verify(source: Arc<dyn RangeSource>, pin: Pin, range: Range<u64>) {
    let (encoded, mut stream) = prepare(source, pin.root, pin.len, range.clone(), false)
        .await
        .unwrap();
    let mut body = Vec::new();
    while let Some(chunk) = stream.next().await {
        body.extend_from_slice(&chunk.unwrap());
    }
    assert_eq!(body.len() as u64, encoded);
    let mut sink = Compare {
        next: range.start,
        expected: pattern(range.start),
    };
    decode_range(&pin, range.start, range.end, body.as_slice(), &mut sink).unwrap();
    assert_eq!(sink.next, range.end);
    eprintln!(
        "verified {} object bytes in {encoded} proof bytes",
        range.end - range.start
    );
}

fn rss_kib() -> Option<(u64, u64)> {
    #[cfg(target_os = "linux")]
    {
        let status = std::fs::read_to_string("/proc/self/status").ok()?;
        let field = |name| {
            status.lines().find_map(|line| {
                line.strip_prefix(name)?
                    .split_whitespace()
                    .next()?
                    .parse()
                    .ok()
            })
        };
        Some((field("VmRSS:")?, field("VmHWM:")?))
    }
    #[cfg(not(target_os = "linux"))]
    None
}

#[tokio::test]
#[ignore = "reads the B2 fixture; requires MJOLNIR_COLD_B2_READ=1"]
async fn read_cold_b2() {
    require_opt_in("MJOLNIR_COLD_B2_READ");
    let root = pattern_root(LEN);
    let baseline = rss_kib();
    let (client, bucket) = fixture_client();
    let source = S3RangeReader::new(client, bucket);
    let origin = Arc::new(Counted {
        source,
        counts: Counts::default(),
    });
    let start = LEN / 2;
    let started = Instant::now();
    verify(origin.clone(), Pin { root, len: LEN }, start..start + MIB).await;
    let peak = rss_kib();
    let blob = origin.counts.blob.lock().unwrap();
    let index = origin.counts.index.lock().unwrap();
    eprintln!(
        "root={} elapsed={:?} blob={blob:?} index={index:?}",
        hash_to_base58(&root),
        started.elapsed()
    );
    match (baseline, peak) {
        (Some((baseline, prior_peak)), Some((_, peak))) => {
            eprintln!(
                "rss_baseline_kib={baseline} rss_prior_peak_kib={prior_peak} rss_peak_kib={peak}"
            );
        }
        _ => eprintln!("RSS unavailable (requires Linux /proc/self/status)"),
    }
    assert_eq!((blob.requests, blob.bytes), (1, MIB));
    let height = LEN.div_ceil(GROUP).next_power_of_two().ilog2();
    assert!((1..=u64::from(height - 10)).contains(&index.requests));
    assert!((1..=256 * 1024).contains(&index.bytes));
}

struct Fixture {
    blob: Bytes,
    index: Bytes,
}

impl Fixture {
    fn span(bytes: &Bytes, range: Range<u64>) -> BlobStream {
        let chunk = bytes.slice(range.start as usize..range.end as usize);
        Box::pin(stream::once(async move { Ok(chunk) }))
    }
}

#[async_trait]
impl RangeSource for Fixture {
    async fn read_blob(
        &self,
        _: &[u8; 32],
        _: u64,
        range: Range<u64>,
    ) -> Result<BlobStream, StoreError> {
        Ok(Self::span(&self.blob, range))
    }

    async fn read_index(
        &self,
        _: &[u8; 32],
        _: u64,
        range: Range<u64>,
    ) -> Result<BlobStream, StoreError> {
        Ok(Self::span(&self.index, range))
    }

    async fn read_raw(
        &self,
        _: &[u8; 32],
        _: u64,
        _: Range<u64>,
    ) -> Result<BlobStream, StoreError> {
        panic!("fixture must use the proof range path");
    }
}

#[tokio::test]
async fn offline_fixture() {
    let len = 3 * GROUP + 19;
    let mut bytes = vec![0; len as usize];
    pattern(0).fill(&mut bytes);
    let root = pattern_root(len);
    let index = build_index(bytes.as_slice(), len, &root);
    let reference = mjolnir_blob_conformance::derive(&bytes);
    assert_eq!(root, reference.root);
    assert_eq!(index, reference.index);

    let source = Fixture {
        blob: bytes.into(),
        index: index.into(),
    };
    let origin = Arc::new(Counted {
        source,
        counts: Counts::default(),
    });
    verify(origin.clone(), Pin { root, len }, GROUP..2 * GROUP).await;
    let blob = origin.counts.blob.lock().unwrap();
    let index = origin.counts.index.lock().unwrap();
    assert_eq!((blob.requests, blob.bytes), (1, GROUP));
    assert_eq!((index.requests, index.bytes), (1, 192));
}
