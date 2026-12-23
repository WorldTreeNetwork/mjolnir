// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 World Tree Network Foundation and the Mjolnir contributors

//! Read-only HTTP router. The caller owns listener configuration and socket write deadlines.

use std::{
    collections::HashMap,
    io,
    ops::Range,
    sync::{Arc, Mutex},
    time::Duration,
};

use async_trait::async_trait;
use axum::{
    body::Body,
    extract::{Path, RawQuery, State},
    http::{header, HeaderMap, HeaderValue, Method, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Router,
};
use bytes::Bytes;
use futures_util::StreamExt;
use tokio::time::{timeout, timeout_at, Instant};

use crate::{
    hash_from_base58, hash_to_base58,
    proof::GROUP,
    selection::{self, Selection},
    store::RangeSource,
    BlobStream, StoreError,
};

const POLICY_TIMEOUT: Duration = Duration::from_secs(2);
const FIRST_BYTE: Duration = Duration::from_secs(10);
const ORIGIN_IDLE: Duration = Duration::from_secs(15);
const CLIENT_IDLE: Duration = Duration::from_secs(30);
const MAX_PROOF_INTERVAL: u64 = 16 * 1024 * 1024;
const RAW_CHUNK_LIMIT: usize = 512 * 1024;
const PROOF_CHUNK_LIMIT: usize = 1024 * 1024;
const CACHE_POLICY: &str = "private, no-store, no-transform";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Operation {
    Get,
    Head,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Representation {
    Raw,
    Proof,
}

#[derive(Debug, Eq, PartialEq)]
pub struct ProofQuery {
    pub length: u64,
    pub interval: Range<u64>,
}

pub struct PolicyRequest<'a> {
    pub operation: Operation,
    pub representation: Representation,
    pub root: [u8; 32],
    /// Supplies credentials and the raw Range and If-Range fields, if present.
    pub headers: &'a HeaderMap,
    pub proof: Option<&'a ProofQuery>,
}

/// A live allow decision for the requested operation, representation and root.
/// It vouches for object existence and length on metadata-only responses.
pub struct Grant {
    pub length: u64,
    pub intervals: Vec<Range<u64>>,
    pub principal: String,
    pub expires_at: Instant,
}

impl Grant {
    fn valid(&self) -> bool {
        self.expires_at > Instant::now()
            && !self.principal.is_empty()
            && self
                .intervals
                .iter()
                .all(|r| r.start <= r.end && r.end <= self.length)
    }

    fn covers(&self, selection: &Selection) -> bool {
        // A continuous response can cross adjacent allowed intervals. Gaps
        // remain unauthorized even if both ends are covered.
        let needed = match selection {
            Selection::Partial(range) => range.clone(),
            Selection::Full | Selection::Unsatisfiable => 0..self.length,
        };
        if needed.is_empty() {
            return self.intervals.iter().any(|range| range == &needed);
        }
        let mut intervals: Vec<_> = self.intervals.iter().collect();
        intervals.sort_unstable_by_key(|range| range.start);
        let mut end = needed.start;
        for range in intervals {
            if range.start > end {
                break;
            }
            end = end.max(range.end);
            if end >= needed.end {
                return true;
            }
        }
        false
    }
}

#[derive(Debug)]
pub struct PolicyError;

#[async_trait]
pub trait Policy: Send + Sync + 'static {
    async fn authorize(&self, request: PolicyRequest<'_>) -> Result<Option<Grant>, PolicyError>;
}

pub struct DenyAll;

#[async_trait]
impl Policy for DenyAll {
    async fn authorize(&self, _: PolicyRequest<'_>) -> Result<Option<Grant>, PolicyError> {
        Ok(None)
    }
}

pub use crate::proof_stream::ProofError;

pub struct VerifiedProofs;

#[async_trait]
impl ProofProvider for VerifiedProofs {
    async fn prepare(
        &self,
        source: Arc<dyn RangeSource>,
        root: [u8; 32],
        len: u64,
        interval: Range<u64>,
        head: bool,
    ) -> Result<(u64, BlobStream), ProofError> {
        crate::proof_stream::prepare(source, root, len, interval, head).await
    }
}

/// Preflight validates every emitted index node and, for GET, the first group.
/// The returned stream verifies later groups before emitting them. HEAD may
/// read the required index but must skip all object data reads. Implementations
/// enforce origin deadlines per read and retain at most 1 MiB of buffers.
#[async_trait]
pub trait ProofProvider: Send + Sync + 'static {
    async fn prepare(
        &self,
        source: Arc<dyn RangeSource>,
        root: [u8; 32],
        len: u64,
        interval: Range<u64>,
        head: bool,
    ) -> Result<(u64, BlobStream), ProofError>;
}

#[derive(Clone)]
struct Gateway {
    source: Arc<dyn RangeSource>,
    proof: Arc<dyn ProofProvider>,
    policy: Arc<dyn Policy>,
    active: Arc<Mutex<Active>>,
}

/// Build a standalone router. With no injected policy, every read is denied.
pub fn router(
    source: Arc<dyn RangeSource>,
    proof: Arc<dyn ProofProvider>,
    policy: Option<Arc<dyn Policy>>,
) -> Router {
    Router::new()
        .route("/storage/blob/b3/{hash}", get(raw))
        .route("/storage/proof/v1/b3/{hash}", get(proof_route))
        .with_state(Gateway {
            source,
            proof,
            policy: policy.unwrap_or_else(|| Arc::new(DenyAll)),
            active: Arc::default(),
        })
}

#[derive(Default)]
struct Active {
    total: usize,
    principals: HashMap<String, usize>,
}

struct Slot {
    active: Arc<Mutex<Active>>,
    principal: String,
}

impl Slot {
    fn acquire(active: &Arc<Mutex<Active>>, principal: String) -> Result<Self, Failure> {
        let mut state = active.lock().expect("gateway counter lock");
        if state.total >= 32 || state.principals.get(&principal).copied().unwrap_or(0) >= 4 {
            return Err(Failure::Busy);
        }
        state.total += 1;
        *state.principals.entry(principal.clone()).or_default() += 1;
        Ok(Self {
            active: active.clone(),
            principal,
        })
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut state = self.active.lock().expect("gateway counter lock");
        state.total -= 1;
        let count = state
            .principals
            .get_mut(&self.principal)
            .expect("active principal");
        *count -= 1;
        if *count == 0 {
            state.principals.remove(&self.principal);
        }
    }
}

enum Failure {
    BadRequest,
    NotFound,
    LengthMismatch,
    TooLarge,
    Origin,
    Unavailable,
    Busy,
    Timeout,
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        let (status, code) = match self {
            Self::BadRequest => (StatusCode::BAD_REQUEST, "bad-request"),
            Self::NotFound => (StatusCode::NOT_FOUND, "not-found"),
            Self::LengthMismatch => (StatusCode::CONFLICT, "length-mismatch"),
            Self::TooLarge => (StatusCode::PAYLOAD_TOO_LARGE, "interval-too-large"),
            Self::Origin => (StatusCode::BAD_GATEWAY, "origin"),
            Self::Unavailable => (StatusCode::SERVICE_UNAVAILABLE, "proof-unavailable"),
            Self::Busy => (StatusCode::SERVICE_UNAVAILABLE, "busy"),
            Self::Timeout => (StatusCode::GATEWAY_TIMEOUT, "origin-timeout"),
        };
        (status, [(header::CACHE_CONTROL, CACHE_POLICY)], code).into_response()
    }
}

impl From<ProofError> for Failure {
    fn from(err: ProofError) -> Self {
        match err {
            ProofError::NotFound => Self::NotFound,
            ProofError::LengthMismatch => Self::LengthMismatch,
            ProofError::Invalid => Self::BadRequest,
            ProofError::Unavailable => Self::Unavailable,
            ProofError::Origin => Self::Origin,
            ProofError::Timeout => Self::Timeout,
        }
    }
}

impl From<StoreError> for Failure {
    fn from(err: StoreError) -> Self {
        match err {
            StoreError::LengthMismatch => Self::LengthMismatch,
            StoreError::NotFound => Self::NotFound,
            StoreError::Backend(_) => Self::Origin,
        }
    }
}

fn root(hash: &str) -> Result<[u8; 32], Failure> {
    if hash.len() > 44 {
        return Err(Failure::BadRequest);
    }
    hash_from_base58(hash)
        .filter(|root| hash_to_base58(root) == hash)
        .ok_or(Failure::BadRequest)
}

async fn authorize(gateway: &Gateway, request: PolicyRequest<'_>) -> Result<Grant, Failure> {
    timeout(POLICY_TIMEOUT, gateway.policy.authorize(request))
        .await
        .ok()
        .and_then(Result::ok)
        .flatten()
        .filter(Grant::valid)
        .ok_or(Failure::NotFound)
}

fn operation(method: Method) -> Operation {
    if method == Method::HEAD {
        Operation::Head
    } else {
        Operation::Get
    }
}

async fn raw(
    State(gateway): State<Gateway>,
    Path(hash): Path<String>,
    method: Method,
    headers: HeaderMap,
) -> Result<Response, Failure> {
    let root = root(&hash)?;
    let operation = operation(method);
    let head = operation == Operation::Head;
    let grant = authorize(
        &gateway,
        PolicyRequest {
            operation,
            representation: Representation::Raw,
            root,
            headers: &headers,
            proof: None,
        },
    )
    .await?;
    let len = grant.length;
    let etag = format!("\"b3-{hash}\"");
    let selection = selection::select(&headers, len, &etag, head);
    if !grant.covers(&selection) || grant.expires_at <= Instant::now() {
        return Err(Failure::NotFound);
    }
    let slot = Slot::acquire(&gateway.active, grant.principal)?;
    let expires = grant.expires_at;
    let mut response = representation_response(Body::empty(), &etag, "bytes");

    // The live decision vouches for existence on responses without a data read.
    if headers.contains_key(header::IF_MATCH)
        && !etag_matches(&headers, header::IF_MATCH, &etag, false)
    {
        *response.status_mut() = StatusCode::PRECONDITION_FAILED;
        return Ok(response);
    }
    if etag_matches(&headers, header::IF_NONE_MATCH, &etag, true) {
        *response.status_mut() = StatusCode::NOT_MODIFIED;
        return Ok(response);
    }
    let interval = match selection {
        Selection::Full => 0..len,
        Selection::Partial(interval) => {
            *response.status_mut() = StatusCode::PARTIAL_CONTENT;
            set(
                &mut response,
                "content-range",
                format!("bytes {}-{}/{len}", interval.start, interval.end - 1),
            );
            interval
        }
        Selection::Unsatisfiable => {
            *response.status_mut() = StatusCode::RANGE_NOT_SATISFIABLE;
            set(&mut response, "content-range", format!("bytes */{len}"));
            *response.body_mut() = Body::from("range");
            return Ok(response);
        }
    };
    let size = interval.end - interval.start;
    set(&mut response, "content-length", size.to_string());
    if !head && size != 0 {
        let preflight = async {
            let mut origin = gateway.source.read_raw(&root, len, interval).await?;
            let first = next_nonempty(&mut origin)
                .await
                .map_err(|_| Failure::Origin)?
                .filter(|chunk| chunk.len() <= RAW_CHUNK_LIMIT && chunk.len() as u64 <= size)
                .ok_or(Failure::Origin)?;
            Ok::<_, Failure>((first, origin))
        };
        let (first, origin) = timeout_at(expires, timeout(FIRST_BYTE, preflight))
            .await
            .map_err(|_| Failure::NotFound)?
            .map_err(|_| Failure::Timeout)??;
        if expires <= Instant::now() {
            return Err(Failure::NotFound);
        }
        *response.body_mut() =
            bounded_body(origin, Some(first), size, RAW_CHUNK_LIMIT, expires, slot);
    }
    Ok(response)
}

fn etag_matches(headers: &HeaderMap, name: header::HeaderName, etag: &str, weak: bool) -> bool {
    let fields = headers.get_all(name);
    if fields.iter().count() == 1
        && fields
            .iter()
            .next()
            .is_some_and(|v| v.as_bytes().trim_ascii() == b"*")
    {
        return true;
    }
    fields.iter().any(|field| {
        let mut value = field.as_bytes().trim_ascii();
        while !value.is_empty() {
            value = value.trim_ascii_start();
            if let Some(rest) = value.strip_prefix(b",") {
                value = rest;
                continue;
            }
            let strong = !value.starts_with(b"W/");
            let tag = value.strip_prefix(b"W/").unwrap_or(value);
            let Some(opaque) = tag.strip_prefix(b"\"") else {
                return false;
            };
            let Some(end) = opaque.iter().position(|byte| *byte == b'"') else {
                return false;
            };
            let (tag, rest) = tag.split_at(end + 2);
            let rest = rest.trim_ascii_start();
            if !rest.is_empty() && !rest.starts_with(b",") {
                return false;
            }
            if (weak || strong) && tag == etag.as_bytes() {
                return true;
            }
            value = rest;
        }
        false
    })
}

fn parse_proof(query: Option<String>) -> Result<ProofQuery, Failure> {
    let (mut length, mut start, mut end) = (None, None, None);
    for field in query.ok_or(Failure::BadRequest)?.split('&') {
        let (key, value) = field.split_once('=').ok_or(Failure::BadRequest)?;
        let target = match key {
            "length" => &mut length,
            "start" => &mut start,
            "end" => &mut end,
            _ => return Err(Failure::BadRequest),
        };
        if target.is_some()
            || value.is_empty()
            || (value.starts_with('0') && value.len() > 1)
            || !value.bytes().all(|b| b.is_ascii_digit())
        {
            return Err(Failure::BadRequest);
        }
        *target = Some(value.parse().map_err(|_| Failure::BadRequest)?);
    }
    Ok(ProofQuery {
        length: length.ok_or(Failure::BadRequest)?,
        interval: start.ok_or(Failure::BadRequest)?..end.ok_or(Failure::BadRequest)?,
    })
}

fn proof_interval(query: &ProofQuery) -> Result<Range<u64>, Failure> {
    let start = query.interval.start;
    let end = query.interval.end.min(query.length);
    if query.length == 0 && query.interval == (0..0) {
        return Ok(0..0);
    }
    if start >= end
        || !start.is_multiple_of(GROUP)
        || (query.interval.end != query.length && !query.interval.end.is_multiple_of(GROUP))
    {
        return Err(Failure::BadRequest);
    }
    Ok(start..end)
}

async fn proof_route(
    State(gateway): State<Gateway>,
    Path(hash): Path<String>,
    RawQuery(query): RawQuery,
    method: Method,
    headers: HeaderMap,
) -> Result<Response, Failure> {
    let root = root(&hash)?;
    let operation = operation(method);
    let head = operation == Operation::Head;
    let query = parse_proof(query)?;
    let grant = authorize(
        &gateway,
        PolicyRequest {
            operation,
            representation: Representation::Proof,
            root,
            headers: &headers,
            proof: Some(&query),
        },
    )
    .await?;

    // Only disclose a mismatch to callers authorized for the affected bytes.
    // Resolve coverage against the policy length rather than the untrusted pin.
    let requested = query.interval.start..query.interval.end.min(grant.length);
    let coverage = if requested.start < requested.end || (grant.length == 0 && requested == (0..0))
    {
        Selection::Partial(requested)
    } else {
        Selection::Full
    };
    if !grant.covers(&coverage) || grant.expires_at <= Instant::now() {
        return Err(Failure::NotFound);
    }
    if grant.length != query.length {
        return Err(Failure::LengthMismatch);
    }
    let interval = proof_interval(&query)?;
    if interval.end - interval.start > MAX_PROOF_INTERVAL {
        return Err(Failure::TooLarge);
    }
    let slot = Slot::acquire(&gateway.active, grant.principal)?;
    let expires = grant.expires_at;
    let (size, origin) = timeout_at(
        expires,
        gateway.proof.prepare(
            gateway.source.clone(),
            root,
            grant.length,
            interval.clone(),
            head,
        ),
    )
    .await
    .map_err(|_| Failure::NotFound)??;
    if expires <= Instant::now() {
        return Err(Failure::NotFound);
    }
    let interval = format!("{}-{}", interval.start, interval.end);
    let etag = format!("\"bao-g16-v1:{hash}:{}:{interval}\"", grant.length);
    let body = if head {
        Body::empty()
    } else {
        bounded_body(origin, None, size, PROOF_CHUNK_LIMIT, expires, slot)
    };
    let mut response = representation_response(body, &etag, "none");
    set(
        &mut response,
        "content-type",
        "application/vnd.mjolnir.bao-g16-v1",
    );
    set(&mut response, "content-length", size.to_string());
    set(&mut response, "mjolnir-blob-root", hash);
    set(
        &mut response,
        "mjolnir-blob-length",
        grant.length.to_string(),
    );
    set(&mut response, "mjolnir-blob-interval", interval);
    Ok(response)
}

fn representation_response(body: Body, etag: &str, ranges: &'static str) -> Response {
    let mut response = Response::new(body);
    set(&mut response, "etag", etag);
    set(&mut response, "accept-ranges", ranges);
    set(&mut response, "cache-control", CACHE_POLICY);
    response
}

fn set(response: &mut Response, name: &'static str, value: impl AsRef<str>) {
    response.headers_mut().insert(
        name,
        HeaderValue::from_str(value.as_ref()).expect("gateway header"),
    );
}

async fn next_nonempty(stream: &mut BlobStream) -> io::Result<Option<Bytes>> {
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        if !chunk.is_empty() {
            return Ok(Some(chunk));
        }
        tokio::task::yield_now().await;
    }
    Ok(None)
}

fn bounded_body(
    mut origin: BlobStream,
    first: Option<Bytes>,
    mut remaining: u64,
    chunk_limit: usize,
    expires: Instant,
    slot: Slot,
) -> Body {
    let body: BlobStream = Box::pin(async_stream::try_stream! {
        let _slot = slot;
        let mut next = first;
        let mut idle = Instant::now() + CLIENT_IDLE;
        loop {
            let now = Instant::now();
            if now >= expires.min(idle) {
                Err(io::Error::new(io::ErrorKind::TimedOut, "gateway response expired"))?;
            }
            let deadline = expires.min(now + ORIGIN_IDLE);
            let chunk = match next.take() {
                Some(chunk) => Some(chunk),
                None => timeout_at(deadline, next_nonempty(&mut origin)).await??,
            };
            let Some(chunk) = chunk else {
                if remaining != 0 {
                    Err(io::Error::new(io::ErrorKind::UnexpectedEof, "gateway body truncated"))?;
                }
                break;
            };
            remaining = remaining.checked_sub(chunk.len() as u64)
                .filter(|_| chunk.len() <= chunk_limit)
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid gateway body length"))?;
            // Hold the final chunk until EOF so an overlong or failed origin
            // cannot appear complete to a client that trusts Content-Length.
            if remaining == 0 && timeout_at(expires.min(Instant::now() + ORIGIN_IDLE), next_nonempty(&mut origin)).await??.is_some() {
                Err(io::Error::new(io::ErrorKind::InvalidData, "gateway body too long"))?;
            }
            if Instant::now() >= expires {
                Err(io::Error::new(io::ErrorKind::TimedOut, "gateway grant expired"))?;
            }
            if remaining == 0 {
                drop(origin);
                yield chunk;
                break;
            }
            idle = Instant::now() + CLIENT_IDLE;
            yield chunk;
        }
    });
    Body::from_stream(body)
}
