// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 World Tree Network Foundation and the Mjolnir contributors

//! Holder-bound private reads for the unadopted `mjolnir/blob-use/v1` profile.
//!
//! This joins three crates and adds no cryptography. `mjolnir_blob_auth`
//! verifies the holder, `mjolnir_blob_ledger` owns revocation and spend, and
//! `mjolnir_blob_door` selects, proves and renders the response. It opens no
//! listener.
//!
//! [`router`] denies everything until it is given an adopted verifier. No
//! ordinary host build enables the qualification-only constructor.

mod admit;
mod books;
mod flight;
#[cfg(feature = "qualification")]
pub mod issuer;
mod session;
mod slots;

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime},
};

use axum::{
    body::Body,
    extract::{Request, State},
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Extension, Router,
};
use mjolnir_blob_auth::{SessionBinding, Verifier};
use mjolnir_blob_door::store::RangeSource;
use mjolnir_blob_ledger::Ledger;

pub use session::{RENEW_EVERY, STALL_LIMIT};

const CACHE_POLICY: &str = "private, no-store, no-transform";

/// Wall clock in Unix seconds. Every ledger and expiry decision uses it.
pub trait Clock: Send + Sync + 'static {
    fn unix(&self) -> u64;
}

pub struct SystemClock;

impl Clock for SystemClock {
    /// A clock before 1970 reads as the far future, so everything is expired.
    fn unix(&self) -> u64 {
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(u64::MAX, |elapsed| elapsed.as_secs())
    }
}

/// Issuer-authenticated manifest snapshots, as canonical bytes for a signed
/// digest. Runs on a blocking thread and must not read object storage, an
/// index or a cache. `None` denies.
pub trait Manifests: Send + Sync + 'static {
    fn manifest(&self, digest: &[u8; 32]) -> Option<Vec<u8>>;
}

/// Refuses every manifest grant. Single-object grants do not need one.
pub struct NoManifests;

impl Manifests for NoManifests {
    fn manifest(&self, _: &[u8; 32]) -> Option<Vec<u8>> {
        None
    }
}

pub struct PrivateReads {
    /// From the audience's route configuration, never from a client.
    pub namespace: String,
    /// Shared with whatever issues challenges on the same transport session.
    pub verifier: Arc<Verifier>,
    /// Open with `Ledger::open_existing`, after exclusive startup recovery.
    pub ledger: Ledger,
    pub manifests: Arc<dyn Manifests>,
    /// Managed private storage. Read only under a live lease.
    pub source: Arc<dyn RangeSource>,
    pub clock: Arc<dyn Clock>,
}

struct App {
    namespace: String,
    verifier: Arc<Verifier>,
    books: Arc<books::Books>,
    manifests: Arc<dyn Manifests>,
    source: Arc<dyn RangeSource>,
    clock: Arc<dyn Clock>,
    slots: slots::Slots,
    issued: Mutex<Vec<(SessionBinding, Instant)>>,
}

/// Raw and proof reads for one private audience.
///
/// The transport must insert a [`SessionBinding`] request extension that it
/// derived from the authenticated channel. A request without one is refused.
pub fn router(reads: PrivateReads) -> Router {
    Router::new()
        .route(
            "/storage/auth/v1/challenge",
            get(challenge).head(missing_head),
        )
        .route("/storage/blob/b3/{hash}", get(serve))
        .route("/storage/proof/v1/b3/{hash}", get(serve))
        .fallback(|| async { missing() })
        .with_state(Arc::new(App {
            namespace: reads.namespace,
            verifier: reads.verifier,
            books: Arc::new(books::Books::new(reads.ledger)),
            manifests: reads.manifests,
            source: reads.source,
            clock: reads.clock,
            slots: slots::Slots::default(),
            issued: Mutex::default(),
        }))
}

async fn missing_head() -> Response {
    missing()
}

/// Issue only to a host-authenticated connection. Never use a peer address
/// or a request header as a substitute for a verified session binding.
async fn challenge(
    State(app): State<Arc<App>>,
    binding: Option<Extension<SessionBinding>>,
    req: Request,
) -> Response {
    let Some(Extension(binding)) = binding else {
        return missing();
    };
    if req.uri().query().is_some()
        || [
            header::AUTHORIZATION,
            header::COOKIE,
            axum::http::HeaderName::from_static("mjolnir-blob-proof"),
        ]
        .iter()
        .any(|field| req.headers().contains_key(field))
    {
        return missing();
    }
    let Ok(mut issued) = app.issued.lock() else {
        return missing();
    };
    let now = Instant::now();
    issued.retain(|(_, at)| now.duration_since(*at) < Duration::from_secs(1));
    if issued.len() >= 64 || issued.iter().filter(|(b, _)| *b == binding).count() >= 8 {
        return missing();
    }
    let Ok(pair) = app.verifier.issue_challenge(&binding, app.clock.unix()) else {
        return missing();
    };
    issued.push((binding, now));
    (
        [
            (header::CONTENT_TYPE, "application/cbor"),
            (header::CACHE_CONTROL, CACHE_POLICY),
            (header::REFERRER_POLICY, "no-referrer"),
        ],
        pair.to_bytes(),
    )
        .into_response()
}

async fn serve(
    State(app): State<Arc<App>>,
    binding: Option<Extension<SessionBinding>>,
    request: Request,
) -> Response {
    // Reject alternate credential channels even alongside a valid proof.
    // Blob Door remains responsible for numeric bounds and duplicate keys.
    if request.headers().contains_key(header::COOKIE)
        || request.uri().query().is_some_and(|query| {
            !request.uri().path().starts_with("/storage/proof/v1/b3/")
                || query.split('&').any(|field| {
                    !matches!(field.split_once('='), Some(("length" | "start" | "end", _)))
                })
        })
    {
        return missing();
    }
    let mut response = match binding {
        Some(Extension(binding)) => flight::run(app, binding, request).await,
        None => missing(),
    };
    response.headers_mut().insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response
}

/// Same bytes and headers as Blob Door's own missing object.
fn missing() -> Response {
    refusal(StatusCode::NOT_FOUND, "not-found")
}

fn refusal(status: StatusCode, code: &'static str) -> Response {
    let mut response = (status, [(header::CACHE_CONTROL, CACHE_POLICY)], code).into_response();
    response.headers_mut().insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response
}

/// Rebuild the request without the outer router's path captures.
fn forward(request: Request) -> Request {
    let (parts, _) = request.into_parts();
    let mut forwarded = Request::new(Body::empty());
    *forwarded.method_mut() = parts.method;
    *forwarded.uri_mut() = parts.uri;
    *forwarded.headers_mut() = parts.headers;
    forwarded
}
