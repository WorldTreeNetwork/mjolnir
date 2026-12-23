// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 World Tree Network Foundation and the Mjolnir contributors

use std::{
    future::Future,
    io::{self, Read},
    net::SocketAddr,
    ops::Range,
    process::{self, Command},
    sync::{
        atomic::{AtomicU64, AtomicUsize, Ordering::SeqCst},
        Arc,
    },
    time::Duration,
};

use async_trait::async_trait;
use axum::serve::Listener;
use bao_tree::{io::sync::outboard_post_order, BaoTree, BlockSize};
use bytes::Bytes;
use futures_util::future::join_all;
use mjolnir_blob_door::gateway_listener::GatewayListener;
use mjolnir_blob_door::{
    gateway::{router, Grant, Operation, Policy, PolicyError, PolicyRequest, VerifiedProofs},
    hash_to_base58,
    proof::GROUP,
    store::RangeSource,
    BlobStream, StoreError,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpSocket, TcpStream},
    time::{sleep, timeout, Instant},
};

const LEN: u64 = 16 * 1024 * 1024;
const READERS: usize = 32;
const CHUNK: u64 = 64 * 1024;
const BUDGET_KIB: u64 = 128 * 1024;
const SAMPLE: Duration = Duration::from_millis(20);
const QUIET: Duration = Duration::from_secs(1);
const PHASE_TIMEOUT: Duration = Duration::from_secs(10);

struct Generated(u64);

fn fill(start: u64, bytes: &mut [u8]) {
    for (offset, byte) in (start..).zip(bytes) {
        *byte = (offset % 251) as u8;
    }
}

impl Read for Generated {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let count = (LEN - self.0).min(buf.len() as u64) as usize;
        fill(self.0, &mut buf[..count]);
        self.0 += count as u64;
        Ok(count)
    }
}

#[derive(Default)]
struct Counters {
    started: AtomicUsize,
    active: AtomicUsize,
    produced: AtomicU64,
}

struct OpenData(Arc<Counters>);

impl Drop for OpenData {
    fn drop(&mut self) {
        self.0.active.fetch_sub(1, SeqCst);
    }
}

struct Source {
    root: [u8; 32],
    index: Bytes,
    counters: Arc<Counters>,
}

impl Source {
    fn data(&self, root: &[u8; 32], len: u64, range: Range<u64>) -> BlobStream {
        assert_eq!((*root, len, range.clone()), (self.root, LEN, 0..LEN));
        let counters = self.counters.clone();
        counters.started.fetch_add(1, SeqCst);
        counters.active.fetch_add(1, SeqCst);
        let guard = OpenData(counters.clone());
        Box::pin(async_stream::stream! {
            let _guard = guard;
            let mut offset = range.start;
            while offset < range.end {
                let count = (range.end - offset).min(CHUNK) as usize;
                let mut bytes = vec![0; count];
                fill(offset, &mut bytes);
                offset += count as u64;
                counters.produced.fetch_add(count as u64, SeqCst);
                yield Ok(Bytes::from(bytes));
            }
        })
    }
}

#[async_trait]
impl RangeSource for Source {
    async fn read_blob(
        &self,
        root: &[u8; 32],
        len: u64,
        range: Range<u64>,
    ) -> Result<BlobStream, StoreError> {
        Ok(self.data(root, len, range))
    }

    async fn read_raw(
        &self,
        root: &[u8; 32],
        len: u64,
        range: Range<u64>,
    ) -> Result<BlobStream, StoreError> {
        Ok(self.data(root, len, range))
    }

    async fn read_index(
        &self,
        root: &[u8; 32],
        len: u64,
        range: Range<u64>,
    ) -> Result<BlobStream, StoreError> {
        assert_eq!((*root, len), (self.root, LEN));
        self.counters.started.fetch_add(1, SeqCst);
        let bytes = self.index.slice(range.start as usize..range.end as usize);
        Ok(Box::pin(futures_util::stream::once(async { Ok(bytes) })))
    }
}

struct FixturePolicy([u8; 32]);

#[async_trait]
impl Policy for FixturePolicy {
    async fn authorize(&self, request: PolicyRequest<'_>) -> Result<Option<Grant>, PolicyError> {
        let principal = request
            .headers
            .get("authorization")
            .and_then(|header| header.to_str().ok())
            .and_then(|header| header.strip_prefix("Fixture "))
            .and_then(|id| id.parse::<usize>().ok())
            .filter(|&id| id <= READERS / 4);
        Ok(principal
            .filter(|_| request.root == self.0 && request.operation == Operation::Get)
            .map(|id| Grant {
                length: LEN,
                intervals: std::iter::once(0..LEN).collect(),
                principal: id.to_string(),
                expires_at: Instant::now() + Duration::from_secs(60),
            }))
    }
}

#[derive(Clone, Copy)]
enum Mix {
    Proof,
    Raw,
    Both,
}

struct Client {
    addr: SocketAddr,
    hash: String,
    mix: Mix,
}

impl Client {
    async fn open(&self, reader: usize, principal: usize) -> (TcpStream, String, Vec<u8>, bool) {
        let proof = match self.mix {
            Mix::Proof => true,
            Mix::Raw => false,
            Mix::Both => reader.is_multiple_of(2),
        };
        let hash = &self.hash;
        let (path, range) = if proof {
            (
                format!("/storage/proof/v1/b3/{hash}?length={LEN}&start=0&end={LEN}"),
                String::new(),
            )
        } else {
            (
                format!("/storage/blob/b3/{hash}"),
                format!("Range: bytes=0-{}\r\n", LEN - 1),
            )
        };
        let socket = TcpSocket::new_v4().unwrap();
        socket.set_recv_buffer_size(16 * 1024).unwrap();
        let mut socket = socket.connect(self.addr).await.unwrap();
        socket
            .write_all(
                format!(
                    "GET {path} HTTP/1.1\r\nHost: {}\r\nAuthorization: Fixture {principal}\r\n{range}Connection: close\r\n\r\n",
                    self.addr
                )
                .as_bytes(),
            )
            .await
            .unwrap();

        let mut response = Vec::new();
        let mut buffer = [0; 1024];
        let boundary = loop {
            let count = socket.read(&mut buffer).await.unwrap();
            assert!(
                count > 0 && response.len() < 4096,
                "missing response headers"
            );
            response.extend_from_slice(&buffer[..count]);
            if let Some(end) = response.windows(4).position(|w| w == b"\r\n\r\n") {
                break end + 4;
            }
        };
        let body = response.split_off(boundary);
        (socket, String::from_utf8(response).unwrap(), body, proof)
    }

    async fn wave(&self, readers: Range<usize>) -> Vec<TcpStream> {
        join_all(readers.map(|reader| async move {
            let (mut socket, headers, body, proof) = self.open(reader, reader / 4).await;
            let (status, length) = if proof {
                (200, LEN + (LEN / GROUP - 1) * 64)
            } else {
                (206, LEN)
            };
            assert!(
                headers.starts_with(&format!("HTTP/1.1 {status} ")),
                "{headers}"
            );
            assert!(
                headers
                    .lines()
                    .any(|line| line == format!("content-length: {length}")),
                "{headers}"
            );
            if body.is_empty() {
                socket.read_u8().await.unwrap();
            }
            socket
        }))
        .await
    }

    async fn assert_busy(&self, principal: usize) {
        let (mut socket, headers, mut body, _) = self.open(0, principal).await;
        assert!(headers.starts_with("HTTP/1.1 503 "), "{headers}");
        socket.read_to_end(&mut body).await.unwrap();
        assert_eq!(body, b"busy");
    }
}

fn rss_kib() -> u64 {
    let sample = Command::new("ps")
        .args(["-o", "rss=", "-p", &process::id().to_string()])
        .output()
        .expect("run ps for process RSS in KiB");
    assert!(sample.status.success(), "{:?}", sample.stderr);
    String::from_utf8(sample.stdout)
        .unwrap()
        .trim()
        .parse()
        .unwrap()
}

async fn measure<T>(peak: &mut u64, work: impl Future<Output = T>) -> T {
    tokio::pin!(work);
    let result = timeout(PHASE_TIMEOUT, async {
        loop {
            tokio::select! {
                result = &mut work => break result,
                _ = sleep(SAMPLE) => *peak = (*peak).max(rss_kib()),
            }
        }
    })
    .await
    .expect("gateway qualification phase timed out");
    *peak = (*peak).max(rss_kib());
    result
}

async fn wait_for_stall(counters: &Counters) -> u64 {
    assert_eq!(counters.active.load(SeqCst), READERS);
    let mut produced = counters.produced.load(SeqCst);
    let mut last_progress = Instant::now();
    loop {
        sleep(SAMPLE).await;
        assert_eq!(counters.active.load(SeqCst), READERS);
        let current = counters.produced.load(SeqCst);
        if current != produced {
            produced = current;
            last_progress = Instant::now();
        }
        if last_progress.elapsed() >= QUIET {
            return produced;
        }
    }
}

async fn disconnect(readers: Vec<TcpStream>, counters: &Counters) {
    drop(readers);
    while counters.active.load(SeqCst) != 0 {
        sleep(SAMPLE).await;
    }
}

async fn qualify(mix: Mix, idle: bool) {
    let mut index = Vec::new();
    let tree = BaoTree::new(LEN, BlockSize::from_chunk_log(4));
    let root = *outboard_post_order(&mut Generated(0), tree, &mut index)
        .unwrap()
        .as_bytes();
    assert_eq!(index.len() as u64, (LEN / GROUP - 1) * 64);
    let counters = Arc::new(Counters::default());
    let app = router(
        Arc::new(Source {
            root,
            index: index.into(),
            counters: counters.clone(),
        }),
        Arc::new(VerifiedProofs),
        Some(Arc::new(FixturePolicy(root))),
    );
    let listener = GatewayListener::bind("127.0.0.1:0".parse().unwrap())
        .await
        .unwrap();
    let client = Client {
        addr: listener.local_addr().unwrap(),
        hash: hash_to_base58(&root),
        mix,
    };
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let mut baseline = rss_kib();
    for _ in 0..4 {
        sleep(SAMPLE).await;
        baseline = baseline.min(rss_kib());
    }
    let mut peak = baseline;
    let mut readers = measure(&mut peak, client.wave(0..4)).await;
    let started = counters.started.load(SeqCst);
    measure(&mut peak, client.assert_busy(0)).await;
    assert_eq!(counters.started.load(SeqCst), started);
    readers.extend(measure(&mut peak, client.wave(4..READERS)).await);
    let produced = measure(&mut peak, wait_for_stall(&counters)).await;
    assert!(produced > 0 && produced < READERS as u64 * LEN);
    let started = counters.started.load(SeqCst);
    // This principal has no active response, so only the global cap can refuse it.
    measure(&mut peak, client.assert_busy(READERS / 4)).await;
    assert_eq!(counters.started.load(SeqCst), started);
    assert_eq!(counters.produced.load(SeqCst), produced);

    if idle {
        // Leave every client connected. Only the server's blocked socket
        // deadline should cancel the response before the 60s fixture grant.
        let start = Instant::now();
        timeout(Duration::from_secs(40), async {
            while counters.active.load(SeqCst) != 0 {
                sleep(SAMPLE).await;
            }
        })
        .await
        .expect("blocked clients retained gateway slots");
        eprintln!("all open sockets released after {:?}", start.elapsed());
        assert!(start.elapsed() >= Duration::from_secs(20));
        assert_eq!(readers.len(), READERS);
    }
    measure(&mut peak, disconnect(readers, &counters)).await;
    let first_cleanup = rss_kib();
    let readers = measure(&mut peak, client.wave(0..READERS)).await;
    let reproduced = measure(&mut peak, wait_for_stall(&counters)).await - produced;
    assert!(reproduced > 0 && reproduced < READERS as u64 * LEN);
    measure(&mut peak, disconnect(readers, &counters)).await;
    let cleanup = rss_kib();
    server.abort();
    assert!(server.await.unwrap_err().is_cancelled());

    let growth = peak - baseline;
    eprintln!(
        "RSS KiB baseline={baseline} peak={peak} growth={growth} first_cleanup={first_cleanup} cleanup={cleanup}; stalled data bytes={produced},{reproduced}"
    );
    assert!(
        growth <= BUDGET_KIB,
        "RSS growth {growth} KiB exceeds {BUDGET_KIB} KiB"
    );
}

// Run each case in its own process so allocator state cannot bias the baseline.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "host RSS qualification; run in isolation with --exact and --nocapture"]
async fn stalled_proof_rss() {
    qualify(Mix::Proof, false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "host RSS qualification; run in isolation with --exact and --nocapture"]
async fn stalled_raw_rss() {
    qualify(Mix::Raw, false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "host RSS qualification; run in isolation with --exact and --nocapture"]
async fn stalled_mixed_rss() {
    qualify(Mix::Both, false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "30 second production write deadline, run separately"]
async fn stalled_socket_timeout() {
    qualify(Mix::Both, true).await;
}
