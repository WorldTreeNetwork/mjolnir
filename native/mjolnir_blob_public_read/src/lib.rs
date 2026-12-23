// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 World Tree Network Foundation and the Mjolnir contributors

//! Managed public reads over an injected catalog and byte source.

mod edgebox;
mod slots;

use std::{
    net::SocketAddr,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use async_trait::async_trait;
use axum::{
    body::Body,
    extract::{ConnectInfo, Path, Request, State},
    http::{header, HeaderMap, HeaderValue, Method, StatusCode, Uri},
    middleware,
    response::{IntoResponse, Response},
    routing::get,
    Router,
};
use dcbor::prelude::*;
use mjolnir_blob_door::{
    gateway::{self, Grant, Policy, PolicyError, PolicyRequest, VerifiedProofs},
    store::RangeSource,
};
use mjolnir_blob_publication::{
    Artifact, Authority, BlobRoot, FileName, Head, NamespaceId, PublicationName, RecordId, Release,
    ResolveRequest, Signed, Verifier, Visibility,
};
use tokio::time::{timeout, Instant};
use tower::ServiceExt;

pub use edgebox::EdgeboxAliases;

const NO_STORE: &str = "private, no-store, no-transform";
const RECORD_CACHE: &str = "public, max-age=86400, immutable";
const ARTIFACT_CACHE: &str = "public, max-age=86400, immutable, no-transform";
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(2);
const RESPONSE_LIMIT: Duration = Duration::from_secs(86400);

/// The authority, head and pinned release captured in one catalog snapshot.
pub struct PublicationSnapshot {
    pub authority: Signed<Authority>,
    pub head: Signed<Head>,
    pub release: Signed<Release>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LookupError {
    /// Unknown, restricted, or (for root lookups) no matching public member.
    Absent,
    /// A matching public release has been withdrawn or is no longer pinned.
    Gone,
    /// Expired current metadata, inconsistent state, or temporary failure.
    Unavailable,
}

/// Implementations supply committed, authorized records and vouch for object
/// existence. Each call must make its visibility, withdrawal, pin and
/// membership decisions in one snapshot. Restricted records always yield
/// [`LookupError::Absent`], including when withdrawn or expired.
#[async_trait]
pub trait PublicationLookup: Send + Sync + 'static {
    /// Read the current head target without selecting an older head on failure.
    async fn current(
        &self,
        ns: NamespaceId,
        name: &PublicationName,
    ) -> Result<PublicationSnapshot, LookupError>;

    /// Read a release by its exact namespace, name and ID, including old pins.
    async fn pinned_release(
        &self,
        ns: NamespaceId,
        name: &PublicationName,
        id: RecordId,
    ) -> Result<Signed<Release>, LookupError>;

    /// Select a live public release containing the root. An exact ID must
    /// constrain both the release and member check, with no fallback. Report
    /// Gone only for a matching public member of the specified dead release.
    async fn live_public_root(
        &self,
        root: BlobRoot,
        exact_release: Option<RecordId>,
    ) -> Result<Signed<Release>, LookupError>;
}

#[derive(Clone)]
struct PublicRead {
    lookup: Arc<dyn PublicationLookup>,
    source: Arc<dyn RangeSource>,
    edgebox: Option<EdgeboxAliases>,
}

/// Mount on the managed HTTP/1 listener with transport-provided
/// `ConnectInfo<SocketAddr>`. See the README for the gateway trust boundary.
pub fn router(
    lookup: Arc<dyn PublicationLookup>,
    source: Arc<dyn RangeSource>,
    edgebox: Option<EdgeboxAliases>,
) -> Router {
    let mut routes = Router::new()
        .route("/health", get(health))
        .route("/publications/v1/{ns}/{name}/resolve", get(resolve))
        .route("/publications/v1/{ns}/{name}/releases/{id}", get(release))
        .route(
            "/publications/v1/{ns}/{name}/releases/{id}/{filename}",
            get(artifact),
        )
        .route("/storage/blob/b3/{hash}", get(root))
        .route("/storage/proof/v1/b3/{hash}", get(root));
    if edgebox.is_some() {
        routes = edgebox::routes(routes);
    }
    routes
        .fallback(|| async { Error::Lookup(LookupError::Absent) })
        .with_state(PublicRead {
            lookup,
            source,
            edgebox,
        })
        .layer(middleware::from_fn_with_state(
            slots::Slots::default(),
            slots::limit,
        ))
}

#[derive(Debug)]
enum Error {
    BadRequest,
    Lookup(LookupError),
}

impl From<LookupError> for Error {
    fn from(error: LookupError) -> Self {
        Self::Lookup(error)
    }
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let (status, body) = match self {
            Self::BadRequest => (StatusCode::BAD_REQUEST, "bad-request"),
            Self::Lookup(LookupError::Absent) => (StatusCode::NOT_FOUND, "not-found"),
            Self::Lookup(LookupError::Gone) => (StatusCode::GONE, "gone"),
            Self::Lookup(LookupError::Unavailable) => {
                (StatusCode::SERVICE_UNAVAILABLE, "unavailable")
            }
        };
        (status, [(header::CACHE_CONTROL, NO_STORE)], body).into_response()
    }
}

fn parse<T: std::str::FromStr>(value: &str) -> Result<T, Error> {
    value.parse().map_err(|_| LookupError::Absent.into())
}

fn set(response: &mut Response, name: header::HeaderName, value: &str) {
    response.headers_mut().insert(
        name,
        HeaderValue::from_str(value).expect("validated response header"),
    );
}

fn entity(body: Vec<u8>, media: &'static str, cache: Option<&str>) -> Response {
    let length = body.len().to_string();
    let mut response = Response::new(Body::from(body));
    set(&mut response, header::CONTENT_TYPE, media);
    set(&mut response, header::CONTENT_LENGTH, &length);
    if let Some(cache) = cache {
        set(&mut response, header::CACHE_CONTROL, cache);
    }
    response
}

async fn health() -> Response {
    entity(b"ok\n".to_vec(), "text/plain", None)
}

async fn lookup<T>(
    result: impl std::future::Future<Output = Result<T, LookupError>>,
) -> Result<T, Error> {
    Ok(timeout(LOOKUP_TIMEOUT, result)
        .await
        .map_err(|_| LookupError::Unavailable)??)
}

fn public(release: &Signed<Release>) -> Result<(), Error> {
    if release.record().visibility != Visibility::Public {
        return Err(LookupError::Absent.into());
    }
    Ok(())
}

impl PublicRead {
    async fn current(
        &self,
        ns: NamespaceId,
        name: &PublicationName,
    ) -> Result<PublicationSnapshot, Error> {
        let snapshot = lookup(self.lookup.current(ns, name)).await?;
        public(&snapshot.release)?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| LookupError::Unavailable)?
            .as_secs();
        Verifier::new(ns, Default::default())
            .resolve(
                snapshot.authority.clone(),
                snapshot.head.clone(),
                snapshot.release.clone(),
                &ResolveRequest {
                    name,
                    accepted_authority: None,
                    accepted_head: None,
                    minimum_head_seq: None,
                },
                now,
            )
            .map_err(|_| LookupError::Unavailable)?;
        Ok(snapshot)
    }

    async fn pinned(&self, ns: &str, name: &str, id: &str) -> Result<Signed<Release>, Error> {
        let (ns, name, id) = (parse(ns)?, parse(name)?, parse(id)?);
        let release = lookup(self.lookup.pinned_release(ns, &name, id)).await?;
        public(&release)?;
        if release.id() != id || release.record().ns != ns || release.record().name != name {
            return Err(LookupError::Unavailable.into());
        }
        Ok(release)
    }

    async fn root(&self, request: Request, hash: &str) -> Result<Response, Error> {
        let root: BlobRoot = hash.parse().map_err(|_| Error::BadRequest)?;
        let exact = release_header(request.headers())?;
        let release = lookup(self.lookup.live_public_root(root, exact)).await?;
        public(&release)?;
        if exact.is_some_and(|id| id != release.id()) {
            return Err(LookupError::Unavailable.into());
        }
        let member = release
            .record()
            .artifacts
            .iter()
            .find(|member| member.root == root)
            .ok_or(LookupError::Unavailable)?;
        let uri = request.uri().clone();
        Ok(self.serve_bytes(request, uri, member).await)
    }

    async fn serve_bytes(&self, mut request: Request, uri: Uri, member: &Artifact) -> Response {
        let client = request
            .extensions()
            .get::<slots::Client>()
            .expect("slot layer");
        let policy = ApprovedMember {
            root: member.root,
            length: member.length,
            principal: client.0.to_string(),
            deadline: Instant::now() + RESPONSE_LIMIT,
        };
        *request.uri_mut() = uri;
        // Strip the outer router's path captures before entering Blob Door.
        let (parts, _) = request.into_parts();
        let mut forwarded = Request::new(Body::empty());
        *forwarded.method_mut() = parts.method;
        *forwarded.uri_mut() = parts.uri;
        *forwarded.headers_mut() = parts.headers;
        gateway::router(
            self.source.clone(),
            Arc::new(VerifiedProofs),
            Some(Arc::new(policy)),
        )
        .oneshot(forwarded)
        .await
        .expect("infallible Blob Door router")
    }

    async fn attachment(
        &self,
        mut request: Request,
        member: &Artifact,
        filename: &str,
        media: &str,
        alias: bool,
    ) -> Response {
        if alias && !request.headers().contains_key(header::IF_RANGE) {
            request.headers_mut().remove(header::RANGE);
        }
        let uri = format!("/storage/blob/b3/{}", member.root)
            .parse()
            .expect("canonical root URI");
        let mut response = self.serve_bytes(request, uri, member).await;
        if response.status().is_success() || response.status() == StatusCode::NOT_MODIFIED {
            let cache = if alias {
                "public, no-cache, no-transform"
            } else {
                ARTIFACT_CACHE
            };
            set(&mut response, header::CACHE_CONTROL, cache);
            set(&mut response, header::CONTENT_TYPE, media);
            set(
                &mut response,
                header::CONTENT_DISPOSITION,
                &format!("attachment; filename=\"{filename}\""),
            );
            set(&mut response, header::X_CONTENT_TYPE_OPTIONS, "nosniff");
        }
        response
    }
}

struct ApprovedMember {
    root: BlobRoot,
    length: u64,
    principal: String,
    deadline: Instant,
}

#[async_trait]
impl Policy for ApprovedMember {
    async fn authorize(&self, request: PolicyRequest<'_>) -> Result<Option<Grant>, PolicyError> {
        Ok((self.root.as_bytes() == &request.root).then(|| Grant {
            length: self.length,
            intervals: std::iter::once(0..self.length).collect(),
            principal: self.principal.clone(),
            expires_at: self.deadline,
        }))
    }
}

fn release_header(headers: &HeaderMap) -> Result<Option<RecordId>, Error> {
    let mut values = headers.get_all("mjolnir-release-id").iter();
    let Some(first) = values.next() else {
        return Ok(None);
    };
    if values.next().is_some() {
        return Err(Error::BadRequest);
    }
    let id = first.to_str().map_err(|_| Error::BadRequest)?;
    id.parse().map(Some).map_err(|_| Error::BadRequest)
}

async fn resolve(
    State(state): State<PublicRead>,
    Path((ns, name)): Path<(String, String)>,
) -> Result<Response, Error> {
    let snapshot = state.current(parse(&ns)?, &parse(&name)?).await?;
    let body = CBOR::from(vec![
        CBOR::to_byte_string(snapshot.authority.envelope()),
        CBOR::to_byte_string(snapshot.head.envelope()),
        CBOR::to_byte_string(snapshot.release.envelope()),
    ]);
    Ok(entity(
        body.to_cbor_data(),
        "application/cbor",
        Some("no-cache"),
    ))
}

async fn release(
    State(state): State<PublicRead>,
    Path((ns, name, id)): Path<(String, String, String)>,
) -> Result<Response, Error> {
    let release = state.pinned(&ns, &name, &id).await?;
    Ok(entity(
        release.envelope().to_vec(),
        "application/cbor",
        Some(RECORD_CACHE),
    ))
}

async fn artifact(
    State(state): State<PublicRead>,
    Path((ns, name, id, filename)): Path<(String, String, String, String)>,
    request: Request,
) -> Result<Response, Error> {
    let filename: FileName = parse(&filename)?;
    let release = state.pinned(&ns, &name, &id).await?;
    let member = release
        .record()
        .artifacts
        .iter()
        .find(|member| member.filename == filename)
        .ok_or(LookupError::Absent)?;
    Ok(state
        .attachment(
            request,
            member,
            filename.as_str(),
            member.media.as_str(),
            false,
        )
        .await)
}

async fn root(
    State(state): State<PublicRead>,
    Path(hash): Path<String>,
    request: Request,
) -> Result<Response, Error> {
    state.root(request, &hash).await
}
