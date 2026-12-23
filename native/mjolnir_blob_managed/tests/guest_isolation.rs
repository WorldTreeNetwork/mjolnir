// SPDX-License-Identifier: AGPL-3.0-or-later

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use async_trait::async_trait;
use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use axum::Router;
use mjolnir_blob_door::proof::index_key;
use mjolnir_blob_door::store::{object_key, outboard_key};
use mjolnir_blob_door::{
    blake3_bytes, hash_to_base58, router, AppState, BlobStream, CanonicalStore, DiskCache,
    MemoryStore, StoreError,
};
use tower::ServiceExt;

#[derive(Default)]
struct CountingStore {
    inner: MemoryStore,
    calls: AtomicUsize,
}

#[async_trait]
impl CanonicalStore for CountingStore {
    async fn get(&self, key: &str) -> Result<Vec<u8>, StoreError> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        self.inner.get(key).await
    }

    async fn get_stream(&self, key: &str) -> Result<(u64, BlobStream), StoreError> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        self.inner.get_stream(key).await
    }

    async fn head(&self, key: &str) -> Result<u64, StoreError> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        self.inner.head(key).await
    }

    async fn put(&self, key: &str, bytes: Vec<u8>) -> Result<(), StoreError> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        self.inner.put(key, bytes).await
    }

    async fn put_path(&self, key: &str, path: &Path) -> Result<(), StoreError> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        self.inner.put_path(key, path).await
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Reply {
    status: StatusCode,
    headers: axum::http::HeaderMap,
    body: Vec<u8>,
}

async fn call(app: &Router, method: &str, path: &str, body: &[u8]) -> Reply {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .body(Body::from(body.to_vec()))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let (parts, body) = response.into_parts();
    Reply {
        status: parts.status,
        headers: parts.headers,
        body: to_bytes(body, 64 << 10).await.unwrap().to_vec(),
    }
}

async fn guests_share_objects(writer: &Router, reader: &Router, body: &[u8]) {
    let hash = hash_to_base58(&blake3_bytes(body));
    let uri = format!("/storage/blob/b3/{hash}");
    let sidecar = format!("{uri}.obao");
    assert_eq!(call(writer, "PUT", &uri, b"wrong").await.status, 400);
    assert_eq!(call(writer, "PUT", &uri, body).await.status, 201);
    let head = call(reader, "HEAD", &uri, b"").await;
    assert_eq!(head.status, 200);
    assert_eq!(head.headers["content-length"], body.len().to_string());
    assert!(head.body.is_empty());
    let get = call(reader, "GET", &uri, b"").await;
    assert_eq!(get.status, 200);
    assert_eq!(get.body, body);
    assert_eq!(call(writer, "PUT", &uri, body).await.status, 200);

    let false_outboard = b"unverified guest sidecar";
    assert_eq!(
        call(writer, "PUT", &sidecar, false_outboard).await.status,
        201
    );
    let sidecar_get = call(reader, "GET", &sidecar, b"").await;
    assert_eq!(sidecar_get.status, 200);
    assert_eq!(sidecar_get.body, false_outboard);
    assert_eq!(call(reader, "HEAD", &sidecar, b"").await.status, 405);
    assert_eq!(
        call(writer, "PUT", &sidecar, false_outboard).await.status,
        200
    );
    assert_eq!(
        call(writer, "PUT", &format!("/ingest/v1/objects/{hash}"), body)
            .await
            .status,
        404
    );
}

#[tokio::test]
async fn legacy_two_guest_regression() {
    let root = tempfile::tempdir().unwrap();
    let app = router(AppState {
        store: Arc::new(MemoryStore::new()),
        cache: Arc::new(DiskCache::open(root.path().into(), 8192).await.unwrap()),
        max_bytes: 8192,
    });
    guests_share_objects(&app, &app.clone(), b"guest baseline").await;
}

mod common;

#[tokio::test]
async fn guest_requests_cannot_observe_or_change_managed_storage() {
    let fixture = common::Fixture::new();
    let managed = fixture.open().await.unwrap();
    let managed_store = CountingStore::default();
    let guest_store = Arc::new(CountingStore::default());
    let guest_cache = Arc::new(
        DiskCache::open(fixture.paths.join("guest"), 8192)
            .await
            .unwrap(),
    );
    let writer = router(AppState {
        store: guest_store.clone(),
        cache: guest_cache.clone(),
        max_bytes: 64 << 10,
    });
    let reader = writer.clone();

    let cache_access_marker = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
    for body in [b"managed cold".as_slice(), b"managed cached".as_slice()] {
        let root = blake3_bytes(body);
        let hash = hash_to_base58(&root);
        let uri = format!("/storage/blob/b3/{hash}");
        let absent = format!(
            "/storage/blob/b3/{}",
            hash_to_base58(&blake3_bytes(b"missing"))
        );
        let object = object_key(&hash);
        let index = index_key(&root);
        let sidecar = outboard_key(&hash);
        let managed_index = b"managed protected index".to_vec();
        let managed_sidecar = b"managed sidecar sentinel".to_vec();

        managed_store
            .inner
            .put(&object, body.to_vec())
            .await
            .unwrap();
        managed_store
            .inner
            .put(&index, managed_index.clone())
            .await
            .unwrap();
        managed_store
            .inner
            .put(&sidecar, managed_sidecar.clone())
            .await
            .unwrap();

        let cached = body == b"managed cached";
        if cached {
            use tokio::io::AsyncWriteExt;
            for (obao, bytes) in [(false, body), (true, managed_sidecar.as_slice())] {
                let mut incoming = managed.cache().create_incoming().await.unwrap();
                incoming.file().write_all(bytes).await.unwrap();
                managed
                    .cache()
                    .promote(&mut incoming, &hash, obao, bytes.len() as u64)
                    .await
                    .unwrap()
                    .unwrap();
                let object = std::fs::File::open(managed.cache().object_path(&hash, obao)).unwrap();
                object
                    .set_times(std::fs::FileTimes::new().set_accessed(cache_access_marker))
                    .unwrap();
            }
        }

        for (method, suffix, status) in [
            ("GET", "", 404),
            ("HEAD", "", 404),
            ("GET", ".obao", 404),
            ("HEAD", ".obao", 405),
        ] {
            let present_reply = call(&reader, method, &format!("{uri}{suffix}"), b"").await;
            assert_eq!(present_reply.status, status);
            assert_eq!(
                present_reply,
                call(&reader, method, &format!("{absent}{suffix}"), b"").await
            );
        }

        // The guest can upload identical bytes and its own false sidecar, with
        // the same behavior as when no managed service is initialized.
        guests_share_objects(&writer, &reader, body).await;
        assert_eq!(managed_store.calls.load(Ordering::Relaxed), 0);
        assert_eq!(managed_store.inner.get(&object).await.unwrap(), body);
        assert_eq!(
            managed_store.inner.get(&index).await.unwrap(),
            managed_index
        );
        assert_eq!(
            managed_store.inner.get(&sidecar).await.unwrap(),
            managed_sidecar
        );
        assert_eq!(guest_store.inner.get(&object).await.unwrap(), body);
        assert_eq!(
            guest_store.inner.get(&sidecar).await.unwrap(),
            b"unverified guest sidecar"
        );

        for (obao, bytes) in [(false, body), (true, managed_sidecar.as_slice())] {
            let file = managed.cache().object_path(&hash, obao);
            if cached {
                assert_eq!(
                    std::fs::metadata(&file).unwrap().accessed().unwrap(),
                    cache_access_marker
                );
                assert_eq!(std::fs::read(file).unwrap(), bytes);
            } else {
                assert!(!file.exists());
            }
        }
    }
}
