//! Index build faults: scratch reservation, failed writes, cancellation,
//! process death and duplicate PUTs. Ignored tests need the environment named
//! in `openspec/changes/add-verified-blob-downloads/evidence/index-build.md`.
mod common;

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use common::{cache_size, call, incoming_count, incoming_dir, object_count};
use futures_util::StreamExt;
use mjolnir_blob_conformance::{decode_proof, derive, object_bytes, Derived};
use mjolnir_blob_door::proof::{index_key, repair, GROUP};
use mjolnir_blob_door::proof_stream::{prepare, ProofError};
use mjolnir_blob_door::store::{object_key, RangeSource};
use mjolnir_blob_door::{
    hash_to_base58, router, AppState, BlobStream, CanonicalStore, DiskCache, StoreError,
};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio::sync::{Barrier, Semaphore};
use tokio_util::io::ReaderStream;
use tower::ServiceExt;

/// The builder limit is per process, so tests that build must not overlap.
static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Clone, Copy, PartialEq)]
enum IndexFault {
    None,
    /// The write is rejected.
    Refuse,
    /// The write reports success but stores half of the bytes.
    Truncate,
}

/// Canonical store in a directory, so it survives a killed process. Writes
/// replace a key atomically, as B2 does, and never buffer a whole file.
struct Origin {
    dir: PathBuf,
    /// Index writes wait here until the semaphore is closed.
    gate: Semaphore,
    /// Holds back the first `n` object lookups until all have missed.
    misses: Option<(AtomicUsize, Barrier)>,
    fault: Mutex<IndexFault>,
    index_writes_started: AtomicUsize,
    /// A retained copy of every index that was stored.
    index_versions: Mutex<Vec<PathBuf>>,
    /// Object streams stop progressing after this many bytes.
    stall_after: Option<u64>,
    streams_opened: AtomicUsize,
    streams_live: Arc<AtomicUsize>,
    streams_stalled: Arc<AtomicUsize>,
}

struct Live(Arc<AtomicUsize>);

impl Drop for Live {
    fn drop(&mut self) {
        self.0.fetch_sub(1, SeqCst);
    }
}

fn backend(err: impl std::fmt::Display) -> StoreError {
    StoreError::Backend(err.to_string())
}

impl Origin {
    fn new(dir: &Path) -> Self {
        std::fs::create_dir_all(dir).unwrap();
        let gate = Semaphore::new(0);
        gate.close();
        Self {
            dir: dir.to_owned(),
            gate,
            misses: None,
            fault: Mutex::new(IndexFault::None),
            index_writes_started: AtomicUsize::new(0),
            index_versions: Mutex::default(),
            stall_after: None,
            streams_opened: AtomicUsize::new(0),
            streams_live: Arc::default(),
            streams_stalled: Arc::default(),
        }
    }

    fn gated(mut self) -> Self {
        self.gate = Semaphore::new(0);
        self
    }

    fn path(&self, key: &str) -> PathBuf {
        self.dir.join(key.replace('/', "_"))
    }

    fn started(&self) -> usize {
        self.index_writes_started.load(SeqCst)
    }

    fn temporary(&self) -> PathBuf {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        self.dir.join(format!("part-{}", SEQ.fetch_add(1, SeqCst)))
    }

    async fn open(&self, key: &str) -> Result<tokio::fs::File, StoreError> {
        tokio::fs::File::open(self.path(key))
            .await
            .map_err(|_| StoreError::NotFound)
    }

    async fn span(&self, key: &str, range: std::ops::Range<u64>) -> Result<BlobStream, StoreError> {
        let mut file = self.open(key).await?;
        file.seek(std::io::SeekFrom::Start(range.start))
            .await
            .map_err(backend)?;
        Ok(Box::pin(ReaderStream::new(
            file.take(range.end - range.start),
        )))
    }
}

#[async_trait]
impl CanonicalStore for Origin {
    async fn get(&self, key: &str) -> Result<Vec<u8>, StoreError> {
        tokio::fs::read(self.path(key))
            .await
            .map_err(|_| StoreError::NotFound)
    }

    async fn get_stream(&self, key: &str) -> Result<(u64, BlobStream), StoreError> {
        let file = self.open(key).await?;
        let len = file.metadata().await.map_err(backend)?.len();
        self.streams_opened.fetch_add(1, SeqCst);
        self.streams_live.fetch_add(1, SeqCst);
        let live = Live(self.streams_live.clone());
        let stalled = self.streams_stalled.clone();
        let stall = self.stall_after;
        let mut body = ReaderStream::with_capacity(file.take(stall.unwrap_or(len)), 64 * 1024);
        Ok((
            len,
            Box::pin(async_stream::stream! {
                let _live = live;
                while let Some(chunk) = body.next().await {
                    yield chunk;
                }
                if stall.is_some() {
                    stalled.fetch_add(1, SeqCst);
                    std::future::pending::<()>().await;
                }
            }),
        ))
    }

    async fn head(&self, key: &str) -> Result<u64, StoreError> {
        let found = tokio::fs::metadata(self.path(key)).await;
        if let (Err(_), Some((left, barrier))) = (&found, &self.misses) {
            let claimed = left.fetch_update(SeqCst, SeqCst, |n| n.checked_sub(1));
            if !key.starts_with("proof/") && claimed.is_ok() {
                barrier.wait().await;
            }
        }
        found.map(|m| m.len()).map_err(|_| StoreError::NotFound)
    }

    async fn put(&self, key: &str, bytes: Vec<u8>) -> Result<(), StoreError> {
        let part = self.temporary();
        tokio::fs::write(&part, bytes).await.map_err(backend)?;
        tokio::fs::rename(part, self.path(key))
            .await
            .map_err(backend)
    }

    async fn put_path(&self, key: &str, path: &Path) -> Result<(), StoreError> {
        let part = self.temporary();
        let index = key.starts_with("proof/");
        if index {
            self.index_writes_started.fetch_add(1, SeqCst);
            let _ = self.gate.acquire().await;
        }
        let len = tokio::fs::copy(path, &part).await.map_err(backend)?;
        if index {
            let fault = *self.fault.lock().unwrap();
            match fault {
                IndexFault::None => {}
                IndexFault::Refuse => return Err(backend("injected index write failure")),
                IndexFault::Truncate => {
                    let file = std::fs::File::options().write(true).open(&part);
                    file.and_then(|f| f.set_len(len / 2)).map_err(backend)?;
                }
            }
            let version = self.temporary();
            tokio::fs::copy(&part, &version).await.map_err(backend)?;
            self.index_versions.lock().unwrap().push(version);
        }
        tokio::fs::rename(part, self.path(key))
            .await
            .map_err(backend)
    }
}

#[async_trait]
impl RangeSource for Origin {
    async fn read_blob(
        &self,
        root: &[u8; 32],
        _: u64,
        range: std::ops::Range<u64>,
    ) -> Result<BlobStream, StoreError> {
        self.span(&object_key(&hash_to_base58(root)), range).await
    }
    async fn read_raw(
        &self,
        root: &[u8; 32],
        len: u64,
        range: std::ops::Range<u64>,
    ) -> Result<BlobStream, StoreError> {
        self.read_blob(root, len, range).await
    }
    async fn read_index(
        &self,
        root: &[u8; 32],
        _: u64,
        range: std::ops::Range<u64>,
    ) -> Result<BlobStream, StoreError> {
        self.span(&index_key(root), range).await
    }
}

struct Door {
    dir: tempfile::TempDir,
    origin: Arc<Origin>,
    cache: Arc<DiskCache>,
    app: axum::Router,
}

impl Door {
    async fn new(configure: impl FnOnce(Origin) -> Origin) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let origin = Arc::new(configure(Origin::new(&dir.path().join("store"))));
        let (cache, app) = serve(&origin, dir.path()).await;
        Self {
            dir,
            origin,
            cache,
            app,
        }
    }

    async fn put(&self, object: &Derived, bytes: &[u8]) -> StatusCode {
        call(self.app.clone(), "PUT", &uri(&object.root), bytes.to_vec())
            .await
            .0
    }

    /// The object is served, the proof is refused and no scratch is left.
    async fn accepted_without_proof(&self, object: &Derived, bytes: &[u8]) {
        let got = call(self.app.clone(), "GET", &uri(&object.root), vec![]).await;
        assert_eq!(got.0, StatusCode::OK);
        assert!(got.1 == bytes);
        assert_unavailable(&self.origin, object, bytes.len()).await;
        assert_eq!(incoming_count(self.dir.path()), 0);
    }

    async fn drained(&self) {
        until("scratch removal", || incoming_count(self.dir.path()) == 0).await;
        // The permit is released just after the file is unlinked.
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn serve(origin: &Arc<Origin>, root: &Path) -> (Arc<DiskCache>, axum::Router) {
    let cache = Arc::new(DiskCache::open(root.to_owned(), 4 << 30).await.unwrap());
    let app = router(AppState {
        store: origin.clone(),
        cache: cache.clone(),
        max_bytes: 4 << 30,
    });
    (cache, app)
}

fn uri(root: &[u8; 32]) -> String {
    format!("/storage/blob/b3/{}", hash_to_base58(root))
}

async fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
}

async fn assert_unavailable(origin: &Arc<Origin>, object: &Derived, len: usize) {
    let proof = prepare(origin.clone(), object.root, len as u64, 0..GROUP, false).await;
    assert!(matches!(proof, Err(ProofError::Unavailable)));
}

/// Decode the final group, which also proves the length.
async fn assert_final_group_proves(origin: &Arc<Origin>, root: [u8; 32], len: u64) {
    let start = (len - 1) / GROUP * GROUP;
    let (_, mut stream) = prepare(origin.clone(), root, len, start..len, false)
        .await
        .unwrap();
    let mut body = Vec::new();
    while let Some(chunk) = stream.next().await {
        body.extend_from_slice(&chunk.unwrap());
    }
    let groups = decode_proof(&root, len, start, len, &body).unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].1.len() as u64, len - start);
}

#[tokio::test]
async fn failed_index_writes_leave_the_object_accepted_and_unproven() {
    let _serial = SERIAL.lock().await;
    let bytes = object_bytes(100_000);
    let object = derive(&bytes);
    for fault in [IndexFault::Refuse, IndexFault::Truncate] {
        let door = Door::new(|o| o).await;
        *door.origin.fault.lock().unwrap() = fault;
        assert_eq!(door.put(&object, &bytes).await, StatusCode::CREATED);
        until("index write", || door.origin.started() == 1).await;
        door.drained().await;
        door.accepted_without_proof(&object, &bytes).await;

        assert!(repair(&*door.origin, &door.cache, object.root, 100_000)
            .await
            .is_err());
        door.drained().await;
        door.accepted_without_proof(&object, &bytes).await;

        *door.origin.fault.lock().unwrap() = IndexFault::None;
        repair(&*door.origin, &door.cache, object.root, 100_000)
            .await
            .unwrap();
        assert_final_group_proves(&door.origin, object.root, 100_000).await;
    }
}

#[tokio::test]
async fn racing_identical_puts_write_identical_indexes_and_bounded_scratch() {
    let _serial = SERIAL.lock().await;
    const PUTS: usize = 6;
    let bytes = object_bytes(100_000);
    let object = derive(&bytes);
    let door = Door::new(|o| Origin {
        misses: Some((AtomicUsize::new(PUTS), Barrier::new(PUTS))),
        ..o.gated()
    })
    .await;

    // Every PUT misses, so every PUT creates. All must answer while the two
    // admitted builders are still held at their index write.
    let puts = futures_util::future::join_all((0..PUTS).map(|_| door.put(&object, &bytes)));
    let statuses = tokio::time::timeout(Duration::from_secs(30), puts)
        .await
        .expect("PUT waited for a builder");
    assert_eq!(statuses, [StatusCode::CREATED; PUTS]);
    until("both index writes", || door.origin.started() == 2).await;
    until("PUT bodies", || incoming_count(door.dir.path()) == 2).await;
    for entry in std::fs::read_dir(incoming_dir(door.dir.path())).unwrap() {
        let len = entry.unwrap().metadata().unwrap().len();
        assert_eq!(len, object.index.len() as u64);
    }
    assert_unavailable(&door.origin, &object, bytes.len()).await;

    door.origin.gate.close();
    until("index versions", || {
        door.origin.index_versions.lock().unwrap().len() == 2
    })
    .await;
    door.drained().await;
    let versions = door.origin.index_versions.lock().unwrap().clone();
    assert_eq!(door.origin.started(), 2);
    assert!(versions
        .iter()
        .all(|version| std::fs::read(version).unwrap() == object.index));
    assert_final_group_proves(&door.origin, object.root, 100_000).await;

    // A later duplicate neither rebuilds nor adds a version.
    assert_eq!(door.put(&object, &bytes).await, StatusCode::OK);
    assert_eq!(door.origin.started(), 2);
}

#[tokio::test]
async fn cancelled_repairs_release_scratch_origin_and_builders() {
    let _serial = SERIAL.lock().await;
    let bytes = object_bytes(1_000_000);
    let object = derive(&bytes);
    let door = Door::new(|o| Origin {
        stall_after: Some(300_000),
        ..o.gated()
    })
    .await;
    let key = object_key(&hash_to_base58(&object.root));
    door.origin.put(&key, bytes.clone()).await.unwrap();
    let start = |origin: &Arc<Origin>| {
        let (origin, cache, root) = (origin.clone(), door.cache.clone(), object.root);
        tokio::spawn(async move { repair(&*origin, &cache, root, 1_000_000).await })
    };

    // Two builders blocked in a read of an origin that never answers again.
    let stuck = [start(&door.origin), start(&door.origin)];
    until("stalled reads", || {
        door.origin.streams_stalled.load(SeqCst) == 2
    })
    .await;
    // The full index size is already on disk although the build is not done.
    for entry in std::fs::read_dir(incoming_dir(door.dir.path())).unwrap() {
        let len = entry.unwrap().metadata().unwrap().len();
        assert_eq!(len, object.index.len() as u64);
    }
    // A third is refused before it touches the disk or the origin.
    assert!(start(&door.origin).await.unwrap().is_err());
    assert_eq!(incoming_count(door.dir.path()), 2);
    assert_eq!(door.origin.streams_opened.load(SeqCst), 2);
    for repair in &stuck {
        repair.abort();
    }
    door.drained().await;
    until("origin close", || {
        door.origin.streams_live.load(SeqCst) == 0
    })
    .await;
    assert_eq!(door.origin.started(), 0);

    // Both permits are free again. This time cancel during the index write.
    let healthy = Arc::new(Origin::new(&door.origin.dir).gated());
    let held = [start(&healthy), start(&healthy)];
    until("held index writes", || healthy.started() == 2).await;
    for repair in &held {
        repair.abort();
    }
    door.drained().await;
    assert!(healthy.index_versions.lock().unwrap().is_empty());
    assert_unavailable(&healthy, &object, bytes.len()).await;

    healthy.gate.close();
    start(&healthy).await.unwrap().unwrap();
    assert_eq!(
        healthy.get(&index_key(&object.root)).await.unwrap(),
        object.index
    );
}

const KILL_DIR: &str = "BLOB_DOOR_TEST_KILL_DIR";

/// Child half of the kill test. It accepts a PUT, holds the index write, says
/// so and waits to be killed.
#[tokio::test]
#[ignore = "run by killed_between_object_and_index"]
async fn killed_child() {
    let Some(dir) = std::env::var_os(KILL_DIR).map(PathBuf::from) else {
        return;
    };
    let bytes = object_bytes(100_000);
    let object = derive(&bytes);
    let origin = Arc::new(Origin::new(&dir.join("store")).gated());
    let (_cache, app) = serve(&origin, &dir).await;
    let put = call(app, "PUT", &uri(&object.root), bytes).await;
    assert_eq!(put.0, StatusCode::CREATED);
    until("index write", || origin.started() == 1).await;
    std::fs::write(dir.join("ready"), b"").unwrap();
    std::future::pending::<()>().await;
}

#[tokio::test]
async fn killed_between_object_and_index() {
    let _serial = SERIAL.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "killed_child", "--ignored"])
        .env(KILL_DIR, dir.path())
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    until("child", || {
        assert!(child.try_wait().unwrap().is_none(), "child exited early");
        dir.path().join("ready").exists()
    })
    .await;
    child.kill().unwrap();
    assert!(!child.wait().unwrap().success());
    assert_eq!(incoming_count(dir.path()), 1, "SIGKILL runs no cleanup");

    let bytes = object_bytes(100_000);
    let object = derive(&bytes);
    let origin = Arc::new(Origin::new(&dir.path().join("store")));
    let (cache, app) = serve(&origin, dir.path()).await;
    assert_eq!(incoming_count(dir.path()), 0, "restart sweeps scratch");
    // Remove the cached copy so the read has to come from the origin.
    let cached = dir
        .path()
        .join("objects")
        .join(hash_to_base58(&object.root));
    std::fs::remove_file(cached).unwrap();
    let got = call(app.clone(), "GET", &uri(&object.root), vec![]).await;
    assert_eq!(got, (StatusCode::OK, bytes.clone()));
    assert_unavailable(&origin, &object, bytes.len()).await;

    // Neither the read nor a duplicate PUT repairs it.
    let put = call(app, "PUT", &uri(&object.root), bytes.clone()).await;
    assert_eq!(put.0, StatusCode::OK);
    assert_eq!(origin.started(), 0);
    assert_unavailable(&origin, &object, bytes.len()).await;
    repair(&*origin, &cache, object.root, 100_000)
        .await
        .unwrap();
    assert_final_group_proves(&origin, object.root, 100_000).await;
}

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Real ENOSPC. The volume must be empty, writable and between 80 and 512 MiB.
#[tokio::test]
#[ignore = "needs BLOB_DOOR_SMALL_VOLUME"]
async fn full_volume_accepts_the_object_without_an_index() {
    let Some(volume) = std::env::var_os("BLOB_DOOR_SMALL_VOLUME").map(PathBuf::from) else {
        panic!("BLOB_DOOR_SMALL_VOLUME is not set");
    };
    let _serial = SERIAL.lock().await;
    let log = Log::default();
    let writer = log.clone();
    let _subscriber = tracing::subscriber::set_default(
        tracing_subscriber::fmt()
            .with_writer(move || writer.clone())
            .finish(),
    );
    let bytes = object_bytes(64 << 20);
    let object = derive(&bytes);
    let store = tempfile::tempdir().unwrap();
    let origin = Arc::new(Origin::new(store.path()));
    let (cache, app) = serve(&origin, &volume).await;

    // Leave room for the body and half of the index.
    let mut filler = std::fs::File::create(volume.join("filler")).unwrap();
    let block = vec![0xA5; 64 * 1024];
    let mut filled = 0u64;
    let full = loop {
        match filler.write(&block) {
            Ok(n) => filled += n as u64,
            Err(e) => break e,
        }
        assert!(filled < 512 << 20, "volume is too large for this test");
    };
    assert_eq!(full.kind(), std::io::ErrorKind::StorageFull);
    let room = (bytes.len() + object.index.len() / 2) as u64;
    filler.set_len(filled - room).unwrap();
    filler.sync_all().unwrap();

    let put = call(app.clone(), "PUT", &uri(&object.root), bytes.clone()).await;
    assert_eq!(put.0, StatusCode::CREATED);
    let logged = || String::from_utf8_lossy(&log.0.lock().unwrap()).into_owned();
    until("ingest failure", || logged().contains("requires repair")).await;
    println!("ingest: {}", logged().trim());
    assert!(logged().contains("scratch reservation"));
    assert!(logged().contains("os error 28"));
    until("scratch removal", || incoming_count(&volume) == 0).await;
    assert_eq!(
        (object_count(&volume), cache_size(&volume)),
        (1, bytes.len() as u64)
    );
    assert_eq!(origin.started(), 0);
    assert_unavailable(&origin, &object, bytes.len()).await;
    let got = call(app, "GET", &uri(&object.root), vec![]).await;
    assert!(got.0 == StatusCode::OK && got.1 == bytes);

    tokio::time::sleep(Duration::from_millis(20)).await;
    let refused = repair(&*origin, &cache, object.root, bytes.len() as u64)
        .await
        .unwrap_err()
        .to_string();
    println!("repair: {refused}");
    assert!(refused.contains("scratch reservation") && refused.contains("os error 28"));
    assert_eq!(origin.streams_opened.load(SeqCst), 0, "no origin body read");
    assert_eq!(incoming_count(&volume), 0);

    // An open descriptor would keep the blocks allocated.
    drop(filler);
    std::fs::remove_file(volume.join("filler")).unwrap();
    repair(&*origin, &cache, object.root, bytes.len() as u64)
        .await
        .unwrap();
    assert!(origin.get(&index_key(&object.root)).await.unwrap() == object.index);
}

fn rss_kib() -> u64 {
    let out = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .unwrap();
    String::from_utf8(out.stdout)
        .unwrap()
        .trim()
        .parse()
        .unwrap()
}

/// Write a non-repeating object without holding it in memory.
fn generate(path: &Path, len: u64) -> [u8; 32] {
    let mut source = blake3::Hasher::new().finalize_xof();
    let mut file = std::fs::File::create(path).unwrap();
    let mut hasher = blake3::Hasher::new();
    let mut block = vec![0; 1 << 20];
    let mut left = len;
    while left > 0 {
        let n = left.min(block.len() as u64) as usize;
        source.read_exact(&mut block[..n]).unwrap();
        hasher.update(&block[..n]);
        file.write_all(&block[..n]).unwrap();
        left -= n as u64;
    }
    *hasher.finalize().as_bytes()
}

/// One measurement per process, so that the peak belongs to one mode.
/// `BLOB_DOOR_RSS_MODE` is `repair`, `repair2` or `put`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs BLOB_DOOR_RSS_MODE and BLOB_DOOR_RSS_BYTES"]
async fn builder_memory() {
    let mode = std::env::var("BLOB_DOOR_RSS_MODE").expect("BLOB_DOOR_RSS_MODE");
    let len: u64 = std::env::var("BLOB_DOOR_RSS_BYTES")
        .expect("BLOB_DOOR_RSS_BYTES")
        .parse()
        .unwrap();
    let _serial = SERIAL.lock().await;
    let door = Door::new(|o| o).await;
    let source = door.dir.path().join("source");
    let root = generate(&source, len);
    let key = object_key(&hash_to_base58(&root));
    if mode != "put" {
        std::fs::rename(&source, door.origin.path(&key)).unwrap();
    }

    let baseline = rss_kib();
    let stop = Arc::new(AtomicBool::new(false));
    let sampler = std::thread::spawn({
        let stop = stop.clone();
        move || {
            let (mut peak, mut samples) = (0, 0u32);
            while !stop.load(SeqCst) {
                peak = peak.max(rss_kib());
                samples += 1;
                std::thread::sleep(Duration::from_millis(5));
            }
            (peak, samples)
        }
    });
    let began = Instant::now();
    let once = || repair(&*door.origin, &door.cache, root, len);
    match mode.as_str() {
        "repair" => once().await.unwrap(),
        "repair2" => {
            let (a, b) = tokio::join!(once(), once());
            a.and(b).unwrap();
        }
        "put" => {
            let file = tokio::fs::File::open(&source).await.unwrap();
            let request = Request::put(uri(&root))
                .body(Body::from_stream(ReaderStream::new(file)))
                .unwrap();
            let response = door.app.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), StatusCode::CREATED);
            until("index", || {
                door.origin.index_versions.lock().unwrap().len() == 1
            })
            .await;
        }
        other => panic!("unknown mode {other}"),
    }
    let elapsed = began.elapsed();
    stop.store(true, SeqCst);
    let (peak, samples) = sampler.join().unwrap();
    let index = door.origin.head(&index_key(&root)).await.unwrap();
    assert_eq!(index, (len.div_ceil(GROUP) - 1) * 64);
    assert_final_group_proves(&door.origin, root, len).await;
    println!(
        "mode={mode} object={len} index={index} baseline_kib={baseline} peak_kib={peak} \
         growth_kib={} samples={samples} elapsed_ms={}",
        peak.saturating_sub(baseline),
        elapsed.as_millis()
    );
}
