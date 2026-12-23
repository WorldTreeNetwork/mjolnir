use std::collections::{HashMap, VecDeque};
use std::ops::Range;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use bao_tree::iter::{BaoChunk, ResponseIter};
use bao_tree::{BaoTree, BlockSize, ChunkNum, ChunkRanges};
use blake3::hazmat::{merge_subtrees_non_root, merge_subtrees_root, HasherExt, Mode};
use bytes::Bytes;
use futures_util::StreamExt;
use mjolnir_blob_conformance::{
    decode_proof, derive, empty_root, encode_proof, object_bytes, positive_vectors, preorder_index,
    GROUP,
};
use mjolnir_blob_door::proof_stream::{prepare, ProofError, MAX_INTERVAL};
use mjolnir_blob_door::store::RangeSource;
use mjolnir_blob_door::{BlobStream, StoreError};

const CHUNK: usize = 10_000; // deliberately not a divisor of a group

#[derive(Clone, Copy, Debug)]
enum Fault {
    Refuse,
    Missing,
    /// Deliver this many bytes, then end the body cleanly.
    Truncate(usize),
    /// Deliver this many bytes, then report an I/O error.
    Break(usize),
    /// Deliver the span and then one more byte.
    Extra,
    /// Never answer the request.
    Hang,
    /// Deliver this many bytes, then never progress.
    Stall(usize),
}

type Bytewise = Box<dyn Fn(Range<u64>) -> Vec<u8> + Send + Sync>;

struct Origin {
    blob: Bytewise,
    index: Bytewise,
    blob_faults: Mutex<VecDeque<Fault>>,
    index_faults: Mutex<VecDeque<Fault>>,
    blob_reads: Mutex<Vec<Range<u64>>>,
    index_reads: Mutex<Vec<Range<u64>>>,
    delivered: Arc<AtomicU64>,
    open: Arc<AtomicUsize>,
}

struct Open(Arc<AtomicUsize>);

impl Drop for Open {
    fn drop(&mut self) {
        self.0.fetch_sub(1, SeqCst);
    }
}

fn slice_of(bytes: Vec<u8>) -> Bytewise {
    Box::new(move |range| {
        let end = (range.end as usize).min(bytes.len());
        bytes[(range.start as usize).min(end)..end].to_vec()
    })
}

impl Origin {
    fn new(blob: Bytewise, index: Bytewise) -> Arc<Self> {
        Arc::new(Self {
            blob,
            index,
            blob_faults: Default::default(),
            index_faults: Default::default(),
            blob_reads: Default::default(),
            index_reads: Default::default(),
            delivered: Default::default(),
            open: Default::default(),
        })
    }

    fn of(blob: Vec<u8>, index: Vec<u8>) -> Arc<Self> {
        Self::new(slice_of(blob), slice_of(index))
    }

    fn fail_blob(self: Arc<Self>, faults: impl IntoIterator<Item = Fault>) -> Arc<Self> {
        self.blob_faults.lock().unwrap().extend(faults);
        self
    }

    fn fail_index(self: Arc<Self>, faults: impl IntoIterator<Item = Fault>) -> Arc<Self> {
        self.index_faults.lock().unwrap().extend(faults);
        self
    }

    fn blob_reads(&self) -> Vec<Range<u64>> {
        self.blob_reads.lock().unwrap().clone()
    }

    fn index_reads(&self) -> Vec<Range<u64>> {
        self.index_reads.lock().unwrap().clone()
    }

    async fn serve(
        &self,
        mut body: Vec<u8>,
        fault: Option<Fault>,
    ) -> Result<BlobStream, StoreError> {
        self.open.fetch_add(1, SeqCst);
        let guard = Open(self.open.clone());
        let mut stall = false;
        let mut broken = false;
        match fault {
            None => {}
            Some(Fault::Refuse) => return Err(StoreError::Backend("refused".into())),
            Some(Fault::Missing) => return Err(StoreError::NotFound),
            Some(Fault::Hang) => std::future::pending().await,
            Some(Fault::Truncate(n)) => body.truncate(n),
            Some(Fault::Break(n)) => {
                body.truncate(n);
                broken = true;
            }
            Some(Fault::Extra) => body.push(0),
            Some(Fault::Stall(n)) => {
                body.truncate(n);
                stall = true;
            }
        }
        let delivered = self.delivered.clone();
        Ok(Box::pin(async_stream::stream! {
            let _guard = guard;
            yield Ok(Bytes::new());
            for chunk in body.chunks(CHUNK) {
                delivered.fetch_add(chunk.len() as u64, SeqCst);
                yield Ok(Bytes::copy_from_slice(chunk));
            }
            if stall {
                std::future::pending::<()>().await;
            }
            if broken {
                yield Err(std::io::Error::other("connection reset"));
            }
        }))
    }
}

#[async_trait]
impl RangeSource for Origin {
    async fn read_blob(
        &self,
        _: &[u8; 32],
        _: u64,
        range: Range<u64>,
    ) -> Result<BlobStream, StoreError> {
        self.blob_reads.lock().unwrap().push(range.clone());
        let fault = self.blob_faults.lock().unwrap().pop_front();
        self.serve((self.blob)(range), fault).await
    }

    async fn read_raw(
        &self,
        _: &[u8; 32],
        _: u64,
        _: Range<u64>,
    ) -> Result<BlobStream, StoreError> {
        panic!("a proof must not use the raw path")
    }

    async fn read_index(
        &self,
        _: &[u8; 32],
        _: u64,
        range: Range<u64>,
    ) -> Result<BlobStream, StoreError> {
        self.index_reads.lock().unwrap().push(range.clone());
        let fault = self.index_faults.lock().unwrap().pop_front();
        self.serve((self.index)(range), fault).await
    }
}

/// Everything released before the end or the first error.
async fn drain(mut stream: BlobStream) -> (Vec<u8>, Option<std::io::Error>) {
    let mut body = Vec::new();
    while let Some(item) = stream.next().await {
        match item {
            Ok(bytes) => body.extend_from_slice(&bytes),
            Err(err) => {
                assert!(
                    stream.next().await.is_none(),
                    "stream continued after error"
                );
                return (body, Some(err));
            }
        }
    }
    (body, None)
}

async fn error_of(origin: &Arc<Origin>, root: [u8; 32], len: u64, range: Range<u64>) -> ProofError {
    match prepare(origin.clone(), root, len, range, false).await {
        Ok(_) => panic!("proof was prepared"),
        Err(err) => err,
    }
}

async fn assert_matches_conformance(bytes: &[u8], start: u64, end: u64, case: &str) {
    let len = bytes.len() as u64;
    let expected = encode_proof(bytes, start, end).unwrap();
    let index = derive(bytes).index;
    let has_index = !index.is_empty();

    let origin = Origin::of(bytes.to_vec(), index);
    let (encoded, stream) = prepare(origin.clone(), expected.root, len, start..end, false)
        .await
        .unwrap_or_else(|err| panic!("{case}: {err}"));
    let (body, err) = drain(stream).await;
    assert!(err.is_none(), "{case}: {err:?}");
    assert!(body == expected.body, "{case}: body differs");
    assert_eq!(encoded, body.len() as u64, "{case}");

    if len == 0 {
        assert!(origin.blob_reads().is_empty());
    } else {
        let whole = expected.start..expected.end;
        assert_eq!(origin.blob_reads(), [whole], "{case}");
    }
    assert_eq!(origin.index_reads().len(), has_index as usize, "{case}");

    let head = Origin::of(Vec::new(), derive(bytes).index);
    let (encoded, stream) = prepare(head.clone(), expected.root, len, start..end, true)
        .await
        .unwrap();
    assert_eq!(encoded, expected.body.len() as u64, "{case}");
    assert!(drain(stream).await.0.is_empty());
    assert!(head.blob_reads().is_empty(), "{case}: HEAD read data");
    assert_eq!(head.index_reads().len(), has_index as usize, "{case}");
}

#[tokio::test]
async fn acceptance_matrix_matches_independent_encoder() {
    for v in positive_vectors() {
        let bytes = object_bytes(v.len);
        let proof = encode_proof(&bytes, v.start, v.end).unwrap();
        assert_eq!(proof.body.len() as u64, v.encoded_bytes, "{}", v.name);
        assert_matches_conformance(&bytes, v.start, v.end, v.name).await;
    }
}

#[tokio::test]
async fn every_interval_of_small_trees_matches() {
    for groups in 1..=13u64 {
        for len in [groups * GROUP, groups * GROUP - GROUP + 1] {
            let bytes = object_bytes(len as usize);
            for start in 0..groups {
                for end in start + 1..=groups {
                    let case = format!("{start}..{end} of {len} bytes");
                    assert_matches_conformance(&bytes, start * GROUP, end * GROUP, &case).await;
                }
            }
        }
    }
}

/// An object with real bytes only inside `selected`. Subtrees outside it have
/// made-up hashes, so the root is valid without hashing the whole object.
/// Index offsets come from bao-tree, not from the planner under test.
struct Sparse {
    root: [u8; 32],
    origin: Arc<Origin>,
}

fn sparse_group(group: u64, size: u64) -> Vec<u8> {
    let mut out = vec![0; size as usize];
    blake3::Hasher::new()
        .update(&group.to_le_bytes())
        .finalize_xof()
        .fill(&mut out);
    out
}

fn sparse(len: u64, interval: Range<u64>) -> Sparse {
    struct Build {
        len: u64,
        selected: Range<u64>,
        offsets: HashMap<u64, u64>,
        pairs: HashMap<u64, [u8; 64]>,
    }
    impl Build {
        fn hash(&mut self, lo: u64, hi: u64, is_root: bool) -> [u8; 32] {
            if hi <= self.selected.start || lo >= self.selected.end {
                return *blake3::hash(format!("{lo}-{hi}").as_bytes()).as_bytes();
            }
            if hi - lo == 1 {
                let at = lo * GROUP;
                return blake3::Hasher::new()
                    .set_input_offset(at)
                    .update(&sparse_group(lo, GROUP.min(self.len - at)))
                    .finalize_non_root();
            }
            let mid = lo + (hi - lo).next_power_of_two() / 2;
            let left = self.hash(lo, mid, false);
            let right = self.hash(mid, hi, false);
            let mut pair = [0; 64];
            pair[..32].copy_from_slice(&left);
            pair[32..].copy_from_slice(&right);
            self.pairs.insert(self.offsets[&mid], pair);
            if is_root {
                *merge_subtrees_root(&left, &right, Mode::Hash).as_bytes()
            } else {
                merge_subtrees_non_root(&left, &right, Mode::Hash)
            }
        }
    }

    let tree = BaoTree::new(len, BlockSize::from_chunk_log(4));
    let chunks =
        ChunkRanges::from(ChunkNum(interval.start / 1024)..ChunkNum(interval.end.div_ceil(1024)));
    let offsets = ResponseIter::new(tree, chunks)
        .filter_map(|item| match item {
            BaoChunk::Parent { node, .. } => {
                Some((node.mid().0 / 16, tree.post_order_offset(node)?.value()))
            }
            BaoChunk::Leaf { .. } => None,
        })
        .collect();
    let mut build = Build {
        len,
        selected: interval.start / GROUP..interval.end.div_ceil(GROUP),
        offsets,
        pairs: HashMap::new(),
    };
    let root = build.hash(0, len.div_ceil(GROUP), true);
    let pairs = build.pairs;
    let origin = Origin::new(
        Box::new(move |range| {
            assert_eq!(range.start % GROUP, 0);
            let mut out = Vec::new();
            let mut at = range.start;
            while at < range.end {
                let size = GROUP.min(range.end - at);
                out.extend(sparse_group(at / GROUP, size));
                at += size;
            }
            out
        }),
        Box::new(move |range| {
            // Unneeded pairs inside a merged gap are zero.
            (range.start / 64..range.end / 64)
                .flat_map(|pair| pairs.get(&pair).copied().unwrap_or([0; 64]))
                .collect()
        }),
    );
    Sparse { root, origin }
}

#[tokio::test]
async fn large_objects_stay_in_the_origin_budget() {
    const GIB: u64 = 1 << 30;
    for (len, start, size) in [
        (GIB, GIB / 2, MAX_INTERVAL),
        (8 * GIB, 4 * GIB, MAX_INTERVAL),
        (8 * GIB, 4 * GIB - GROUP * 511, MAX_INTERVAL),
        (1 << 40, (1 << 39) + GROUP, GROUP),
        (1 << 40, (1 << 39) - GROUP * 513, MAX_INTERVAL),
        (1 << 40, (1 << 40) - MAX_INTERVAL, MAX_INTERVAL),
        ((1 << 40) + 1, 1 << 40, 1),
        ((1 << 52) + 777, 1 << 51, GROUP * 3),
    ] {
        let case = format!("{start}+{size} of {len}");
        let range = start..start + size;
        let Sparse { root, origin } = sparse(len, range.clone());
        let (encoded, stream) = prepare(origin.clone(), root, len, range.clone(), false)
            .await
            .unwrap_or_else(|err| panic!("{case}: {err}"));
        let (body, err) = drain(stream).await;
        assert!(err.is_none(), "{case}: {err:?}");
        assert_eq!(encoded, body.len() as u64, "{case}");

        let released: u64 = decode_proof(&root, len, range.start, range.end, &body)
            .unwrap()
            .iter()
            .map(|(_, bytes)| bytes.len() as u64)
            .sum();
        assert_eq!(released, size, "{case}");

        let height = len.div_ceil(GROUP).next_power_of_two().ilog2() as usize;
        let index = origin.index_reads();
        let index_bytes: u64 = index.iter().map(|r| r.end - r.start).sum();
        assert_eq!(origin.blob_reads(), [range], "{case}");
        assert!(
            index.len() <= (height - 10).max(1),
            "{case}: {}",
            index.len()
        );
        assert!(index_bytes <= 256 * 1024, "{case}: {index_bytes}");
        assert_eq!(origin.delivered.load(SeqCst), size + index_bytes, "{case}");
    }
}

#[tokio::test]
async fn invalid_requests_never_reach_the_origin() {
    let big = 64 * 1024 * 1024;
    let origin = Origin::of(Vec::new(), Vec::new());
    for (len, range) in [
        (100_000, 1000..GROUP),
        (100_000, 0..20_000),
        (100_000, GROUP..GROUP),
        #[allow(clippy::reversed_empty_ranges)]
        (100_000, 2 * GROUP..GROUP),
        (100_000, 114_688..131_072),
        (32_768, 32_768..49_152),
        (100_000, 0..100_001),
        (0, 0..GROUP),
        (0, GROUP..GROUP),
        (1, 0..0),
        (big, 0..MAX_INTERVAL + GROUP),
        (big, 0..big),
    ] {
        let err = error_of(&origin, [7; 32], len, range.clone()).await;
        assert_eq!(err, ProofError::Invalid, "{range:?} of {len}");
    }
    // The empty object is decided by its root alone.
    assert_eq!(
        error_of(&origin, [7; 32], 0, 0..0).await,
        ProofError::Invalid
    );
    assert!(prepare(origin.clone(), empty_root(), 0, 0..0, false)
        .await
        .is_ok());
    assert!(origin.index_reads().is_empty() && origin.blob_reads().is_empty());
}

#[tokio::test]
async fn bad_indexes_are_unavailable_before_any_data_read() {
    let bytes = object_bytes(100_000);
    let good = derive(&bytes);
    let all = 0..100_000u64;

    let mut cases = vec![
        ("preorder", preorder_index(&bytes), good.root),
        ("missing bytes", good.index[..320].to_vec(), good.root),
        ("wrong root", good.index.clone(), [9; 32]),
    ];
    for node in 0..6 {
        let mut index = good.index.clone();
        index[node * 64 + 40] ^= 1;
        cases.push(("flipped bit", index, good.root));
    }
    for (name, index, root) in cases {
        let origin = Origin::of(bytes.clone(), index);
        let err = error_of(&origin, root, 100_000, all.clone()).await;
        assert_eq!(err, ProofError::Unavailable, "{name}");
        assert!(origin.blob_reads().is_empty(), "{name}");
        // HEAD reaches the same verdict.
        let head = prepare(origin, root, 100_000, all.clone(), true).await;
        assert_eq!(head.err(), Some(ProofError::Unavailable), "{name}");
    }

    let missing = Origin::of(bytes.clone(), good.index.clone()).fail_index([Fault::Missing]);
    let err = error_of(&missing, good.root, 100_000, all).await;
    assert_eq!(err, ProofError::Unavailable);
    assert_eq!(missing.index_reads().len(), 1, "absence is not retried");
}

#[tokio::test]
async fn wrong_length_fails_on_the_final_group() {
    let bytes = object_bytes(100_000);
    let good = derive(&bytes);
    for len in [99_999u64, 100_001] {
        let mut padded = bytes.clone();
        padded.resize(len as usize, 0);
        let origin = Origin::of(padded, good.index.clone());
        let err = error_of(&origin, good.root, len, 98_304..len).await;
        assert_eq!(err, ProofError::Origin, "{len}");
    }
}

#[tokio::test]
async fn a_corrupt_group_is_never_released() {
    let bytes = object_bytes(100_000);
    let good = derive(&bytes);
    let intact = encode_proof(&bytes, 0, 65_536).unwrap().body;
    for group in 0..4usize {
        let mut damaged = bytes.clone();
        damaged[group * GROUP as usize + 5] ^= 1;
        let origin = Origin::of(damaged, good.index.clone());
        let result = prepare(origin.clone(), good.root, 100_000, 0..65_536, false).await;
        if group == 0 {
            assert_eq!(result.err(), Some(ProofError::Origin));
        } else {
            let (encoded, stream) = result.unwrap();
            let (body, err) = drain(stream).await;
            assert!(err.is_some());
            assert!(intact.starts_with(&body));
            assert!((body.len() as u64) < encoded);
            let data = body.len() / GROUP as usize;
            assert_eq!(data, group, "exactly the groups before the damage");
        }
        assert_eq!(origin.blob_reads().len(), 1, "corruption is not retried");
        assert_eq!(origin.open.load(SeqCst), 0);
    }
}

#[tokio::test]
async fn a_failed_span_is_retried_once_from_the_first_unreleased_group() {
    let bytes = object_bytes(100_000);
    let good = derive(&bytes);
    let expected = encode_proof(&bytes, 0, 100_000).unwrap().body;
    // Fault, and where the second data read has to start.
    for (fault, resume) in [
        (Fault::Refuse, 0),
        (Fault::Truncate(0), 0),
        (Fault::Truncate(40_000), 2 * GROUP),
        (Fault::Break(40_000), 2 * GROUP),
        (Fault::Truncate(99_999), 6 * GROUP),
        (Fault::Extra, 6 * GROUP),
    ] {
        let origin = Origin::of(bytes.clone(), good.index.clone())
            .fail_blob([fault])
            .fail_index([Fault::Truncate(100)]);
        let (_, stream) = prepare(origin.clone(), good.root, 100_000, 0..100_000, false)
            .await
            .unwrap();
        let (body, err) = drain(stream).await;
        assert!(err.is_none(), "{fault:?}: {err:?}");
        assert!(body == expected, "{fault:?}");
        assert_eq!(
            origin.blob_reads(),
            [0..100_000, resume..100_000],
            "{fault:?}"
        );
        assert_eq!(origin.index_reads(), [0..384, 0..384]);
        assert!(origin.delivered.load(SeqCst) <= 2 * (100_000 + 384));
    }
}

#[tokio::test]
async fn a_second_failure_is_final() {
    let bytes = object_bytes(100_000);
    let good = derive(&bytes);
    let expected = encode_proof(&bytes, 0, 100_000).unwrap().body;
    let origin = || Origin::of(bytes.clone(), good.index.clone());

    let missing = origin().fail_blob([Fault::Missing]);
    assert_eq!(
        error_of(&missing, good.root, 100_000, 0..100_000).await,
        ProofError::NotFound
    );
    let outage = origin().fail_index([Fault::Refuse, Fault::Refuse]);
    assert_eq!(
        error_of(&outage, good.root, 100_000, 0..100_000).await,
        ProofError::Origin
    );
    let refused = origin().fail_blob([Fault::Refuse, Fault::Refuse]);
    let err = error_of(&refused, good.root, 100_000, 0..100_000).await;
    assert_eq!(err, ProofError::Origin);
    assert_eq!(refused.blob_reads().len(), 2);

    let index = origin().fail_index([Fault::Refuse, Fault::Extra]);
    let err = error_of(&index, good.root, 100_000, 0..100_000).await;
    assert_eq!(err, ProofError::Unavailable);
    assert_eq!(index.index_reads().len(), 2);
    assert!(index.blob_reads().is_empty());

    // The retry advances, then fails in a later group. There is no third read.
    let late = origin().fail_blob([Fault::Truncate(20_000), Fault::Truncate(20_000)]);
    let (encoded, stream) = prepare(late.clone(), good.root, 100_000, 0..100_000, false)
        .await
        .unwrap();
    let (body, err) = drain(stream).await;
    assert!(err.is_some());
    assert!(expected.starts_with(&body) && (body.len() as u64) < encoded);
    assert_eq!(late.blob_reads(), [0..100_000, GROUP..100_000]);
}

#[tokio::test]
async fn a_slow_reader_pauses_the_origin_and_a_drop_cancels_it() {
    let len = MAX_INTERVAL;
    let bytes = object_bytes(len as usize);
    let good = derive(&bytes);
    let index_len = good.index.len() as u64;
    let origin = Origin::of(bytes, good.index);
    let (_, mut stream) = prepare(origin.clone(), good.root, len, 0..len, false)
        .await
        .unwrap();
    // The first group is read before the status. Nothing else is.
    let ahead = GROUP + CHUNK as u64;
    assert!(origin.delivered.load(SeqCst) - index_len <= ahead);
    for _ in 0..3 {
        stream.next().await.unwrap().unwrap();
    }
    let paused = origin.delivered.load(SeqCst);
    assert!(paused - index_len <= 2 * GROUP + ahead);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(origin.delivered.load(SeqCst), paused);

    assert_eq!(origin.open.load(SeqCst), 1);
    drop(stream);
    assert_eq!(origin.open.load(SeqCst), 0);
    assert_eq!(origin.delivered.load(SeqCst), paused);
}

#[tokio::test]
async fn dropping_the_preparation_cancels_the_read() {
    let bytes = object_bytes(100_000);
    let good = derive(&bytes);
    let index = Origin::of(bytes.clone(), good.index.clone()).fail_index([Fault::Hang]);
    let data = Origin::of(bytes, good.index).fail_blob([Fault::Stall(100)]);
    for origin in [index, data] {
        let prepared = prepare(origin.clone(), good.root, 100_000, 0..100_000, false);
        let waited = tokio::time::timeout(Duration::from_millis(50), prepared).await;
        assert!(waited.is_err());
        assert_eq!(origin.open.load(SeqCst), 0);
    }
}

/// Real time: tokio's paused clock needs a feature this crate does not enable.
#[tokio::test]
async fn origin_stalls_hit_the_first_byte_and_idle_limits() {
    let bytes = object_bytes(100_000);
    let good = derive(&bytes);
    let origin = || Origin::of(bytes.clone(), good.index.clone());
    let root = good.root;
    let timed = |origin: Arc<Origin>| async move {
        let started = Instant::now();
        let err = error_of(&origin, root, 100_000, 0..100_000).await;
        (err, started.elapsed().as_secs(), origin.open.load(SeqCst))
    };
    let late = origin().fail_blob([Fault::Stall(20_000)]);
    let stalled_body = async {
        let (_, stream) = prepare(late.clone(), root, 100_000, 0..100_000, false)
            .await
            .unwrap();
        drain(stream).await
    };
    let (index, blob, silent, idle, body) = tokio::join!(
        timed(origin().fail_index([Fault::Hang])),
        timed(origin().fail_blob([Fault::Hang])),
        timed(origin().fail_blob([Fault::Stall(0)])),
        timed(origin().fail_blob([Fault::Stall(100)])),
        stalled_body,
    );
    for (err, secs, open) in [index, blob, silent] {
        assert_eq!((err, open), (ProofError::Timeout, 0));
        assert!((10..14).contains(&secs), "{secs}");
    }
    assert_eq!((idle.0, idle.2), (ProofError::Timeout, 0));
    assert!((15..19).contains(&idle.1), "{}", idle.1);
    assert_eq!(body.1.unwrap().kind(), std::io::ErrorKind::TimedOut);
    assert_eq!(late.blob_reads().len(), 1, "a timeout is not retried");
}

use mjolnir_blob_door::gateway::{Grant, Policy, PolicyError, PolicyRequest};
struct Pinned([u8; 32], u64);
#[async_trait]
impl Policy for Pinned {
    async fn authorize(&self, request: PolicyRequest<'_>) -> Result<Option<Grant>, PolicyError> {
        Ok((request.root == self.0).then(|| Grant {
            length: self.1,
            intervals: std::iter::once(0..self.1).collect(),
            principal: "fixture".into(),
            expires_at: tokio::time::Instant::now() + Duration::from_secs(10),
        }))
    }
}

#[tokio::test]
async fn http_proofs_match_the_full_matrix() {
    use axum::{body::Body, http::Request};
    use http_body_util::BodyExt;
    use mjolnir_blob_door::{gateway::*, hash_to_base58};
    use mjolnir_blob_transfer::{decode_range, GroupSink, Pin, SinkReject};
    use tower::ServiceExt;
    struct Sink(u64, Vec<u8>);
    impl GroupSink for Sink {
        fn write_group(&mut self, offset: u64, data: &[u8]) -> Result<(), SinkReject> {
            assert_eq!(offset, self.0 + self.1.len() as u64);
            self.1.extend_from_slice(data);
            Ok(())
        }
    }
    for v in positive_vectors() {
        let data = object_bytes(v.len);
        let expected = encode_proof(&data, v.start, v.end).unwrap();
        assert_eq!(
            mjolnir_blob_door::proof_stream::encoded_length(v.len as u64, v.start..v.end).unwrap(),
            expected.body.len() as u64
        );
        let index = derive(&data).index;
        let source = Origin::of(data.clone(), index);
        let app = router(
            source.clone(),
            Arc::new(VerifiedProofs),
            Some(Arc::new(Pinned(expected.root, v.len as u64))),
        );
        let url = format!(
            "/storage/proof/v1/b3/{}?length={}&start={}&end={}",
            hash_to_base58(&expected.root),
            v.len,
            v.start,
            v.end
        );
        for method in ["HEAD", "GET"] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method(method)
                        .uri(&url)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), 200, "{}", v.name);
            assert_eq!(
                response.headers()["content-length"],
                expected.body.len().to_string()
            );
            let body = response.into_body().collect().await.unwrap().to_bytes();
            if method == "HEAD" {
                assert!(body.is_empty());
                assert!(source.blob_reads().is_empty());
            } else {
                assert_eq!(body.as_ref(), expected.body.as_slice(), "{}", v.name);
                let mut sink = Sink(v.start, Vec::new());
                decode_range(
                    &Pin {
                        root: expected.root,
                        len: v.len as u64,
                    },
                    v.start,
                    v.end,
                    body.as_ref(),
                    &mut sink,
                )
                .unwrap();
                assert_eq!(
                    sink.1,
                    &data[v.start as usize..v.len.min(v.end as usize)],
                    "{}",
                    v.name
                );
            }
        }
        // Cross a real HTTP/1.1 socket with the standalone consumer. This
        // catches header, status and framing drift that body comparison misses.
        use axum::serve::Listener;
        use mjolnir_blob_door::gateway_listener::GatewayListener;
        use mjolnir_blob_http::HttpSource;
        use mjolnir_blob_transfer::{Interval, WireBudget};
        let listener = GatewayListener::bind("127.0.0.1:0".parse().unwrap())
            .await
            .unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        tokio::task::spawn_blocking(move || {
            let client = HttpSource::loopback_fixture(&origin, Duration::from_secs(5)).unwrap();
            let pin = Pin {
                root: expected.root,
                len: v.len as u64,
            };
            let window = Interval::new(v.start, v.end.min(pin.len)).unwrap();
            let budget = WireBudget::new(expected.body.len() as u64);
            let mut sink = Sink(v.start, Vec::new());
            client.fetch(&pin, window, &budget, &mut sink).unwrap();
            assert_eq!(budget.charged(), expected.body.len() as u64);
            assert_eq!(budget.reserved(), 0);
            assert_eq!(sink.1, &data[v.start as usize..window.end as usize]);
        })
        .await
        .unwrap();
        server.abort();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires MJOLNIR_BLOB_CLI pointing to a built command"]
async fn real_cli_across_gateway() {
    use axum::serve::Listener;
    use mjolnir_blob_door::{
        gateway::{router, VerifiedProofs},
        gateway_listener::GatewayListener,
        hash_to_base58,
    };
    let exe = std::env::var_os("MJOLNIR_BLOB_CLI").expect("set MJOLNIR_BLOB_CLI");
    let bytes = object_bytes(MAX_INTERVAL as usize + 789);
    let derived = derive(&bytes);
    let source = Origin::of(bytes.clone(), derived.index);
    let app = router(
        source.clone(),
        Arc::new(VerifiedProofs),
        Some(Arc::new(Pinned(derived.root, bytes.len() as u64))),
    );
    let listener = GatewayListener::bind("127.0.0.1:0".parse().unwrap())
        .await
        .unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let dir = tempfile::tempdir().unwrap();
    for partial in [false, true] {
        let dest = dir.path().join(if partial { "slice" } else { "full" });
        let mut command = std::process::Command::new(&exe);
        command
            .args([
                "fetch",
                "--root",
                &hash_to_base58(&derived.root),
                "--length",
                &bytes.len().to_string(),
                "--origin",
                &origin,
                "--allow-loopback-fixture",
                "--wire-budget",
                "40000000",
                "--output",
            ])
            .arg(&dest);
        if partial {
            command.args(["--range", "16384:32768"]);
        }
        let result = tokio::task::spawn_blocking(move || command.output().unwrap())
            .await
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(
            std::fs::read(dest).unwrap().as_slice(),
            if partial {
                &bytes[16384..32768]
            } else {
                &bytes[..]
            }
        );
    }
    assert_eq!(
        source.blob_reads(),
        vec![
            0..MAX_INTERVAL,
            MAX_INTERVAL..bytes.len() as u64,
            16384..32768
        ]
    );
    server.abort();
}
