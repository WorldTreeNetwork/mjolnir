// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 World Tree Network Foundation and the Mjolnir contributors

use std::{
    io,
    ops::Range,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use async_trait::async_trait;
use axum::{
    body::Body,
    http::{Request, StatusCode},
    response::Response,
    Router,
};
use bytes::Bytes;
use futures_util::stream;
use http_body_util::BodyExt;
use mjolnir_blob_door::{
    gateway::{
        router, Grant, Operation, Policy, PolicyError, PolicyRequest, ProofError, ProofProvider,
        Representation,
    },
    hash_to_base58,
    proof::GROUP,
    store::RangeSource,
    BlobStream, StoreError,
};
use tokio::time::Instant;
use tower::ServiceExt;

const ROOT: [u8; 32] = [42; 32];
const LEN: u64 = GROUP + 5;

fn raw_path(root: &[u8; 32]) -> String {
    format!("/storage/blob/b3/{}", hash_to_base58(root))
}

fn proof_path(query: &str) -> String {
    format!("/storage/proof/v1/b3/{}?{query}", hash_to_base58(&ROOT))
}

#[derive(Default)]
struct Source {
    reads: Mutex<Vec<Range<u64>>>,
    missing: bool,
    polls: Arc<AtomicUsize>,
    fail_late: bool,
}

#[async_trait]
impl RangeSource for Source {
    async fn read_raw(
        &self,
        root: &[u8; 32],
        len: u64,
        range: Range<u64>,
    ) -> Result<BlobStream, StoreError> {
        assert_eq!(*root, ROOT);
        assert!(range.end <= len);
        self.reads.lock().unwrap().push(range.clone());
        if self.missing {
            return Err(StoreError::NotFound);
        }
        let polls = self.polls.clone();
        let fail_late = self.fail_late;
        let mut next = range.start;
        Ok(Box::pin(stream::poll_fn(move |_| {
            polls.fetch_add(1, Ordering::Relaxed);
            std::task::Poll::Ready(if next == range.end {
                None
            } else if fail_late && next > range.start {
                Some(Err(io::Error::other("internal storage detail")))
            } else {
                let end = range.end.min(next + 64 * 1024);
                let data = (next..end)
                    .map(|offset| (offset % 251) as u8)
                    .collect::<Vec<_>>();
                next = end;
                Some(Ok(Bytes::from(data)))
            })
        })))
    }

    async fn read_blob(
        &self,
        _: &[u8; 32],
        _: u64,
        _: Range<u64>,
    ) -> Result<BlobStream, StoreError> {
        panic!("the gateway fixture proof provider owns data reads")
    }

    async fn read_index(
        &self,
        _: &[u8; 32],
        _: u64,
        _: Range<u64>,
    ) -> Result<BlobStream, StoreError> {
        panic!("the gateway fixture proof provider owns index reads")
    }
}

/// A deterministic grant keyed by an exact credential and root. The fixture
/// also verifies which operation and representation the router asked to use.
struct FixtureGrant {
    len: u64,
    intervals: Vec<Range<u64>>,
    expires: Instant,
    operation: Option<Operation>,
    representation: Option<Representation>,
}

impl FixtureGrant {
    fn new(len: u64, range: Range<u64>) -> Self {
        Self {
            len,
            intervals: vec![range],
            expires: Instant::now() + Duration::from_secs(60),
            operation: None,
            representation: None,
        }
    }
}

#[async_trait]
impl Policy for FixtureGrant {
    async fn authorize(&self, request: PolicyRequest<'_>) -> Result<Option<Grant>, PolicyError> {
        let principal = match request.headers.get("authorization").map(|v| v.as_bytes()) {
            Some(b"Fixture alice") => "alice",
            Some(b"Fixture bob") => "bob",
            Some(value) if value.starts_with(b"Fixture client-") => {
                std::str::from_utf8(value).unwrap()
            }
            _ => return Ok(None),
        };
        if request.root != ROOT
            || self
                .operation
                .is_some_and(|expected| expected != request.operation)
            || self
                .representation
                .is_some_and(|expected| expected != request.representation)
        {
            return Ok(None);
        }
        assert_eq!(
            request.proof.is_some(),
            request.representation == Representation::Proof
        );
        Ok(Some(Grant {
            length: self.len,
            intervals: self.intervals.clone(),
            principal: principal.into(),
            expires_at: self.expires,
        }))
    }
}

#[derive(Default)]
struct Proof {
    calls: Mutex<Vec<(u64, Range<u64>, bool)>>,
    error: Option<ProofError>,
    fail_late: bool,
}

#[async_trait]
impl ProofProvider for Proof {
    async fn prepare(
        &self,
        _: Arc<dyn RangeSource>,
        root: [u8; 32],
        len: u64,
        interval: Range<u64>,
        head: bool,
    ) -> Result<(u64, BlobStream), ProofError> {
        assert_eq!(root, ROOT);
        self.calls.lock().unwrap().push((len, interval, head));
        if let Some(error) = self.error {
            return Err(error);
        }
        if head {
            return Ok((
                3,
                Box::pin(stream::poll_fn(|_| panic!("HEAD polled proof body"))),
            ));
        }
        let end = if self.fail_late {
            Err(io::Error::other("third group verification failed"))
        } else {
            Ok(Bytes::from_static(b"bc"))
        };
        Ok((
            3,
            Box::pin(stream::iter([Ok(Bytes::from_static(b"a")), end])),
        ))
    }
}

fn app(source: Arc<Source>, grant: FixtureGrant) -> Router {
    router(source, Arc::new(Proof::default()), Some(Arc::new(grant)))
}

async fn send(router: &Router, method: &str, path: &str, headers: &[(&str, &str)]) -> Response {
    let mut request = Request::builder().method(method).uri(path);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    router
        .clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap()
}

const AUTH: (&str, &str) = ("authorization", "Fixture alice");

async fn body(response: Response) -> Bytes {
    response.into_body().collect().await.unwrap().to_bytes()
}

#[tokio::test]
async fn deny_by_default_and_hide_missing_objects() {
    let source = Arc::new(Source::default());
    let proof = Arc::new(Proof::default());
    let denied_app = router(source.clone(), proof.clone(), None);
    for method in ["GET", "HEAD"] {
        let missing_source = Arc::new(Source {
            missing: true,
            ..Source::default()
        });
        let allowed = app(missing_source, FixtureGrant::new(LEN, 0..LEN));
        // A live policy must withhold grants for absent metadata-only objects.
        let absent = if method == "GET" {
            send(&allowed, method, &raw_path(&ROOT), &[AUTH]).await
        } else {
            send(&denied_app, method, &raw_path(&ROOT), &[]).await
        };
        assert_eq!(absent.status(), StatusCode::NOT_FOUND);
        let headers = absent.headers().clone();
        let absent_body = body(absent).await;
        for index in 0..4 {
            for path in [
                raw_path(&[index; 32]),
                format!(
                    "/storage/proof/v1/b3/{}?length={LEN}&start=0&end={GROUP}",
                    hash_to_base58(&[index; 32])
                ),
            ] {
                let denied = send(&denied_app, method, &path, &[AUTH]).await;
                assert_eq!(denied.status(), StatusCode::NOT_FOUND);
                assert_eq!(denied.headers(), &headers);
                assert_eq!(body(denied).await, absent_body);
            }
        }
    }
    assert!(source.reads.lock().unwrap().is_empty());
    assert!(proof.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn raw_range_rules_and_metadata() {
    let source = Arc::new(Source::default());
    let app = app(source.clone(), FixtureGrant::new(LEN, 0..LEN));
    let path = raw_path(&ROOT);
    let etag = format!("\"b3-{}\"", hash_to_base58(&ROOT));

    for (range, interval) in [
        ("bytes=0-0", 0..1),
        ("bytes=16384-", GROUP..LEN),
        ("bytes=-5", GROUP..LEN),
        ("bytes=16384-18446744073709551616", GROUP..LEN),
        ("bytes=-99999", 0..LEN),
    ] {
        let response = send(
            &app,
            "GET",
            &path,
            &[AUTH, ("range", range), ("if-range", &etag)],
        )
        .await;
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        let headers = response.headers();
        assert_eq!(headers["accept-ranges"], "bytes");
        assert_eq!(headers["etag"], etag);
        assert_eq!(
            headers["content-length"],
            (interval.end - interval.start).to_string()
        );
        assert_eq!(
            headers["content-range"],
            format!("bytes {}-{}/{LEN}", interval.start, interval.end - 1)
        );
        assert!(!headers.contains_key("content-encoding"));
        assert_eq!(
            body(response).await.as_ref(),
            interval.map(|i| (i % 251) as u8).collect::<Vec<_>>()
        );
    }

    for range in ["bytes=16389-", "bytes=-0", "bytes=18446744073709551616-"] {
        let response = send(&app, "GET", &path, &[AUTH, ("range", range)]).await;
        assert_eq!(response.status(), StatusCode::RANGE_NOT_SATISFIABLE);
        assert_eq!(
            response.headers()["content-range"],
            format!("bytes */{LEN}")
        );
        assert_eq!(body(response).await, "range");
    }

    for range in ["items=0-1", "bytes=0-1,2-3", "bytes=10-2", "broken"] {
        let response = send(&app, "GET", &path, &[AUTH, ("range", range)]).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(body(response).await.len(), LEN as usize);
    }

    let head = send(&app, "HEAD", &path, &[AUTH, ("range", "bytes=0-9")]).await;
    assert_eq!(head.status(), StatusCode::OK);
    assert_eq!(head.headers()["content-length"], LEN.to_string());
    assert!(body(head).await.is_empty());
    assert_eq!(source.reads.lock().unwrap().len(), 9);
}

#[tokio::test]
async fn fallback_and_conditional_headers_follow_authorization() {
    let source = Arc::new(Source::default());
    let path = raw_path(&ROOT);
    let etag = format!("\"b3-{}\"", hash_to_base58(&ROOT));
    let weak = format!("W/{etag}");
    let restricted = app(source.clone(), FixtureGrant::new(LEN, 0..GROUP));
    for headers in [
        vec![AUTH, ("range", "bytes=0-3"), ("if-range", "\"stale\"")],
        vec![AUTH, ("range", "bytes=0-3"), ("if-range", &weak)],
        vec![
            AUTH,
            ("range", "bytes=0-3"),
            ("if-range", &etag),
            ("if-range", &etag),
        ],
        vec![AUTH, ("range", "bytes=0-3"), ("range", "bytes=0-3")],
        vec![AUTH, ("range", "bytes=-0")],
        vec![AUTH, ("if-none-match", "*")],
    ] {
        let response = send(&restricted, "GET", &path, &headers).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert!(!response.headers().contains_key("etag"));
        assert!(!response.headers().contains_key("content-range"));
    }
    assert_eq!(
        send(&restricted, "HEAD", &path, &[AUTH, ("range", "bytes=0-3")])
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    assert!(source.reads.lock().unwrap().is_empty());
    let partial = send(&restricted, "GET", &path, &[AUTH, ("range", "bytes=0-3")]).await;
    assert_eq!(partial.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(body(partial).await.len(), 4);

    let full = app(source.clone(), FixtureGrant::new(LEN, 0..LEN));
    let response = send(
        &full,
        "GET",
        &path,
        &[AUTH, ("range", "bytes=0-3"), ("if-range", &weak)],
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(body(response).await.len(), LEN as usize);
    let response = send(
        &full,
        "GET",
        &path,
        &[AUTH, ("if-match", &weak), ("if-none-match", "*")],
    )
    .await;
    assert_eq!(response.status(), StatusCode::PRECONDITION_FAILED);
    let tags = format!("\"unrelated,tag\", {weak}");
    let response = send(
        &full,
        "GET",
        &path,
        &[AUTH, ("if-match", &etag), ("if-none-match", &tags)],
    )
    .await;
    assert_eq!(response.status(), StatusCode::NOT_MODIFIED);
    assert!(body(response).await.is_empty());
    assert_eq!(source.reads.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn empty_suffix_falls_back_without_origin_access() {
    let source = Arc::new(Source::default());
    let app = app(source.clone(), FixtureGrant::new(0, 0..0));
    let path = raw_path(&ROOT);
    let response = send(&app, "GET", &path, &[AUTH, ("range", "bytes=-1")]).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["content-length"], "0");
    assert!(body(response).await.is_empty());
    let response = send(&app, "GET", &path, &[AUTH, ("range", "bytes=-0")]).await;
    assert_eq!(response.status(), StatusCode::RANGE_NOT_SATISFIABLE);
    assert_eq!(response.headers()["content-range"], "bytes */0");
    assert!(source.reads.lock().unwrap().is_empty());
}

#[tokio::test]
async fn proof_metadata_and_clipped_interval() {
    let proof = Arc::new(Proof::default());
    let app = router(
        Arc::new(Source::default()),
        proof.clone(),
        Some(Arc::new(FixtureGrant::new(LEN, GROUP..LEN))),
    );
    let hash = hash_to_base58(&ROOT);
    for method in ["GET", "HEAD"] {
        let response = send(
            &app,
            method,
            &proof_path(&format!("end=32768&length={LEN}&start={GROUP}")),
            &[AUTH, ("range", "bytes=-0")],
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let headers = response.headers();
        assert_eq!(
            headers["content-type"],
            "application/vnd.mjolnir.bao-g16-v1"
        );
        assert_eq!(headers["content-length"], "3");
        assert_eq!(headers["mjolnir-blob-root"], hash);
        assert_eq!(headers["mjolnir-blob-length"], LEN.to_string());
        assert_eq!(headers["mjolnir-blob-interval"], format!("{GROUP}-{LEN}"));
        assert_eq!(
            headers["etag"],
            format!("\"bao-g16-v1:{hash}:{LEN}:{GROUP}-{LEN}\"")
        );
        assert_eq!(headers["accept-ranges"], "none");
        assert_eq!(headers["cache-control"], "private, no-store, no-transform");
        assert!(!headers.contains_key("content-encoding"));
        assert_eq!(
            body(response).await,
            if method == "HEAD" { "" } else { "abc" }
        );
    }
    assert_eq!(
        *proof.calls.lock().unwrap(),
        [(LEN, GROUP..LEN, false), (LEN, GROUP..LEN, true)]
    );
}

#[tokio::test]
async fn proof_validation_and_read_only_routes() {
    let len = 32 * 1024 * 1024;
    let proof = Arc::new(Proof::default());
    let source = Arc::new(Source::default());
    let app = router(
        source.clone(),
        proof.clone(),
        Some(Arc::new(FixtureGrant::new(len, 0..len))),
    );
    for query in [
        "".into(),
        "length=00&start=0&end=0".into(),
        "length=+0&start=0&end=0".into(),
        "length=18446744073709551616&start=0&end=0".into(),
        format!("length={len}&start=0&start=0&end={GROUP}"),
        format!("length={len}&start=0&end={GROUP}&extra=1"),
        format!("length={len}&start=1&end={GROUP}"),
        format!("length={len}&start=0&end=16385"),
        format!("length={len}&start={len}&end={len}"),
    ] {
        let response = send(&app, "GET", &proof_path(&query), &[AUTH]).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{query}");
    }
    for (query, status) in [
        (
            format!("length={}&start=0&end={GROUP}", len - 1),
            StatusCode::CONFLICT,
        ),
        (
            format!("length={len}&start=0&end={len}"),
            StatusCode::PAYLOAD_TOO_LARGE,
        ),
    ] {
        assert_eq!(
            send(&app, "GET", &proof_path(&query), &[AUTH])
                .await
                .status(),
            status
        );
    }
    let path = raw_path(&ROOT);
    for method in ["PUT", "POST", "DELETE"] {
        for path in [&path, &proof_path("length=0&start=0&end=0")] {
            assert_eq!(
                send(&app, method, path, &[AUTH]).await.status(),
                StatusCode::METHOD_NOT_ALLOWED
            );
        }
    }
    for path in [
        format!("{path}.obao"),
        "/storage/blob/b3/..%2Fsecret".into(),
        format!("/proof/v1/b3/{}.obao", hash_to_base58(&ROOT)),
    ] {
        assert!(send(&app, "GET", &path, &[AUTH])
            .await
            .status()
            .is_client_error());
    }
    assert!(source.reads.lock().unwrap().is_empty());
    assert!(proof.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn proof_cannot_fill_gaps_in_the_grant() {
    let source = Arc::new(Source::default());
    let proof = Arc::new(Proof::default());
    let mut grant = FixtureGrant::new(LEN, 0..GROUP - 1);
    grant.intervals.push(GROUP..LEN);
    let app = router(source.clone(), proof.clone(), Some(Arc::new(grant)));
    let full = proof_path(&format!("length={LEN}&start=0&end=32768"));
    for method in ["GET", "HEAD"] {
        let response = send(&app, method, &full, &[AUTH]).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert!(!response.headers().contains_key("mjolnir-blob-length"));
    }
    assert!(proof.calls.lock().unwrap().is_empty());
    assert!(source.reads.lock().unwrap().is_empty());
}

#[tokio::test]
async fn proof_errors_and_late_failure() {
    let path = proof_path(&format!("length={LEN}&start=0&end={LEN}"));
    for (error, status, code) in [
        (ProofError::Invalid, StatusCode::BAD_REQUEST, "bad-request"),
        (
            ProofError::Unavailable,
            StatusCode::SERVICE_UNAVAILABLE,
            "proof-unavailable",
        ),
        (ProofError::Origin, StatusCode::BAD_GATEWAY, "origin"),
        (
            ProofError::Timeout,
            StatusCode::GATEWAY_TIMEOUT,
            "origin-timeout",
        ),
    ] {
        let app = router(
            Arc::new(Source::default()),
            Arc::new(Proof {
                error: Some(error),
                ..Proof::default()
            }),
            Some(Arc::new(FixtureGrant::new(LEN, 0..LEN))),
        );
        let response = send(&app, "GET", &path, &[AUTH]).await;
        assert_eq!(response.status(), status);
        assert_eq!(body(response).await, code);
    }
    let app = router(
        Arc::new(Source::default()),
        Arc::new(Proof {
            fail_late: true,
            ..Proof::default()
        }),
        Some(Arc::new(FixtureGrant::new(LEN, 0..LEN))),
    );
    let response = send(&app, "GET", &path, &[AUTH]).await;
    assert_eq!(response.status(), StatusCode::OK);
    let mut stream = response.into_body();
    assert_eq!(
        stream.frame().await.unwrap().unwrap().into_data().unwrap(),
        "a"
    );
    assert!(stream.frame().await.unwrap().is_err());
    assert!(stream.frame().await.is_none());
}

struct FailedPolicy;

#[async_trait]
impl Policy for FailedPolicy {
    async fn authorize(&self, request: PolicyRequest<'_>) -> Result<Option<Grant>, PolicyError> {
        if request.headers.contains_key("x-wait") {
            std::future::pending().await
        } else {
            Err(PolicyError)
        }
    }
}

#[tokio::test]
async fn policy_errors_deadlines_expiry_and_scope_fail_closed() {
    let source = Arc::new(Source::default());
    let proof = Arc::new(Proof::default());
    let failed = router(source.clone(), proof.clone(), Some(Arc::new(FailedPolicy)));
    let path = raw_path(&ROOT);
    for headers in [vec![AUTH], vec![AUTH, ("x-wait", "yes")]] {
        let response = tokio::time::timeout(
            Duration::from_secs(4),
            send(&failed, "GET", &path, &headers),
        )
        .await
        .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert_eq!(body(response).await, "not-found");
    }
    let mut grant = FixtureGrant::new(LEN, 0..LEN);
    grant.expires = Instant::now();
    let expired = app(source.clone(), grant);
    assert_eq!(
        send(&expired, "GET", &path, &[AUTH]).await.status(),
        StatusCode::NOT_FOUND
    );

    let mut scoped = FixtureGrant::new(LEN, 0..LEN);
    scoped.operation = Some(Operation::Head);
    scoped.representation = Some(Representation::Raw);
    let scoped = router(source.clone(), proof.clone(), Some(Arc::new(scoped)));
    assert_eq!(
        send(&scoped, "GET", &path, &[AUTH]).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send(&scoped, "HEAD", &path, &[AUTH]).await.status(),
        StatusCode::OK
    );
    assert_eq!(
        send(
            &scoped,
            "HEAD",
            &proof_path(&format!("length={LEN}&start=0&end={LEN}")),
            &[AUTH]
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
    assert!(source.reads.lock().unwrap().is_empty());
    assert!(proof.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn large_raw_reads_are_pull_driven_and_fail_short() {
    let len = 8 * 1024 * 1024 * 1024;
    let source = Arc::new(Source {
        fail_late: true,
        ..Source::default()
    });
    let app = app(source.clone(), FixtureGrant::new(len, 0..len));
    let path = raw_path(&ROOT);
    let response = send(
        &app,
        "GET",
        &path,
        &[AUTH, ("range", "bytes=1048576-2097151")],
    )
    .await;
    assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(response.headers()["content-length"], "1048576");
    assert_eq!(source.polls.load(Ordering::Relaxed), 1);
    assert_eq!(
        source.reads.lock().unwrap().as_slice(),
        std::slice::from_ref(&(1048576..2097152))
    );
    let mut body = response.into_body();
    assert_eq!(
        body.frame()
            .await
            .unwrap()
            .unwrap()
            .into_data()
            .unwrap()
            .len(),
        64 * 1024
    );
    assert_eq!(source.polls.load(Ordering::Relaxed), 1);
    assert!(body.frame().await.unwrap().is_err());
    assert!(body.frame().await.is_none());
}

#[tokio::test]
async fn per_principal_and_global_slots_release_on_drop() {
    let source = Arc::new(Source::default());
    let app = app(source.clone(), FixtureGrant::new(LEN, 0..LEN));
    let path = raw_path(&ROOT);
    let mut active = Vec::new();
    for _ in 0..4 {
        let response = send(&app, "GET", &path, &[AUTH]).await;
        assert_eq!(response.status(), StatusCode::OK);
        active.push(response);
    }
    let response = send(&app, "GET", &path, &[AUTH]).await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body(response).await, "busy");
    assert_eq!(source.reads.lock().unwrap().len(), 4);

    for client in 4..32 {
        let credential = format!("Fixture client-{client}");
        let response = send(&app, "GET", &path, &[("authorization", &credential)]).await;
        assert_eq!(response.status(), StatusCode::OK);
        active.push(response);
    }
    let bob = [("authorization", "Fixture bob")];
    assert_eq!(
        send(&app, "GET", &path, &bob).await.status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(source.reads.lock().unwrap().len(), 32);
    drop(active);
    for _ in 0..33 {
        let response = send(&app, "GET", &path, &bob).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(body(response).await.len(), LEN as usize);
    }
}

#[tokio::test]
async fn expired_grant_stops_an_open_stream() {
    let source = Arc::new(Source::default());
    let len = 256 * 1024;
    let mut grant = FixtureGrant::new(len, 0..len);
    grant.expires = Instant::now() + Duration::from_millis(250);
    let expires = grant.expires;
    let app = app(source.clone(), grant);
    let response = send(&app, "GET", &raw_path(&ROOT), &[AUTH]).await;
    assert_eq!(response.status(), StatusCode::OK);
    let mut stream = response.into_body();
    assert!(stream.frame().await.unwrap().is_ok());
    tokio::time::sleep_until(expires).await;
    assert!(stream.frame().await.unwrap().is_err());
    assert_eq!(source.polls.load(Ordering::Relaxed), 1);
}
