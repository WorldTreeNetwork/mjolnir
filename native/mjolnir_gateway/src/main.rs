//! Mjolnir Web Gateway — HTTP reverse-proxy fronting Iroh peers and
//! local TCP backends.
//!
//! Two routing dispositions after matching the Host header's apex:
//!
//! 1. **Local route**: `(apex, subdomain)` is pinned in the loaded config.
//!    A TCP backend is dialled as before. A `unix:` backend is dialled only
//!    from the TLS listener when `require_tls = true`; the plain listener
//!    returns a fixed 404 and does not dial. Either way the handoff is
//!    `run_proxy_local`: the first header block may have `X-Forwarded-Proto`
//!    and `X-Forwarded-For` rewritten, and every later byte is copied raw.
//!    Host is preserved. `X-Forwarded-Proto` is set to `https` only when the
//!    TLS ClientHello carried SNI (and `http` otherwise) so backends that emit
//!    `Secure` session cookies (Medusa, Rails, …) actually `Set-Cookie`.
//!    `X-Forwarded-For` is replaced with this connection's peer address
//!    (client-supplied values are dropped; this hop does not append). Both
//!    rewrites cover the first request only, so a backend that enforces on
//!    the address must not treat a later keep-alive request's header as the
//!    gateway's.
//!
//! 2. **Iroh fallthrough**: apex declared `fallthrough = "iroh"`, no local
//!    route hit. The subdomain is z32-decoded into a node ID and forwarded
//!    via the TCP_FWD ALPN over Iroh QUIC.
//!
//! Apexes declared `fallthrough = "none"` never consult Iroh and return 404
//! for any unmatched subdomain. `fallthrough = "parked"` serves the berth
//! page instead — the name exists, no machine is bound yet.

use arc_swap::ArcSwap;
use clap::{Parser, Subcommand};
use dashmap::DashMap;
use iroh::endpoint::{Connection, Endpoint};
use iroh::{EndpointAddr, PublicKey};

#[allow(unused_imports)]
use mjolnir_gateway::config::{self, Apex, Fallthrough, LocalBackend, SitesResolver};
use mjolnir_gateway::parked;
use mjolnir_gateway::route::{HostClass, RouteTable};
use mjolnir_gateway::sites::{self as sites_mod, LookupResult};
use mjolnir_gateway::sites_serve;
use mjolnir_protocol::TCP_FWD_ALPN;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpListener;
use tracing::{debug, error, info, warn};

// ── TlsState ─────────────────────────────────────────────────────────────────

/// The TLS server configuration. TLS and QUIC share one catalog resolver, and
/// the catalog may be empty.
struct TlsState {
    config: ArcSwap<rustls::ServerConfig>,
}

impl TlsState {
    fn acceptor(&self) -> tokio_rustls::TlsAcceptor {
        tokio_rustls::TlsAcceptor::from(self.config.load_full())
    }

    /// A static certificate read from files, for tests of the TLS path.
    #[cfg(test)]
    fn load(
        cert_path: PathBuf,
        key_path: PathBuf,
        session_cache: usize,
        fail_within: Duration,
    ) -> Result<Arc<Self>, mjolnir_gateway::tls::TlsError> {
        let chain = std::fs::read(cert_path)?;
        let key = std::fs::read(key_path)?;
        let catalog = mjolnir_gateway::catalog::Catalog {
            static_cert: Some(
                mjolnir_gateway::catalog::material_from_pem(&chain, Some(&key))
                    .ok_or(mjolnir_gateway::tls::TlsError::NoValidCerts)?,
            ),
            fail_within,
            ..Default::default()
        };
        Ok(Self::from_catalog(
            Arc::new(ArcSwap::from_pointee(catalog)),
            session_cache,
        ))
    }

    fn from_catalog(
        catalog: Arc<arc_swap::ArcSwap<mjolnir_gateway::catalog::Catalog>>,
        session_cache: usize,
    ) -> Arc<Self> {
        let resolver = Arc::new(mjolnir_gateway::catalog::CatalogResolver::new(catalog));
        let server = mjolnir_gateway::catalog::server_config(resolver, session_cache);
        Arc::new(Self {
            config: ArcSwap::from(server),
        })
    }
}

// ── ACME renewal ──────────────────────────────────────────────────────────────

/// Certificates the automatic renewal pass does not touch.
struct RenewalGaps {
    /// `[[cert]]` hosts. ACME never re-issues these.
    extra: Vec<(String, SystemTime)>,
    /// Primary cert when ACME is disabled (static or one-shot install).
    static_primary: Option<SystemTime>,
}

/// `humantime` panics on a timestamp before the Unix epoch. A 1969 certificate
/// is logged with a signed offset and is not formatted as RFC3339.
fn format_cert_time(when: SystemTime) -> String {
    match when.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(_) => humantime::format_rfc3339_seconds(when).to_string(),
        Err(earlier) => format!("-{}s", earlier.duration().as_secs()),
    }
}

fn warn_renewal_gaps(gaps: &RenewalGaps, threshold: Duration) {
    let now = SystemTime::now();
    for (host, not_after) in &gaps.extra {
        if mjolnir_gateway::acme::expiry_reminder_due(*not_after, threshold, now) {
            warn!(
                event = "cert.renewal_reminder",
                host = %host,
                not_after = %format_cert_time(*not_after),
                "certificate is not covered by the ACME renewal pass"
            );
        }
    }
    if let Some(not_after) = gaps.static_primary {
        if mjolnir_gateway::acme::expiry_reminder_due(not_after, threshold, now) {
            warn!(
                event = "cert.renewal_reminder",
                host = "primary",
                not_after = %format_cert_time(not_after),
                "static certificate is not covered by the ACME renewal pass"
            );
        }
    }
}

fn reminders_from_catalog(catalog: &mjolnir_gateway::catalog::Catalog) -> RenewalGaps {
    let extra = catalog
        .exact
        .iter()
        .map(|(host, material)| (host.clone(), material.not_after))
        .collect();
    let static_primary = if catalog.acme_enabled {
        None
    } else {
        catalog
            .static_cert
            .as_ref()
            .map(|material| material.not_after)
    };
    RenewalGaps {
        extra,
        static_primary,
    }
}

// ── ConnectionPool (unchanged) ────────────────────────────────────────────────

struct CachedConnection {
    conn: Connection,
    last_used: Instant,
}

struct ConnectionPool {
    cache: DashMap<PublicKey, CachedConnection>,
    ttl: Duration,
    max_size: usize,
}

impl ConnectionPool {
    fn new(ttl: Duration, max_size: usize) -> Self {
        Self {
            cache: DashMap::new(),
            ttl,
            max_size,
        }
    }

    fn get(&self, key: &PublicKey) -> Option<Connection> {
        let entry = self.cache.get(key)?;
        let elapsed = entry.last_used.elapsed();
        if elapsed > self.ttl {
            drop(entry);
            self.cache.remove(key);
            debug!("Pool: evicted expired connection for {}", key);
            return None;
        }
        let conn = entry.conn.clone();
        if conn.close_reason().is_some() {
            drop(entry);
            self.cache.remove(key);
            debug!("Pool: evicted closed connection for {}", key);
            return None;
        }
        drop(entry);
        if let Some(mut entry) = self.cache.get_mut(key) {
            entry.last_used = Instant::now();
        }
        Some(conn)
    }

    fn insert(&self, key: PublicKey, conn: Connection) {
        if self.cache.len() >= self.max_size {
            if let Some(oldest) = self
                .cache
                .iter()
                .min_by_key(|e| e.last_used)
                .map(|e| *e.key())
            {
                self.cache.remove(&oldest);
                debug!("Pool: evicted LRU connection for {}", oldest);
            }
        }
        self.cache.insert(
            key,
            CachedConnection {
                conn,
                last_used: Instant::now(),
            },
        );
    }

    fn evict(&self, key: &PublicKey) {
        self.cache.remove(key);
    }
}

// ── ProxyError ────────────────────────────────────────────────────────────────

#[derive(Debug)]
enum ProxyError {
    HeaderTimeout,
    MissingHost,
    /// Host is an apex with `fallthrough="none"` (or empty subdomain) and no
    /// route matches — 404.
    NotFound,
    /// Host matches no declared apex — 400.
    DomainMismatch,
    /// Host equals an apex exactly (no subdomain) — 400 (out of scope per spec).
    EmptySubdomain,
    /// Negotiated SNI ≠ received Host header — 421.
    MisdirectedRequest,
    InvalidTicket(String),
    ConnectTimeout,
    ConnectError(String),
    StreamError(String),
    ResponseTimeout,
    PoolStale,
    /// Local TCP dial to the configured backend failed. The carried string is
    /// for logging only — the HTTP body stays generic to avoid leaking
    /// internal addresses.
    LocalBackendUnreachable(String),
}

impl std::fmt::Display for ProxyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ProxyError::HeaderTimeout => write!(f, "Request timeout"),
            ProxyError::MissingHost => write!(f, "Missing Host header"),
            ProxyError::NotFound => write!(f, "Not Found"),
            ProxyError::DomainMismatch => write!(f, "Invalid domain"),
            ProxyError::EmptySubdomain => write!(f, "Empty subdomain"),
            ProxyError::MisdirectedRequest => write!(f, "Misdirected Request"),
            ProxyError::InvalidTicket(e) => write!(f, "Invalid VM ticket: {}", e),
            ProxyError::ConnectTimeout => write!(f, "VM connection timed out"),
            ProxyError::ConnectError(e) => write!(f, "Could not reach VM: {}", e),
            ProxyError::StreamError(e) => write!(f, "VM connection failed: {}", e),
            ProxyError::ResponseTimeout => write!(f, "VM did not respond in time"),
            ProxyError::PoolStale => write!(
                f,
                "Pooled VM connection was silently dead; retrying with fresh"
            ),
            ProxyError::LocalBackendUnreachable(_) => write!(f, "Bad Gateway"),
        }
    }
}

impl ProxyError {
    fn status_code(&self) -> u16 {
        match self {
            ProxyError::HeaderTimeout => 408,
            ProxyError::MissingHost => 400,
            ProxyError::NotFound => 404,
            ProxyError::DomainMismatch => 400,
            ProxyError::EmptySubdomain => 400,
            ProxyError::MisdirectedRequest => 421,
            ProxyError::InvalidTicket(_) => 400,
            ProxyError::ConnectTimeout => 504,
            ProxyError::ConnectError(_) => 502,
            ProxyError::StreamError(_) => 502,
            ProxyError::ResponseTimeout => 504,
            ProxyError::PoolStale => 504,
            ProxyError::LocalBackendUnreachable(_) => 502,
        }
    }
}

fn error_to_http_response(err: &ProxyError) -> Vec<u8> {
    let status = err.status_code();
    let body = err.to_string();
    let reason = match status {
        400 => "Bad Request",
        404 => "Not Found",
        408 => "Request Timeout",
        421 => "Misdirected Request",
        502 => "Bad Gateway",
        504 => "Gateway Timeout",
        _ => "Error",
    };
    format!(
        "HTTP/1.1 {} {}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        status, reason, body.len(), body
    )
    .into_bytes()
}

fn gone_response() -> Vec<u8> {
    let body = "gone";
    format!(
        "HTTP/1.1 410 Gone\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nClear-Site-Data: \"cookies\", \"storage\"\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    )
    .into_bytes()
}

// ── Subdomain parsing ─────────────────────────────────────────────────────────

/// Parsed z32 subdomain info used by the Iroh path only.
struct SubdomainInfo {
    node_id_z32: String,
    port: Option<u16>,
}

/// Parse a raw subdomain string (already lowercased, no apex, not port-split)
/// as a z32 node ID optionally followed by `-<port>`.
///
/// The z32 alphabet (`ybndrfg8ejkmcpqxot1uwisza345h769`) does not contain `-`,
/// so splitting on the last `-` to extract a port is unambiguous.
fn parse_z32_subdomain(subdomain: &str) -> Result<SubdomainInfo, ProxyError> {
    // Defensive: classify() guarantees non-empty subdomain before calling here,
    // but we guard anyway in case this function is called from other paths.
    if subdomain.is_empty() {
        return Err(ProxyError::EmptySubdomain);
    }
    if let Some(dash_pos) = subdomain.rfind('-') {
        let maybe_port = &subdomain[dash_pos + 1..];
        if let Ok(port) = maybe_port.parse::<u16>() {
            let node_id = &subdomain[..dash_pos];
            if node_id.is_empty() {
                return Err(ProxyError::InvalidTicket("empty node ID".into()));
            }
            return Ok(SubdomainInfo {
                node_id_z32: node_id.to_string(),
                port: Some(port),
            });
        }
    }
    Ok(SubdomainInfo {
        node_id_z32: subdomain.to_string(),
        port: None,
    })
}

/// Legacy helper retained so existing tests compile. Combines apex matching
/// (single-apex) + z32 parsing into one call. New code should go through
/// `RouteTable::match_host` + `parse_z32_subdomain`.
#[cfg(test)]
fn parse_subdomain(host: &str, domain_suffix: &str) -> Result<SubdomainInfo, ProxyError> {
    let host_no_port = host.split(':').next().unwrap_or(host);
    let host_lower = host_no_port.to_ascii_lowercase();
    let suffix = domain_suffix.to_ascii_lowercase();

    if host_lower == suffix {
        return Err(ProxyError::DomainMismatch);
    }
    let boundary = format!(".{}", suffix);
    let subdomain = match host_lower.strip_suffix(&boundary) {
        Some(prefix) => prefix,
        None => return Err(ProxyError::DomainMismatch),
    };
    parse_z32_subdomain(subdomain)
}

fn resolve_ticket(z32_str: &str) -> Result<EndpointAddr, ProxyError> {
    let bytes = z32::decode(z32_str.as_bytes())
        .map_err(|e| ProxyError::InvalidTicket(format!("z32 decode: {}", e)))?;
    let key_bytes: [u8; 32] = bytes.try_into().map_err(|v: Vec<u8>| {
        ProxyError::InvalidTicket(format!("expected 32 bytes, got {}", v.len()))
    })?;
    let pubkey = PublicKey::from_bytes(&key_bytes)
        .map_err(|e| ProxyError::InvalidTicket(format!("{}", e)))?;
    Ok(EndpointAddr::new(pubkey))
}

// ── HTTP header reading ──────────────────────────────────────────────────────

async fn read_until_headers<S>(stream: &mut S, timeout: Duration) -> Result<Vec<u8>, ProxyError>
where
    S: AsyncRead + Unpin,
{
    const MAX_HEADER_SIZE: usize = 8192;
    let mut buf = Vec::with_capacity(4096);
    let mut tmp = [0u8; 4096];

    let result = tokio::time::timeout(timeout, async {
        loop {
            let n = stream
                .read(&mut tmp)
                .await
                .map_err(|_| ProxyError::MissingHost)?;
            if n == 0 {
                return Err(ProxyError::MissingHost);
            }
            buf.extend_from_slice(&tmp[..n]);
            if buf.len() > MAX_HEADER_SIZE {
                return Err(ProxyError::MissingHost);
            }
            if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                return Ok(());
            }
        }
    })
    .await;

    match result {
        Ok(Ok(())) => Ok(buf),
        Ok(Err(e)) => Err(e),
        Err(_) => Err(ProxyError::HeaderTimeout),
    }
}

/// Path from the request line. `None` when the line is not a request.
fn request_path(header_bytes: &[u8]) -> Option<String> {
    let end = header_bytes
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .unwrap_or(header_bytes.len());
    let head = String::from_utf8_lossy(&header_bytes[..end]);
    let line = head.lines().next()?;
    let target = line.split_whitespace().nth(1)?;
    Some(target.split('?').next()?.to_string())
}

/// The site fallback splices the visitor's TCP connection onto the API.
/// That connection is loopback on this host, and loopback used to be the
/// operator. Site content is `GET /…`. Control-plane paths are not.
fn is_control_plane(path: &str) -> bool {
    path == "/api" || path.starts_with("/api/") || path == "/auth" || path.starts_with("/auth/")
}

async fn refuse_control_plane<W>(w: &mut W)
where
    W: AsyncWrite + Unpin,
{
    let body = b"control plane is not served on the site path\n";
    let head = format!(
        "HTTP/1.1 403 Forbidden\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = w.write_all(head.as_bytes()).await;
    let _ = w.write_all(body).await;
    let _ = w.shutdown().await;
}

async fn forward_site_or_refuse<S>(
    mut stream: S,
    header_buf: Vec<u8>,
    backend: SocketAddr,
    connect_timeout: std::time::Duration,
) where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let path = request_path(&header_buf);
    if path.as_deref().map(is_control_plane).unwrap_or(true) {
        warn!(
            path = path.as_deref().unwrap_or(""),
            "refusing to splice a control-plane request onto the site backend"
        );
        refuse_control_plane(&mut stream).await;
        return;
    }
    match dial_local(backend, connect_timeout).await {
        Ok(backend_stream) => run_proxy_local(stream, backend_stream, header_buf).await,
        Err(dial_err) => {
            warn!("sites backend unreachable: {}", dial_err);
            write_error_and_shutdown(&mut stream, &dial_err).await;
        }
    }
}

fn extract_host(header_bytes: &[u8]) -> Option<String> {
    // `read_until_headers` returns whatever the socket handed us, which is the
    // header block PLUS however much of the request BODY arrived in the same
    // read. Decoding the whole buffer as UTF-8 therefore fails for any binary
    // upload — a gzipped tarball starts `1f 8b`, and 0x8b is an invalid
    // continuation byte — and the caller turns that None into a 400
    // "Missing Host header" even though the Host header was perfectly fine.
    //
    // That broke `mj deploy` (gzip tarball) and any raw-binary POST to
    // /api/sites over the gateway, while leaving GETs and text bodies working,
    // which made it look like a size or auth problem rather than an encoding
    // one. Cut at the header terminator first, then decode lossily: headers are
    // ASCII, so a stray byte should degrade one line, never fail the request.
    let end = header_bytes
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|i| i + 4)
        .unwrap_or(header_bytes.len());

    let header_str = String::from_utf8_lossy(&header_bytes[..end]);

    for line in header_str.split("\r\n") {
        let bytes = line.as_bytes();
        // Compare as bytes: after a lossy decode a line may contain multi-byte
        // replacement chars, and slicing a &str by byte index can panic on a
        // char boundary. If the first five bytes are ASCII "host:", index 5 is
        // guaranteed to be a boundary.
        if bytes.len() > 5 && bytes[..5].eq_ignore_ascii_case(b"host:") {
            return Some(line[5..].trim().to_string());
        }
    }
    None
}

/// Strip `:port` suffix from a Host value.
fn host_without_port(host: &str) -> &str {
    host.split(':').next().unwrap_or(host)
}

/// Insert or replace an HTTP header in the buffered request.
///
/// `header_bytes` is the `read_until_headers` buffer: header block plus any
/// body bytes that arrived in the same read. Only the header block is edited;
/// the body is copied through unchanged.
///
/// Existing headers matching `name` (case-insensitive) are dropped so a client
/// cannot spoof `X-Forwarded-Proto` or `X-Forwarded-For` on the first request.
fn set_or_replace_header(header_bytes: &[u8], name: &str, value: &str) -> Vec<u8> {
    let end = header_bytes
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|i| i + 4)
        .unwrap_or(header_bytes.len());
    let headers = &header_bytes[..end];
    let body = &header_bytes[end..];

    let header_str = String::from_utf8_lossy(headers);
    let needle = format!("{}:", name);
    let needle_bytes = needle.as_bytes();
    let mut out = Vec::with_capacity(header_bytes.len() + name.len() + value.len() + 4);

    for line in header_str.split("\r\n") {
        if line.is_empty() {
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(b": ");
            out.extend_from_slice(value.as_bytes());
            out.extend_from_slice(b"\r\n\r\n");
            break;
        }
        let bytes = line.as_bytes();
        if bytes.len() >= needle_bytes.len()
            && bytes[..needle_bytes.len()].eq_ignore_ascii_case(needle_bytes)
        {
            continue;
        }
        out.extend_from_slice(bytes);
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(body);
    out
}

const HTTP01_PATH: &str = "/.well-known/acme-challenge/";

/// Token from `GET|HEAD /.well-known/acme-challenge/<token>`. `None` if this
/// request is not an HTTP-01 challenge (proxy as usual).
fn extract_acme_http01_token(header_bytes: &[u8]) -> Option<String> {
    let end = header_bytes
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|i| i + 4)
        .unwrap_or(header_bytes.len());
    let headers = String::from_utf8_lossy(&header_bytes[..end]);
    let first = headers.split("\r\n").next()?;
    let mut parts = first.split_whitespace();
    let method = parts.next()?;
    if !method.eq_ignore_ascii_case("GET") && !method.eq_ignore_ascii_case("HEAD") {
        return None;
    }
    let path = parts.next()?;
    let rest = path.strip_prefix(HTTP01_PATH)?;
    let token = rest.split('?').next().unwrap_or(rest);
    mjolnir_gateway::challenge::is_token(token).then(|| token.to_owned())
}

fn http01_dir() -> std::path::PathBuf {
    std::env::var("MJOLNIR_HTTP01_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| std::path::PathBuf::from("/var/lib/mjolnir-gateway/http-01"))
}

/// If this is an HTTP-01 GET/HEAD, answer from the open orders or from
/// `MJOLNIR_HTTP01_DIR`, and do not proxy. Missing token → 404 (do not leak to the guest).
fn try_serve_http01(header_bytes: &[u8]) -> Option<Vec<u8>> {
    let token = extract_acme_http01_token(header_bytes)?;
    // An order of the gateway's own issuer first, then the webroot, where the
    // one-shot `cert issue` and the relay's script put theirs. A key
    // authorization is under a hundred bytes.
    let planted = mjolnir_gateway::challenge::table()
        .answer(&token)
        .map(String::into_bytes);
    let answer = planted
        .or_else(|| mjolnir_gateway::files::read_regular(&http01_dir().join(&token), 4096).ok());
    let (status, body) = match answer {
        Some(body) => ("200 OK", body),
        None => ("404 Not Found", Vec::new()),
    };
    let first = String::from_utf8_lossy(header_bytes);
    let method = first.split_whitespace().next().unwrap_or("GET");
    let omit_body = method.eq_ignore_ascii_case("HEAD");
    let mut out = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .into_bytes();
    if !omit_body {
        out.extend_from_slice(&body);
    }
    Some(out)
}

// ── Routing disposition ──────────────────────────────────────────────────────

/// Outcome of Host → route resolution *before* any network work.
enum Disposition<'a> {
    /// Local backend. The trailing `Option<String>` is the retained Iroh
    /// fallback target (`<node>[-<port>]`) when a TCP route shadowed an alias.
    /// A unix backend never carries a fallback.
    Local(&'a Apex, String, LocalBackend, Option<String>),
    Iroh(&'a Apex, String),
    /// Unbound name on a `fallthrough = "parked"` apex. Serve the berth page
    /// (after Sites lookup, which still wins).
    Parked(&'a Apex, String),
    Reject(ProxyError),
}

fn classify<'a>(table: &'a RouteTable, host: &str) -> Disposition<'a> {
    match table.classify_host(host) {
        HostClass::Local(route) => {
            let Some(apex) = table.apex_by_suffix(&route.apex) else {
                return Disposition::Reject(ProxyError::DomainMismatch);
            };
            Disposition::Local(
                apex,
                route.subdomain.clone(),
                route.backend.clone(),
                route.fallback_target_subdomain(),
            )
        }
        HostClass::Alias(alias) => {
            let Some(apex) = table.apex_by_suffix(&alias.apex) else {
                return Disposition::Reject(ProxyError::DomainMismatch);
            };
            Disposition::Iroh(apex, alias.target_subdomain())
        }
        HostClass::Iroh { apex, subdomain } => Disposition::Iroh(apex, subdomain),
        HostClass::Parked { apex, subdomain } => Disposition::Parked(apex, subdomain),
        HostClass::Reject => {
            let bare = host_without_port(host);
            match table.match_host(bare) {
                Some((_, subdomain)) if subdomain.is_empty() => {
                    Disposition::Reject(ProxyError::EmptySubdomain)
                }
                Some(_) => Disposition::Reject(ProxyError::NotFound),
                None => Disposition::Reject(ProxyError::DomainMismatch),
            }
        }
    }
}

// ── Iroh proxy path ──────────────────────────────────────────────────────────

/// Runtime knobs consumed by the Iroh path.
#[derive(Clone)]
struct IrohConfig {
    connect_timeout: Duration,
    response_timeout: Duration,
    pool_probe_timeout: Duration,
    default_port: u16,
}

/// Dial each alias target and insert it into the pool. A failed dial is logged
/// and does not fail the caller, so config load and SIGHUP stay non-blocking.
async fn prewarm_alias_targets<F, Fut>(targets: Vec<String>, mut dial: F)
where
    F: FnMut(String) -> Fut,
    Fut: std::future::Future<Output = Result<(), String>>,
{
    for target in targets {
        match dial(target.clone()).await {
            Ok(()) => info!(
                event = "alias.prewarmed",
                target = %target,
                "alias iroh connection pre-warmed"
            ),
            Err(e) => warn!(
                event = "alias.prewarm_failed",
                target = %target,
                error = %e,
                "alias connection pre-warm failed; startup continues"
            ),
        }
    }
}

fn spawn_alias_prewarm(
    loaded: &config::LoadedConfig,
    ep: Arc<Endpoint>,
    pool: Arc<ConnectionPool>,
    cfg: Arc<IrohConfig>,
) {
    let targets = loaded.alias_prewarm_targets();
    if targets.is_empty() {
        return;
    }
    info!(
        event = "alias.prewarm_start",
        count = targets.len(),
        "pre-warming alias iroh connections"
    );
    tokio::spawn(async move {
        prewarm_alias_targets(targets, move |target| {
            let ep = Arc::clone(&ep);
            let pool = Arc::clone(&pool);
            let cfg = cfg.clone();
            async move { dial_into_pool(&target, &ep, &pool, &cfg).await }
        })
        .await;
    });
}

async fn dial_into_pool(
    target: &str,
    ep: &Endpoint,
    pool: &ConnectionPool,
    cfg: &IrohConfig,
) -> Result<(), String> {
    let info = parse_z32_subdomain(target).map_err(|e| e.to_string())?;
    let addr = resolve_ticket(&info.node_id_z32).map_err(|e| e.to_string())?;
    if pool.get(&addr.id).is_some() {
        return Ok(());
    }
    let conn = tokio::time::timeout(cfg.connect_timeout, ep.connect(addr.clone(), TCP_FWD_ALPN))
        .await
        .map_err(|_| "connect timeout".to_string())?
        .map_err(|e| e.to_string())?;
    pool.insert(addr.id, conn);
    Ok(())
}

async fn setup_iroh_proxy(
    subdomain: &str,
    header_buf: Vec<u8>,
    ep: &Endpoint,
    pool: &ConnectionPool,
    cfg: &IrohConfig,
    force_fresh: bool,
) -> Result<
    (
        Vec<u8>,
        iroh::endpoint::SendStream,
        iroh::endpoint::RecvStream,
        bool,
        PublicKey,
    ),
    ProxyError,
> {
    let info = parse_z32_subdomain(subdomain)?;
    let port = info.port.unwrap_or(cfg.default_port);
    let addr = resolve_ticket(&info.node_id_z32)?;
    let pubkey = addr.id;

    if force_fresh {
        pool.evict(&pubkey);
    }

    let (conn, pool_hit) = if !force_fresh {
        if let Some(cached) = pool.get(&pubkey) {
            debug!("Pool hit for {}", info.node_id_z32);
            (cached, true)
        } else {
            debug!("Pool miss for {}, connecting...", info.node_id_z32);
            let new_conn =
                tokio::time::timeout(cfg.connect_timeout, ep.connect(addr.clone(), TCP_FWD_ALPN))
                    .await
                    .map_err(|_| ProxyError::ConnectTimeout)?
                    .map_err(|e| ProxyError::ConnectError(e.to_string()))?;
            pool.insert(pubkey, new_conn.clone());
            (new_conn, false)
        }
    } else {
        debug!("Forced fresh connect for {}", info.node_id_z32);
        let new_conn =
            tokio::time::timeout(cfg.connect_timeout, ep.connect(addr.clone(), TCP_FWD_ALPN))
                .await
                .map_err(|_| ProxyError::ConnectTimeout)?
                .map_err(|e| ProxyError::ConnectError(e.to_string()))?;
        pool.insert(pubkey, new_conn.clone());
        (new_conn, false)
    };

    let (mut send, recv) = match conn.open_bi().await {
        Ok(streams) => streams,
        Err(e) => {
            pool.evict(&pubkey);
            debug!(
                "Stale connection for {}, reconnecting: {}",
                info.node_id_z32, e
            );
            let addr = resolve_ticket(&info.node_id_z32)?;
            let new_conn =
                tokio::time::timeout(cfg.connect_timeout, ep.connect(addr, TCP_FWD_ALPN))
                    .await
                    .map_err(|_| ProxyError::ConnectTimeout)?
                    .map_err(|e| ProxyError::ConnectError(e.to_string()))?;
            pool.insert(pubkey, new_conn.clone());
            new_conn
                .open_bi()
                .await
                .map_err(|e| ProxyError::StreamError(e.to_string()))?
        }
    };

    send.write_all(&port.to_be_bytes())
        .await
        .map_err(|e| ProxyError::StreamError(e.to_string()))?;

    Ok((header_buf, send, recv, pool_hit, pubkey))
}

async fn write_error_and_shutdown<W>(w: &mut W, err: &ProxyError)
where
    W: AsyncWrite + Unpin,
{
    let _ = w.write_all(&error_to_http_response(err)).await;
    let _ = w.shutdown().await;
}

async fn forward_headers_and_probe(
    header_buf: &[u8],
    quic_send: &mut iroh::endpoint::SendStream,
    quic_recv: &mut iroh::endpoint::RecvStream,
    probe_timeout: Duration,
    is_pool_hit: bool,
) -> Result<Option<u8>, ProxyError> {
    quic_send
        .write_all(header_buf)
        .await
        .map_err(|e| ProxyError::StreamError(e.to_string()))?;

    if probe_timeout.is_zero() {
        return Ok(None);
    }

    let timeout_err = || {
        if is_pool_hit {
            ProxyError::PoolStale
        } else {
            ProxyError::ResponseTimeout
        }
    };

    let mut fb = [0u8; 1];
    match tokio::time::timeout(probe_timeout, quic_recv.read(&mut fb)).await {
        Ok(Ok(Some(1))) => Ok(Some(fb[0])),
        Ok(Ok(Some(_) | None)) => Err(timeout_err()),
        Ok(Err(e)) => Err(ProxyError::StreamError(e.to_string())),
        Err(_) => Err(timeout_err()),
    }
}

async fn run_proxy<S>(
    stream: S,
    prefix_byte: Option<u8>,
    mut quic_send: iroh::endpoint::SendStream,
    mut quic_recv: iroh::endpoint::RecvStream,
) where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (mut tcp_read, mut tcp_write) = tokio::io::split(stream);

    if let Some(b) = prefix_byte {
        if let Err(e) = tcp_write.write_all(&[b]).await {
            warn!("Failed to write probed first byte to client: {}", e);
            return;
        }
    }

    let client_to_vm = async {
        let r = tokio::io::copy(&mut tcp_read, &mut quic_send).await;
        let _ = quic_send.finish();
        r
    };
    let vm_to_client = async { tokio::io::copy(&mut quic_recv, &mut tcp_write).await };

    let (c2v, v2c) = tokio::join!(client_to_vm, vm_to_client);
    if let Err(e) = c2v {
        if e.kind() != std::io::ErrorKind::ConnectionReset {
            warn!("client->vm error: {}", e);
        }
    }
    if let Err(e) = v2c {
        if e.kind() != std::io::ErrorKind::ConnectionReset {
            warn!("vm->client error: {}", e);
        }
    }
}

// ── Local TCP backend path ──────────────────────────────────────────────────

/// Dial the configured local backend. Returns the connected `TcpStream` or a
/// `ProxyError::LocalBackendUnreachable`. Split out so the caller retains
/// ownership of the client stream and can write a 502 if the dial fails.
async fn dial_local(
    backend: SocketAddr,
    connect_timeout: Duration,
) -> Result<tokio::net::TcpStream, ProxyError> {
    tokio::time::timeout(connect_timeout, tokio::net::TcpStream::connect(backend))
        .await
        .map_err(|_| {
            ProxyError::LocalBackendUnreachable(format!("connect timeout to {}", backend))
        })?
        .map_err(|e| ProxyError::LocalBackendUnreachable(format!("{} → {}", backend, e)))
}

/// One Unix connect, bounded by the same timeout as TCP local dials.
/// The client response never includes `path` or the OS error.
async fn dial_unix(
    path: &std::path::Path,
    connect_timeout: Duration,
) -> Result<tokio::net::UnixStream, ProxyError> {
    dial_unix_inner(tokio::net::UnixStream::connect(path), connect_timeout, path).await
}

async fn dial_unix_inner<F>(
    connect: F,
    connect_timeout: Duration,
    path: &std::path::Path,
) -> Result<tokio::net::UnixStream, ProxyError>
where
    F: std::future::Future<Output = std::io::Result<tokio::net::UnixStream>>,
{
    match tokio::time::timeout(connect_timeout, connect).await {
        Ok(Ok(stream)) => Ok(stream),
        Ok(Err(e)) => {
            warn!(
                event = "call_ingress.unix_connect_failed",
                path = %path.display(),
                error = %e,
                "unix ingress connect failed"
            );
            Err(ProxyError::LocalBackendUnreachable("unix".into()))
        }
        Err(_) => {
            warn!(
                event = "call_ingress.unix_connect_timeout",
                path = %path.display(),
                "unix ingress connect timed out"
            );
            Err(ProxyError::LocalBackendUnreachable("unix-timeout".into()))
        }
    }
}

/// Fixed plaintext refusal for a `require_tls` unix route. No Location.
fn call_ingress_plaintext_denial() -> &'static [u8] {
    b"HTTP/1.1 404 Not Found\r\n\
cache-control: no-store\r\n\
content-security-policy: default-src 'none'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'\r\n\
cross-origin-opener-policy: same-origin\r\n\
cross-origin-resource-policy: same-origin\r\n\
permissions-policy: camera=(), microphone=(), display-capture=()\r\n\
referrer-policy: no-referrer\r\n\
x-content-type-options: nosniff\r\n\
content-type: text/plain; charset=utf-8\r\n\
content-length: 9\r\n\
connection: close\r\n\
\r\n\
not found"
}

/// Forward `header_buf` + the rest of `client` to an already-dialled
/// backend bidirectionally. Does NOT rewrite headers. The caller may already
/// have rewritten the first header block; every later byte is copied raw.
async fn run_proxy_local<S, B>(client: S, backend_stream: B, header_buf: Vec<u8>)
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    B: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (mut bk_read, mut bk_write) = tokio::io::split(backend_stream);
    let (mut cl_read, mut cl_write) = tokio::io::split(client);

    // Forward the already-buffered request bytes first.
    if !header_buf.is_empty() {
        if let Err(e) = bk_write.write_all(&header_buf).await {
            warn!("write header to backend: {}", e);
            return;
        }
    }

    let client_to_backend = async {
        let r = tokio::io::copy(&mut cl_read, &mut bk_write).await;
        let _ = bk_write.shutdown().await;
        r
    };
    let backend_to_client = async {
        let r = tokio::io::copy(&mut bk_read, &mut cl_write).await;
        let _ = cl_write.shutdown().await;
        r
    };

    let (c2b, b2c) = tokio::join!(client_to_backend, backend_to_client);
    if let Err(e) = c2b {
        if e.kind() != std::io::ErrorKind::ConnectionReset {
            warn!("client->backend error: {}", e);
        }
    }
    if let Err(e) = b2c {
        if e.kind() != std::io::ErrorKind::ConnectionReset {
            warn!("backend->client error: {}", e);
        }
    }
}

// ── Connection handler ──────────────────────────────────────────────────────

/// Shared context threaded through the accept loop.
struct AppCtx {
    ep: Arc<Endpoint>,
    pool: Arc<ConnectionPool>,
    routes: Arc<ArcSwap<RouteTable>>,
    iroh_cfg: Arc<IrohConfig>,
    sites_resolver: Option<SitesResolver>,
    park_cache: Arc<sites_mod::ParkSnapshotCache>,
}

/// Which listener accepted the connection. Independent of client headers and
/// of whether the ClientHello carried SNI.
enum ListenerProvenance {
    Plain,
    Tls { sni: Option<String> },
}

impl ListenerProvenance {
    fn sni(&self) -> Option<&str> {
        match self {
            Self::Tls { sni: Some(s) } => Some(s.as_str()),
            _ => None,
        }
    }
}

/// Handle a single incoming connection (plain TCP or TLS).
async fn handle_connection<S>(
    mut stream: S,
    peer: SocketAddr,
    ctx: Arc<AppCtx>,
    provenance: ListenerProvenance,
) where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    // Snapshot the route table — in-flight connections keep this view even
    // across a SIGHUP swap.
    let table = ctx.routes.load_full();

    let header_buf = match read_until_headers(&mut stream, Duration::from_secs(5)).await {
        Ok(buf) => buf,
        Err(e) => {
            warn!("{}: {}", peer, e);
            let _ = stream.write_all(&error_to_http_response(&e)).await;
            let _ = stream.shutdown().await;
            return;
        }
    };

    // HTTP-01 must win before classify/proxy. LE follows a customer CNAME
    // to this :80 with Host=<their apex>; vite must never see the challenge.
    if let Some(resp) = try_serve_http01(&header_buf) {
        let _ = stream.write_all(&resp).await;
        let _ = stream.shutdown().await;
        return;
    }

    let host = match extract_host(&header_buf) {
        Some(h) => h,
        None => {
            let e = ProxyError::MissingHost;
            warn!("{}: {}", peer, e);
            let _ = stream.write_all(&error_to_http_response(&e)).await;
            let _ = stream.shutdown().await;
            return;
        }
    };

    // SNI ≡ first Host on the TLS path, only when the ClientHello carried SNI.
    // Absence of SNI is not a positive TLS assertion for a unix route; that
    // check happens after classify, using listener provenance.
    if let Some(sni) = provenance.sni() {
        let host_bare = host_without_port(&host).to_ascii_lowercase();
        if host_bare != sni.to_ascii_lowercase() {
            let e = ProxyError::MisdirectedRequest;
            warn!("{}: SNI={} Host={} mismatch — 421", peer, sni, host_bare);
            let _ = stream.write_all(&error_to_http_response(&e)).await;
            let _ = stream.shutdown().await;
            return;
        }
    }

    // TLS terminator: the backend sees HTTP. Without this, express-session
    // (Medusa) and friends skip Set-Cookie when cookie.secure is true.
    // Stamped only when SNI was present, matching the historical TCP/TLS path.
    // This rewrites the first header block only. Later requests are raw, so a
    // keep-alive client can put any address in a second X-Forwarded-For.
    // Replace, do not append: this process is the outermost hop.
    let proto = if provenance.sni().is_some() {
        "https"
    } else {
        "http"
    };
    let header_buf = set_or_replace_header(&header_buf, "X-Forwarded-Proto", proto);
    let header_buf = set_or_replace_header(&header_buf, "X-Forwarded-For", &peer.ip().to_string());

    match classify(&table, &host) {
        Disposition::Local(apex, subdomain, backend, fallback) => {
            info!(
                peer = %peer,
                apex = %apex.suffix,
                subdomain = %subdomain,
                route = "local",
                "proxy decision"
            );
            let connect_timeout = ctx.iroh_cfg.connect_timeout;
            if let LocalBackend::Unix(path) = backend {
                match provenance {
                    ListenerProvenance::Plain => {
                        info!(
                            peer = %peer,
                            apex = %apex.suffix,
                            subdomain = %subdomain,
                            "unix route refused on the plain listener"
                        );
                        let _ = stream.write_all(call_ingress_plaintext_denial()).await;
                        let _ = stream.shutdown().await;
                        return;
                    }
                    ListenerProvenance::Tls { sni: None } => {
                        warn!("{}: unix route missing SNI — refusing before dial", peer);
                        let e = ProxyError::MisdirectedRequest;
                        let _ = stream.write_all(&error_to_http_response(&e)).await;
                        let _ = stream.shutdown().await;
                        return;
                    }
                    ListenerProvenance::Tls { sni: Some(_) } => {}
                }
                // One dial. No Iroh/TCP/sites fallback and no retry.
                match dial_unix(&path, connect_timeout).await {
                    Ok(backend_stream) => {
                        run_proxy_local(stream, backend_stream, header_buf).await;
                    }
                    Err(e) => {
                        warn!("{}: unix ingress unavailable", peer);
                        write_error_and_shutdown(&mut stream, &e).await;
                    }
                }
                return;
            }
            let LocalBackend::Tcp(backend) = backend else {
                return;
            };
            match dial_local(backend, connect_timeout).await {
                Ok(backend_stream) => {
                    run_proxy_local(stream, backend_stream, header_buf).await;
                }
                Err(e) => {
                    match &e {
                        ProxyError::LocalBackendUnreachable(detail) => {
                            warn!("{}: local backend unreachable: {}", peer, detail);
                        }
                        _ => warn!("{}: {}", peer, e),
                    }
                    // Phase 3: self-healing failover. If this route retained an
                    // Iroh node from a shadowed alias, serve over the overlay
                    // instead of returning 502 — makes a stale local route
                    // non-fatal.
                    if let Some(target) = fallback {
                        info!(
                            peer = %peer,
                            apex = %apex.suffix,
                            subdomain = %subdomain,
                            route = "iroh-fallback",
                            "local backend unreachable — failing over to retained Iroh alias"
                        );
                        handle_iroh_connection(stream, peer, ctx.clone(), target, header_buf).await;
                    } else {
                        write_error_and_shutdown(&mut stream, &e).await;
                    }
                }
            }
        }
        Disposition::Iroh(apex, subdomain) => {
            info!(
                peer = %peer,
                apex = %apex.suffix,
                subdomain = %subdomain,
                route = "iroh",
                "proxy decision"
            );
            handle_iroh_connection(stream, peer, ctx.clone(), subdomain, header_buf).await;
        }
        Disposition::Parked(apex, subdomain) => {
            let host_bare_owned = host_without_port(&host).to_ascii_lowercase();
            let host_bare = host_bare_owned.as_str();
            let serving_here = parked::is_canonical_host(host_bare);
            info!(
                peer = %peer,
                apex = %apex.suffix,
                subdomain = %subdomain,
                route = if serving_here { "parked" } else { "parked-redirect" },
                "proxy decision"
            );
            if let Some(ref resolver) = ctx.sites_resolver {
                match sites_mod::lookup(resolver, host_bare).await {
                    LookupResult::Hit(backend, site) => {
                        let current = site.current_dir(&resolver.sites_root);
                        if let Some(dir) =
                            sites_serve::resolve_snapshot_dir(&resolver.sites_root, &current).await
                        {
                            info!(
                                peer = %peer,
                                host = %host_bare,
                                route = "sites-static",
                                dir = %dir.display(),
                                "sites alias hit — serving materialized snapshot"
                            );
                            sites_serve::serve_connection(
                                stream,
                                header_buf,
                                dir,
                                current
                                    .parent()
                                    .expect("current has site parent")
                                    .to_path_buf(),
                                ctx.park_cache.resolve(resolver).await,
                                host_bare.to_owned(),
                            )
                            .await;
                            return;
                        }
                        forward_site_or_refuse(
                            stream,
                            header_buf,
                            backend,
                            ctx.iroh_cfg.connect_timeout,
                        )
                        .await;
                        return;
                    }
                    LookupResult::Gone => {
                        let _ = stream.write_all(&gone_response()).await;
                        let _ = stream.shutdown().await;
                        return;
                    }
                    LookupResult::Miss | LookupResult::Error => {}
                }
            }
            let resp = if serving_here {
                let from = parked::origin_from_request(&header_buf);
                parked::http_response(host_bare, &subdomain, from.as_deref())
            } else {
                parked::redirect_to_canonical(host_bare)
            };
            let _ = stream.write_all(&resp).await;
            let _ = stream.shutdown().await;
        }
        Disposition::Reject(
            ref
            e @ (ProxyError::DomainMismatch | ProxyError::EmptySubdomain | ProxyError::NotFound),
        ) => {
            // Nothing in the loaded config serves this Host. Three distinct ways
            // to get here, and a Sites alias can legitimately cover all of them:
            //   - DomainMismatch:  no declared apex matched at all
            //   - EmptySubdomain:  Host IS a declared apex, but no [[route]]
            //                      claims the bare apex (serving an apex like
            //                      `worldtree.network` itself from Sites)
            //   - NotFound:        declared apex, fallthrough="none", and no
            //                      route/alias matched the subdomain
            // Consult the resolver before falling through. On Miss/Error we emit
            // the SAME status this arm would have produced anyway (`e` is
            // preserved), so widening the match cannot change any response that
            // isn't a Sites hit.
            if let Some(ref resolver) = ctx.sites_resolver {
                // HTTP hostnames are case-insensitive; the Mjolnir-side index
                // is keyed on lowercase fqdn, so normalise here before lookup.
                let host_bare_owned = host_without_port(&host).to_ascii_lowercase();
                let host_bare = host_bare_owned.as_str();
                match sites_mod::lookup(resolver, host_bare).await {
                    LookupResult::Hit(backend, site) => {
                        // Preferred path: serve the materialized plaintext
                        // snapshot straight off disk. Only when it isn't there
                        // (published before materialization existed, or a
                        // publish is mid-flight) do we forward to Mjolnir and
                        // let it decrypt per request.
                        let current = site.current_dir(&resolver.sites_root);
                        if let Some(dir) =
                            sites_serve::resolve_snapshot_dir(&resolver.sites_root, &current).await
                        {
                            info!(
                                peer = %peer,
                                host = %host_bare,
                                route = "sites-static",
                                dir = %dir.display(),
                                "sites alias hit — serving materialized snapshot"
                            );
                            sites_serve::serve_connection(
                                stream,
                                header_buf,
                                dir,
                                current
                                    .parent()
                                    .expect("current has site parent")
                                    .to_path_buf(),
                                ctx.park_cache.resolve(resolver).await,
                                host_bare.to_owned(),
                            )
                            .await;
                            return;
                        }
                        debug!(
                            peer = %peer,
                            host = %host_bare,
                            path = %current.display(),
                            "no materialized snapshot — falling back to mjolnir backend"
                        );
                        info!(
                            peer = %peer,
                            host = %host_bare,
                            route = "sites",
                            "sites alias hit — forwarding to mjolnir backend"
                        );
                        forward_site_or_refuse(
                            stream,
                            header_buf,
                            backend,
                            ctx.iroh_cfg.connect_timeout,
                        )
                        .await;
                        return;
                    }
                    LookupResult::Gone => {
                        let _ = stream.write_all(&gone_response()).await;
                        let _ = stream.shutdown().await;
                        return;
                    }
                    LookupResult::Miss => {
                        info!(
                            peer = %peer,
                            host = %host_bare,
                            route = "parked-redirect",
                            "unknown site — redirecting to berth"
                        );
                        let _ = stream
                            .write_all(&parked::redirect_to_canonical(host_bare))
                            .await;
                        let _ = stream.shutdown().await;
                        return;
                    }
                    LookupResult::Error => {
                        warn!(
                            peer = %peer,
                            host = %host,
                            "sites resolver error"
                        );
                        // Fall through to the existing 404 below.
                    }
                }
            }
            warn!(
                peer = %peer,
                host = %host,
                error = %e,
                "proxy rejection"
            );
            let _ = stream.write_all(&error_to_http_response(e)).await;
            let _ = stream.shutdown().await;
        }
        Disposition::Reject(e) => {
            warn!(
                peer = %peer,
                host = %host,
                error = %e,
                "proxy rejection"
            );
            let _ = stream.write_all(&error_to_http_response(&e)).await;
            let _ = stream.shutdown().await;
        }
    }
}

/// Iroh fallthrough: resolve z32 subdomain, pool-aware dial, forward headers.
async fn handle_iroh_connection<S>(
    mut stream: S,
    peer: SocketAddr,
    ctx: Arc<AppCtx>,
    subdomain: String,
    header_buf: Vec<u8>,
) where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let response_timeout = ctx.iroh_cfg.response_timeout;
    let pool_probe_timeout = ctx.iroh_cfg.pool_probe_timeout;

    let mut cached_headers: Option<Vec<u8>> = Some(header_buf);

    for attempt in 0u32..2 {
        let force_fresh = attempt > 0;
        let hdrs = cached_headers.take().unwrap_or_default();
        match setup_iroh_proxy(
            &subdomain,
            hdrs,
            &ctx.ep,
            &ctx.pool,
            &ctx.iroh_cfg,
            force_fresh,
        )
        .await
        {
            Ok((header_buf, mut quic_send, mut quic_recv, pool_hit, pubkey)) => {
                info!(
                    "{}: proxying{}",
                    peer,
                    if pool_hit {
                        " (pooled)"
                    } else if force_fresh {
                        " (fresh retry)"
                    } else {
                        " (fresh)"
                    }
                );

                let probe = if pool_hit && !pool_probe_timeout.is_zero() {
                    pool_probe_timeout
                } else {
                    response_timeout
                };

                match forward_headers_and_probe(
                    &header_buf,
                    &mut quic_send,
                    &mut quic_recv,
                    probe,
                    pool_hit,
                )
                .await
                {
                    Ok(first_byte) => {
                        run_proxy(stream, first_byte, quic_send, quic_recv).await;
                        return;
                    }
                    Err(e) => {
                        if matches!(e, ProxyError::PoolStale) && attempt == 0 {
                            warn!(
                                "{}: pool probe timed out after {:?}, evicting and retrying fresh",
                                peer, pool_probe_timeout
                            );
                            ctx.pool.evict(&pubkey);
                            let _ = quic_send.finish();
                            cached_headers = Some(header_buf);
                            continue;
                        }
                        warn!("{}: {}", peer, e);
                        write_error_and_shutdown(&mut stream, &e).await;
                        return;
                    }
                }
            }
            Err(e) => {
                warn!("{}: {}", peer, e);
                let _ = stream.write_all(&error_to_http_response(&e)).await;
                let _ = stream.shutdown().await;
                return;
            }
        }
    }
}

// ── Signal helpers ──────────────────────────────────────────────────────────

async fn shutdown_signal() {
    let ctrl_c = tokio::signal::ctrl_c();
    #[cfg(unix)]
    {
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("failed to register SIGTERM handler");
        tokio::select! {
            _ = ctrl_c => {}
            _ = term.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        ctrl_c.await.ok();
    }
}

// ── CLI ──────────────────────────────────────────────────────────────────────

/// Mjolnir web gateway. With no subcommand, runs the reverse-proxy server.
#[derive(Debug, Parser)]
#[command(name = "mjolnir-gateway", version)]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Certificate management (HTTP-01 issuance; `--manual` for DNS-01 TXT).
    Cert {
        #[command(subcommand)]
        command: CertCommands,
    },
    /// Load the gateway configuration without serving.
    Config {
        #[command(subcommand)]
        command: ConfigCommands,
    },
    /// Ask the running gateway what it serves.
    Serving {
        /// Hostname to classify against the live table.
        host: Option<String>,
        /// Socket path. Defaults to `/run/mjolnir-gateway/serving.sock`.
        #[arg(long)]
        socket: Option<PathBuf>,
    },
}

#[derive(Debug, Subcommand)]
enum ConfigCommands {
    /// Validate the configuration and print one JSON object.
    Check {
        /// Required. The only stdout format.
        #[arg(long)]
        json: bool,
        /// Base file. Defaults to `/etc/mjolnir/gateway.toml` and does not
        /// read `GATEWAY_CONFIG`.
        #[arg(long)]
        config: Option<PathBuf>,
        /// `FILE=CANDIDATE`. `FILE` is a bare name in `gateway.d`.
        #[arg(long)]
        replace: Option<String>,
        /// A requests file to report on, in place of the one beside the base
        /// file.
        #[arg(long)]
        requests: Option<PathBuf>,
    },
    /// Print `local`, `iroh`, `parked` or `reject`.
    Classify {
        host: String,
        #[arg(long)]
        config: Option<PathBuf>,
        /// Print one JSON object: the class, and which issuer the name has.
        #[arg(long)]
        json: bool,
        /// As for `check`.
        #[arg(long)]
        requests: Option<PathBuf>,
    },
}

#[derive(Debug, Subcommand)]
enum CertCommands {
    /// Issue a certificate. Default is HTTP-01 (name must already reach this
    /// gateway). `--manual` runs ACME DNS-01, prints the required TXT records,
    /// and waits for the operator to add them (no Cloudflare token needed).
    Issue {
        /// Manual DNS-01: print TXT records and wait for operator confirmation.
        #[arg(long)]
        manual: bool,
        /// Domain (SAN). Repeat for multiple: `--domain a --domain b`.
        #[arg(long = "domain")]
        domains: Vec<String>,
        /// ACME account contact email.
        #[arg(long)]
        email: String,
        /// Output directory for fullchain.pem + privkey.pem (and ACME state).
        #[arg(long)]
        out: PathBuf,
        /// Use Let's Encrypt staging directory.
        #[arg(long)]
        staging: bool,
        /// HTTP-01 webroot. The running daemon serves this dir; the one-shot
        /// issuer plants challenge files here. Ignored with `--manual`.
        #[arg(long, default_value = "/var/lib/mjolnir-gateway/http-01")]
        http01_dir: PathBuf,
        /// User that should own `fullchain.pem` and `privkey.pem`. The gateway
        /// runs as `mjolnir` and cannot read a `0600` key owned by root.
        /// The private key stays mode `0600`.
        #[arg(long)]
        owner: Option<String>,
    },
    /// Who may replace a name's certificate in the gateway's store.
    Authority {
        #[command(subcommand)]
        command: AuthorityCommands,
    },
}

#[derive(Debug, Subcommand)]
enum AuthorityCommands {
    /// Print the record, the declaration, and what the issuer will do.
    Show {
        name: String,
        /// Base file. Defaults to `/etc/mjolnir/gateway.toml`.
        #[arg(long)]
        config: Option<PathBuf>,
    },
    /// Replace the record. Run it as the gateway's user. It does not wake the
    /// issuer: `systemctl reload mjolnir-gateway` starts a pass.
    Set {
        name: String,
        /// `dns-01`, `http-01` or `request`.
        word: String,
    },
}

/// `cert authority`: reads the store and the configuration on disk, and does
/// not talk to the running gateway.
fn run_authority(command: &AuthorityCommands) -> Result<String, String> {
    use mjolnir_gateway::authority;
    let store = state_root().join("acme");
    match command {
        AuthorityCommands::Set { name, word } => authority::set(&store, name, word),
        AuthorityCommands::Show { name, config } => {
            let path = config.clone().unwrap_or_else(default_config);
            let loaded = config::load_with(&path, config::LoadMode::Classify, None)
                .map_err(|err| format!("{}: {err}", path.display()))?;
            let requested = offline_requests(&path, None)?;
            let declared = mjolnir_gateway::declare::Declared::new(&loaded.declared, &requested);
            authority::show(&store, &declared, loaded.acme.enabled, name)
        }
    }
}

fn default_config() -> PathBuf {
    PathBuf::from("/etc/mjolnir/gateway.toml")
}

/// The user the gateway runs as: the owner of its state directory, which it
/// makes itself or is given. Without one, whoever asks.
fn gateway_user() -> u32 {
    use std::os::unix::fs::MetadataExt;
    match std::fs::metadata(state_root()) {
        Ok(meta) => meta.uid(),
        // SAFETY: no arguments, no failure.
        Err(_) => unsafe { libc::geteuid() },
    }
}

/// The names of the requests file for an offline command. One that was named
/// on the command line has to be there and be accepted. The one beside the
/// base file is read as the gateway reads it at a start, with the same rules
/// for a link, the owner and the mode: refused is empty.
fn offline_requests(base: &Path, named: Option<&Path>) -> Result<Vec<String>, String> {
    use mjolnir_gateway::requests::{self, Read};
    let path = named
        .map(Path::to_path_buf)
        .unwrap_or_else(|| requests::path_beside(base));
    let read = if named.is_some() {
        requests::read(&path)
    } else {
        requests::read_live_as(&path, gateway_user())
    };
    let problem = match read {
        Read::Accepted(accepted) => return Ok(accepted.names),
        Read::Missing if named.is_none() => return Ok(Vec::new()),
        Read::Missing => "there is no such file",
        Read::Refused { kind, .. } => kind.as_str(),
    };
    let problem = format!("requests file {} refused: {problem}", path.display());
    if named.is_some() {
        return Err(problem);
    }
    eprintln!("{problem}; no name counts as requested");
    Ok(Vec::new())
}

fn issuance_snapshot(
    loaded: &config::Loaded,
    acme_dir: &Path,
    requests: &Arc<mjolnir_gateway::requests::InForce>,
) -> mjolnir_gateway::issuer::Snapshot {
    let acme = &loaded.acme;
    #[allow(unused_mut)]
    let mut snapshot = mjolnir_gateway::issuer::Snapshot {
        enabled: acme.enabled,
        directory: acme_dir.to_path_buf(),
        email: acme.email.clone(),
        directory_url: acme.directory.clone(),
        token_file: acme.cloudflare_api_token_file.clone(),
        declared: mjolnir_gateway::declare::Declared::shared(&loaded.declared, requests.names()),
        requests: Arc::clone(requests),
        renew_before: loaded.acme_renew_before(),
        cloudflare_base: mjolnir_gateway::cloudflare::BASE_URL.to_owned(),
        attempt_budget: mjolnir_gateway::issuer::ATTEMPT_BUDGET,
        propagation: mjolnir_gateway::issuer::PROPAGATION,
        http_timeout: Duration::from_secs(30),
        poll_every: Duration::from_secs(2),
        pass_interval: mjolnir_gateway::issuer::TICK,
        account_retry: mjolnir_gateway::issuer::ACCOUNT_RETRY,
        local_retry: mjolnir_gateway::issuer::LOCAL_RETRY,
    };
    #[cfg(feature = "issuance-test-hooks")]
    test_snapshot(&mut snapshot);
    snapshot
}

/// Loopback addresses and short timings for the tests.
#[cfg(feature = "issuance-test-hooks")]
fn test_snapshot(snapshot: &mut mjolnir_gateway::issuer::Snapshot) {
    use mjolnir_gateway::hooks::var;
    let millis = |key: &str| {
        var(key)
            .and_then(|value| value.parse::<u64>().ok())
            .map(Duration::from_millis)
    };
    if let Some(base) = var("MJOLNIR_TEST_CLOUDFLARE_API") {
        snapshot.cloudflare_base = base;
    }
    if let Some(value) = millis("MJOLNIR_TEST_ATTEMPT_BUDGET_MS") {
        snapshot.attempt_budget = value;
    }
    if let Some(value) = millis("MJOLNIR_TEST_PROPAGATION_MS") {
        snapshot.propagation = value;
    }
    if let Some(value) = millis("MJOLNIR_TEST_HTTP_TIMEOUT_MS") {
        snapshot.http_timeout = value;
    }
    if let Some(value) = millis("MJOLNIR_TEST_ORDER_POLL_MS") {
        snapshot.poll_every = value;
    }
    if let Some(value) = millis("MJOLNIR_TEST_PASS_INTERVAL_MS") {
        snapshot.pass_interval = value;
    }
    if let Some(value) = millis("MJOLNIR_TEST_ACCOUNT_RETRY_MS") {
        snapshot.account_retry = value;
    }
    if let Some(value) = millis("MJOLNIR_TEST_LOCAL_RETRY_MS") {
        snapshot.local_retry = value;
    }
}

/// Hold the publisher at a named step in a test build. A no-op otherwise.
fn gate(step: &'static str) {
    #[cfg(feature = "issuance-test-hooks")]
    tokio::task::block_in_place(|| mjolnir_gateway::hooks::gate(step));
    #[cfg(not(feature = "issuance-test-hooks"))]
    let _ = step;
}

fn assemble_catalog(
    loaded: &config::LoadedConfig,
    acme_dir: &Path,
) -> mjolnir_gateway::catalog::Catalog {
    store_catalog_from(None, loaded, acme_dir)
}

fn store_catalog_from(
    previous: Option<&mjolnir_gateway::catalog::Catalog>,
    loaded: &config::LoadedConfig,
    acme_dir: &Path,
) -> mjolnir_gateway::catalog::Catalog {
    use mjolnir_gateway::catalog::{material_from_pem, rebuild, StaticLoad};
    let empty = mjolnir_gateway::catalog::Catalog::default();
    let previous = previous.unwrap_or(&empty);
    // `unread` are the stored names whose live certificate stays: the store
    // or the one file was there and could not be read. A file that is gone is
    // not among them, and with ACME off nothing stored is served at all.
    let (stored, unread, combined) = if loaded.acme.enabled {
        let (stored, unread) = match mjolnir_gateway::store::load_bundles(acme_dir) {
            Ok((stored, unread)) => {
                for name in unread
                    .iter()
                    .filter(|name| previous.stored.contains_key(*name))
                {
                    warn!(
                        name = %name,
                        "stored certificate was not read; keeping the one already served"
                    );
                }
                (stored, unread)
            }
            Err(err) => {
                warn!(
                    error = %err,
                    path = %acme_dir.display(),
                    "stored certificates were not read; keeping the certificates already served"
                );
                (Vec::new(), previous.stored.keys().cloned().collect())
            }
        };
        (stored, unread, read_combined(acme_dir, previous))
    } else {
        (Vec::new(), Vec::new(), None)
    };
    let static_owned = match (&loaded.tls_cert_path, &loaded.tls_key_path) {
        (Some(cert), Some(key)) => {
            match (
                mjolnir_gateway::files::read_regular(cert, mjolnir_gateway::files::MAX_PEM),
                mjolnir_gateway::files::read_regular(key, mjolnir_gateway::files::MAX_PEM),
            ) {
                (Ok(chain), Ok(key_pem)) => match material_from_pem(&chain, Some(&key_pem)) {
                    Some(material) => Some(Ok(material)),
                    None => Some(Err(())),
                },
                _ => Some(Err(())),
            }
        }
        _ => None,
    };
    let static_load = match static_owned.as_ref() {
        None => StaticLoad::Unconfigured,
        Some(Ok(material)) => StaticLoad::Loaded(material),
        Some(Err(())) => StaticLoad::Failed,
    };
    let mut next = rebuild(
        previous,
        &loaded.extra_certs,
        &stored,
        combined,
        static_load,
        loaded.apexes.iter().map(|a| a.suffix.clone()).collect(),
        loaded.tls_expiry_fail(),
        loaded.acme.enabled,
    );
    for name in unread {
        if let Some(live) = previous.stored.get(&name) {
            next.stored.insert(name, live.clone());
        }
    }
    for (name, _) in &stored {
        if let Some(entry) = next.stored.get_mut(name) {
            entry.produced_by = mjolnir_gateway::store::produced_by(acme_dir, name, &entry.sha256);
        }
    }
    next
}

fn read_combined(
    acme_dir: &Path,
    previous: &mjolnir_gateway::catalog::Catalog,
) -> Option<mjolnir_gateway::catalog::Material> {
    match legacy_combined(acme_dir) {
        CombinedRead::Present(material) => Some(material),
        CombinedRead::Absent => None,
        CombinedRead::Failed(err) => {
            warn!(error = %err, "combined certificate was not read; keeping the one already served");
            previous.combined.clone()
        }
    }
}

struct PublishState {
    source: config::ConfigSource,
    config_path: PathBuf,
    state_root: PathBuf,
    state_dir: PathBuf,
    routes: Arc<ArcSwap<mjolnir_gateway::route::RouteTable>>,
    catalog: Arc<ArcSwap<mjolnir_gateway::catalog::Catalog>>,
    issuer: mjolnir_gateway::issuer::Handle,
    /// The requests list the issuer holds.
    requests: Arc<mjolnir_gateway::requests::InForce>,
    renewal: Arc<std::sync::Mutex<(RenewalGaps, Duration)>>,
    initial_listen: Option<SocketAddr>,
    initial_listen_tls: Option<SocketAddr>,
    initial_quic: Option<config::QuicListener>,
    ep: Arc<Endpoint>,
    pool: Arc<ConnectionPool>,
    iroh_cfg: Arc<IrohConfig>,
    /// Digest of the configuration whose table is live.
    digest: String,
    /// `applied-config` holds `digest`. False after a write that failed.
    marker_written: bool,
    serving: Option<mjolnir_gateway::serving::Writer>,
}

/// How often a marker that could not be written is tried again.
const MARKER_RETRY: Duration = Duration::from_secs(2);

/// The one writer of the route table, the certificate catalog and the marker.
/// It takes one reload or one issued certificate at a time, so neither can
/// undo the other, and a signal that arrives during a reload starts the next.
async fn run_publisher(
    mut stored: tokio::sync::mpsc::UnboundedReceiver<mjolnir_gateway::issuer::StoredCert>,
    reload: Arc<tokio::sync::Notify>,
    mut live: PublishState,
) {
    install_marker(&mut live).await;
    let mut issuing = true;
    loop {
        tokio::select! {
            biased;
            incoming = stored.recv(), if issuing => match incoming {
                Some(cert) => publish_stored(&live, cert),
                None => {
                    error!("the issuer is gone; certificates are no longer renewed");
                    issuing = false;
                }
            },
            _ = reload.notified() => {
                reload_from_disk(&mut live).await;
                gate("reload:done");
            }
            _ = tokio::time::sleep(MARKER_RETRY), if !live.marker_written => {
                install_marker(&mut live).await;
            }
        }
    }
}

/// Write the marker for the table that is live.
async fn install_marker(live: &mut PublishState) {
    let root = live.state_root.clone();
    let digest = live.digest.clone();
    let installed = tokio::task::spawn_blocking(move || {
        mjolnir_gateway::publish::install_applied(&root, &digest)
    })
    .await
    .unwrap_or_else(|err| Err(std::io::Error::other(err)));
    if let Err(err) = &installed {
        if live.marker_written {
            error!(error = %err, "applied-config was not written; retrying");
        }
    }
    live.marker_written = installed.is_ok();
}

/// Serve a certificate the issuer stored. It changes no route, so the marker
/// is not involved and nothing here can fail or wait on a disk.
fn publish_stored(live: &PublishState, cert: mjolnir_gateway::issuer::StoredCert) {
    gate("cert:start");
    let next =
        mjolnir_gateway::catalog::insert_material(&live.catalog.load(), &cert.name, cert.material);
    live.catalog.store(Arc::new(next));
    if let Ok(mut guard) = live.renewal.lock() {
        guard.0 = reminders_from_catalog(&live.catalog.load());
    }
    info!(name = %cert.name, "stored certificate is now served");
    gate("cert:served");
}

async fn reload_from_disk(live: &mut PublishState) {
    let tracked = match &live.serving {
        Some(serving) => serving.begin(),
        None => false,
    };
    gate("reload:start");
    let source = live.source;
    let config_path = live.config_path.clone();
    let state_dir = live.state_dir.clone();
    let previous = live.catalog.load_full();
    let built = tokio::task::spawn_blocking(move || {
        let reload = match source {
            config::ConfigSource::Toml => config::load_existing(&config_path),
            config::ConfigSource::Env => config::load_from_env(),
        };
        match reload {
            Ok(loaded) => {
                // The base files are read, and the requests file is not.
                mjolnir_gateway::hooks::gate("reload:base_read");
                let next = store_catalog_from(Some(previous.as_ref()), &loaded, &state_dir);
                let requests = mjolnir_gateway::requests::read_live(
                    &mjolnir_gateway::requests::path_beside(&config_path),
                );
                Ok((loaded, next, requests))
            }
            Err(err) => {
                error!("SIGHUP: config reload failed, keeping previous: {err}");
                Err(mjolnir_gateway::serving::RejectionKind::from_load(&err))
            }
        }
    })
    .await;
    let (new_loaded, next_catalog, requests_read) = match built {
        Ok(Ok(pair)) => pair,
        Ok(Err(kind)) => {
            if tracked {
                if let Some(serving) = &live.serving {
                    serving.finish_refused(kind);
                }
            }
            return;
        }
        Err(err) => {
            error!("SIGHUP: config reload task failed, keeping previous: {err}");
            if tracked {
                if let Some(serving) = &live.serving {
                    serving.finish_refused(mjolnir_gateway::serving::RejectionKind::Internal);
                }
            }
            return;
        }
    };
    if new_loaded.listen != live.initial_listen
        || new_loaded.listen_tls != live.initial_listen_tls
        || new_loaded.quic != live.initial_quic
    {
        warn!("SIGHUP: listener settings changed — ignored (listener change requires restart)");
    }
    let requests = Arc::new(live.requests.after(&requests_read));
    log_requests_read(&requests_read, &live.requests);
    tokio::task::block_in_place(|| live.issuer.note_read((&requests_read).into()));
    gate("reload:built");
    let new_table = Arc::new(RouteTable::from_config(&new_loaded));
    let route_count = new_table.route_count();
    let apex_count = new_table.apex_count();
    let digest = new_loaded.digest.clone();
    let published = {
        let routes = Arc::clone(&live.routes);
        let catalog = Arc::clone(&live.catalog);
        let root = live.state_root.clone();
        let digest = digest.clone();
        let serving = live.serving.clone();
        let loaded = new_loaded.clone();
        let table = Arc::clone(&new_table);
        tokio::task::spawn_blocking(move || {
            mjolnir_gateway::publish::publish(&root, &digest, || {
                let mut retired_routes = None;
                let mut retired_catalog = None;
                let swap_tables = || {
                    retired_routes = Some(mjolnir_gateway::serving::retire(
                        &routes,
                        Arc::clone(&table),
                    ));
                    retired_catalog = Some(catalog.swap(Arc::new(next_catalog)));
                };
                if tracked {
                    if let Some(serving) = &serving {
                        serving.finish_load(Arc::clone(&table), &loaded, swap_tables);
                    } else {
                        swap_tables();
                    }
                } else {
                    swap_tables();
                }
                drop(retired_routes);
                drop(retired_catalog);
            })
        })
        .await
        .unwrap_or_else(|err| Err(std::io::Error::other(err)))
    };
    match published {
        Ok(mjolnir_gateway::publish::Published::Confirmed) => live.marker_written = true,
        Ok(mjolnir_gateway::publish::Published::Unconfirmed(err)) => {
            error!(error = %err, "applied-config was not written; the new table is live, retrying");
            live.marker_written = false;
        }
        Err(err) => {
            error!(error = %err, "reload was not published; the previous table stays live");
            if tracked {
                if let Some(serving) = &live.serving {
                    serving.finish_refused(mjolnir_gateway::serving::RejectionKind::Marker);
                }
            }
            return;
        }
    }
    live.digest = digest;
    info!(
        event = "config.reloaded",
        apex_count, route_count, "route table swapped"
    );
    if let Ok(mut guard) = live.renewal.lock() {
        guard.0 = reminders_from_catalog(&live.catalog.load());
        guard.1 = new_loaded.acme_renew_before();
        warn_renewal_gaps(&guard.0, guard.1);
    }
    spawn_alias_prewarm(
        &new_loaded,
        Arc::clone(&live.ep),
        Arc::clone(&live.pool),
        Arc::clone(&live.iroh_cfg),
    );
    // Last: from here on the certificate declarations and the requests list
    // of this load are in force. It waits for a section of the issuer that is
    // going on, which is a few file writes.
    let snapshot = issuance_snapshot(&new_loaded, &live.state_dir, &requests);
    tokio::task::block_in_place(|| live.issuer.publish(snapshot));
    live.requests = requests;
}

/// Say once per file what was not taken from it.
fn log_requests_read(
    read: &mjolnir_gateway::requests::Read,
    previous: &mjolnir_gateway::requests::InForce,
) {
    use mjolnir_gateway::requests::Read;
    match read {
        Read::Refused { kind, sha256 } => warn!(
            event = "requests.refused",
            kind = kind.as_str(),
            sha256 = sha256.as_deref().unwrap_or("-"),
            "certificate requests were not accepted; the previous list stays in force"
        ),
        Read::Accepted(file)
            if file.skipped + file.over_limit > 0
                && previous.sha256() != Some(file.sha256.as_str()) =>
        {
            warn!(
                event = "requests.skipped",
                skipped = file.skipped,
                over_limit = file.over_limit,
                "some certificate requests were not taken"
            );
        }
        _ => {}
    }
}

enum CombinedRead {
    Present(mjolnir_gateway::catalog::Material),
    Absent,
    Failed(String),
}

fn read_one(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match mjolnir_gateway::files::read_regular(path, mjolnir_gateway::files::MAX_PEM) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err.to_string()),
    }
}

fn legacy_combined(acme_dir: &Path) -> CombinedRead {
    let chain = match read_one(&acme_dir.join("fullchain.pem")) {
        Ok(bytes) => bytes,
        Err(err) => return CombinedRead::Failed(err),
    };
    let key = match read_one(&acme_dir.join("privkey.pem")) {
        Ok(bytes) => bytes,
        Err(err) => return CombinedRead::Failed(err),
    };
    match (chain, key) {
        (None, None) => CombinedRead::Absent,
        (Some(chain), Some(key)) => {
            match mjolnir_gateway::catalog::material_from_pem(&chain, Some(&key)) {
                Some(material) => CombinedRead::Present(material),
                None => CombinedRead::Failed("combined certificate did not parse".into()),
            }
        }
        _ => CombinedRead::Failed("combined certificate pair is incomplete".into()),
    }
}

/// How a host is routed and which issuer its name has. A gateway without a
/// base file orders nothing, so it declares nothing.
fn classify_json(
    base: &Path,
    host: &str,
    requests: Option<&Path>,
) -> Result<config::ClassifyFile, String> {
    let host = mjolnir_gateway::route::normalize_host(host);
    let loaded = match config::load_with(base, config::LoadMode::Classify, None) {
        Ok(loaded) => loaded,
        Err(config::ConfigError::Missing) => {
            return Ok(config::ClassifyFile {
                version: 1,
                host,
                class: "reject",
                http01: false,
                declared: None,
            });
        }
        Err(err) => return Err(err.to_string()),
    };
    let requested = offline_requests(base, requests)?;
    let declared = mjolnir_gateway::declare::Declared::new(&loaded.declared, &requested);
    Ok(config::ClassifyFile {
        version: 1,
        class: RouteTable::from_config(&loaded).class_word(&host),
        http01: loaded.acme.enabled,
        declared: declared.get(&host).cloned(),
        host,
    })
}

/// Offline config commands. Stdout is only the JSON object or the one word.
/// Logs and failures go to stderr. `GATEWAY_CONFIG` is not consulted.
async fn run_config(command: &ConfigCommands) -> Result<(), Box<dyn std::error::Error>> {
    match command {
        ConfigCommands::Check {
            json,
            config,
            replace,
            requests,
        } => {
            if !json {
                eprintln!("config check requires --json");
                std::process::exit(1);
            }
            let path = config
                .clone()
                .unwrap_or_else(|| std::path::PathBuf::from("/etc/mjolnir/gateway.toml"));
            let replacement = match replace {
                Some(spec) => match spec.split_once('=') {
                    Some((file, candidate)) => {
                        let bytes = match mjolnir_gateway::files::read_regular(
                            std::path::Path::new(candidate),
                            mjolnir_gateway::files::MAX_CONFIG,
                        ) {
                            Ok(bytes) => bytes,
                            Err(e) => {
                                eprintln!("cannot read candidate {candidate}: {e}");
                                std::process::exit(1);
                            }
                        };
                        Some(config::ReplaceFile {
                            file_name: file.to_owned(),
                            bytes,
                        })
                    }
                    None => {
                        eprintln!("--replace must be FILE=CANDIDATE");
                        std::process::exit(1);
                    }
                },
                None => None,
            };
            match config::load_with(&path, config::LoadMode::Check, replacement.as_ref()) {
                Ok(loaded) => {
                    let requested = match offline_requests(&path, requests.as_deref()) {
                        Ok(names) => names,
                        Err(err) => {
                            eprintln!("{err}");
                            std::process::exit(1);
                        }
                    };
                    let body =
                        serde_json::to_string(&config::check_file_with(&loaded, &requested))?;
                    println!("{body}");
                    Ok(())
                }
                Err(e) => {
                    eprintln!("{e}");
                    std::process::exit(1);
                }
            }
        }
        ConfigCommands::Classify {
            host,
            config,
            json,
            requests,
        } => {
            let path = config.clone().unwrap_or_else(default_config);
            if *json {
                match classify_json(&path, host, requests.as_deref()) {
                    Ok(answer) => println!("{}", serde_json::to_string(&answer)?),
                    Err(err) => {
                        eprintln!("{err}");
                        std::process::exit(1);
                    }
                }
                return Ok(());
            }
            match config::load_with(&path, config::LoadMode::Classify, None) {
                Ok(loaded) => {
                    let table = RouteTable::from_config(&loaded);
                    println!("{}", table.class_word(host));
                    Ok(())
                }
                Err(config::ConfigError::Missing) => {
                    println!("reject");
                    Ok(())
                }
                Err(e) => {
                    eprintln!("{e}");
                    std::process::exit(1);
                }
            }
        }
    }
}

/// The one-shot issuer must not write the daemon's per-name store or replace
/// the legacy combined files the daemon only reads.
fn resolve_prefix(path: &Path) -> PathBuf {
    let mut current = path.to_path_buf();
    let mut tail = Vec::new();
    loop {
        if let Ok(resolved) = current.canonicalize() {
            let mut out = resolved;
            for part in tail.iter().rev() {
                out.push(part);
            }
            return out;
        }
        match current.file_name() {
            Some(name) if current.parent().is_some() => {
                tail.push(name.to_os_string());
                current.pop();
            }
            _ => return path.to_path_buf(),
        }
    }
}

/// The daemon's state directory. systemd sets `STATE_DIRECTORY`.
fn state_root() -> PathBuf {
    std::env::var_os("STATE_DIRECTORY")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/var/lib/mjolnir-gateway"))
}

/// Refuse the daemon store and anything inside it, including through a symlink.
/// An ordinary directory that already holds certificate files is allowed.
fn refuse_daemon_store(out: &Path, state_root: &Path) -> Result<(), String> {
    let daemon = resolve_prefix(&state_root.join("acme"));
    let target = resolve_prefix(out);
    if target == daemon || target.starts_with(&daemon) {
        return Err(
            "refusing to write inside the gateway certificate store; that directory belongs to the daemon"
                .into(),
        );
    }
    Ok(())
}

/// HTTP-01 cannot prove `*.example.com`. Refuse before we talk to LE.
fn reject_http01_wildcards(domains: &[String]) -> Result<(), String> {
    if domains.iter().any(|d| d.starts_with("*.")) {
        Err("HTTP-01 cannot issue wildcards (v1); use --manual for DNS-01 TXT".into())
    } else {
        Ok(())
    }
}

/// Run the cert-issuance subcommand. Returns without starting the server.
async fn run_cert_issue(
    manual: bool,
    domains: Vec<String>,
    email: String,
    out: PathBuf,
    staging: bool,
    http01_dir: PathBuf,
    owner: Option<String>,
) -> Result<(), Box<dyn std::error::Error>> {
    if domains.is_empty() {
        return Err("at least one --domain is required".into());
    }
    refuse_daemon_store(&out, &state_root())?;
    if !manual {
        reject_http01_wildcards(&domains)?;
    }

    let directory_url = if staging {
        "https://acme-staging-v02.api.letsencrypt.org/directory".to_owned()
    } else {
        "https://acme-v02.api.letsencrypt.org/directory".to_owned()
    };
    #[cfg(feature = "issuance-test-hooks")]
    let directory_url =
        mjolnir_gateway::hooks::var("MJOLNIR_TEST_ACME_DIRECTORY").unwrap_or(directory_url);

    let cfg = mjolnir_gateway::acme::AcmeConfig {
        directory_url,
        email,
        domains,
        state_dir: out.clone(),
        renew_before: Duration::from_secs(30 * 24 * 3600),
    };

    let issued = if manual {
        mjolnir_gateway::acme::issue_manual(&cfg, |records| {
            use std::io::Write as _;
            let instructions = mjolnir_gateway::acme::manual_dns_instructions(records);
            eprint!("{}", instructions);
            let _ = std::io::stderr().flush();
            // Block on the operator: read (and discard) a line from stdin.
            let mut line = String::new();
            std::io::stdin().read_line(&mut line)?;
            Ok(())
        })
        .await?
    } else {
        mjolnir_gateway::acme::issue_http01(&cfg, &http01_dir).await?
    };

    let fullchain = out.join("fullchain.pem");
    let privkey = out.join("privkey.pem");
    println!("Certificate issued:");
    println!("  fullchain: {}", fullchain.display());
    println!("  privkey:   {}", privkey.display());
    println!(
        "  not_after: {}",
        humantime::format_rfc3339_seconds(issued.not_after)
    );
    if let Some(owner) = owner {
        mjolnir_gateway::acme::install_cert_owner(&out, &owner)?;
        println!("  owner:     {owner} (privkey 0600, fullchain 0640)");
    } else if manual {
        eprintln!(
            "warning: cert and key are mode 0600 owned by the current user. \
             The gateway (User=mjolnir) cannot read them. Re-run with --owner mjolnir."
        );
    }
    if manual {
        eprintln!(
            "note: `cert issue --manual` is not renewed by the ACME timer. \
             Re-issue before not_after, or install the files as a [[cert]] entry \
             (the gateway logs cert.renewal_reminder inside the renew-before window)."
        );
    }
    Ok(())
}

/// The Iroh endpoint, and a guard that must live as long as it does.
async fn bind_endpoint(
) -> Result<(Endpoint, Box<dyn std::any::Any + Send>), Box<dyn std::error::Error>> {
    // A test runs with no relay and no address lookup, so it stays on loopback.
    #[cfg(feature = "issuance-test-hooks")]
    if mjolnir_gateway::hooks::var("MJOLNIR_TEST_RELAY").as_deref() == Some("off") {
        let endpoint = Endpoint::builder(iroh::endpoint::presets::Minimal)
            .relay_mode(iroh::endpoint::RelayMode::Disabled)
            .bind()
            .await?;
        return Ok((endpoint, Box::new(())));
    }
    let (endpoint, monitor) =
        mjolnir_protocol::relay::bind(Endpoint::builder(iroh::endpoint::presets::N0)).await?;
    Ok((endpoint, Box::new(monitor)))
}

// ── Main ─────────────────────────────────────────────────────────────────────

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .try_init()
        .ok();

    rustls::crypto::ring::default_provider()
        .install_default()
        .expect("failed to install rustls crypto provider");

    // ── CLI dispatch ──────────────────────────────────────────────────────────
    // With no subcommand, fall through to the server path (unchanged).
    let cli = Cli::parse();
    if let Some(Commands::Config { command }) = &cli.command {
        return run_config(command).await;
    }
    if let Some(Commands::Serving { host, socket }) = &cli.command {
        return mjolnir_gateway::serving::run_cli(host.as_deref(), socket.as_deref());
    }
    if let Some(Commands::Cert {
        command: CertCommands::Authority { command },
    }) = &cli.command
    {
        match run_authority(command) {
            Ok(text) => print!("{text}"),
            Err(err) => {
                eprintln!("{err}");
                std::process::exit(1);
            }
        }
        return Ok(());
    }
    if let Some(Commands::Cert {
        command:
            CertCommands::Issue {
                manual,
                domains,
                email,
                out,
                staging,
                http01_dir,
                owner,
            },
    }) = cli.command
    {
        return run_cert_issue(manual, domains, email, out, staging, http01_dir, owner).await;
    }

    #[cfg(feature = "issuance-test-hooks")]
    mjolnir_gateway::hooks::exit_with_stdin();

    // SIGHUP is registered before the first load so a signal during startup
    // stays queued and is applied once the accept loop is running.
    #[cfg(unix)]
    let mut sighup = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::hangup())
        .expect("failed to register SIGHUP handler");

    // A marker left by an earlier process says nothing about this one.
    let state_root = state_root();
    let uncleared = mjolnir_gateway::publish::clear_applied(&state_root).err();
    gate("startup:cleared");

    // ── Load config ───────────────────────────────────────────────────────────
    let config_path = config::resolve_config_path();
    let loaded = match config::load(&config_path) {
        Ok(c) => c,
        Err(e) => {
            error!("config load failed: {}", e);
            std::process::exit(1);
        }
    };

    // The earlier marker is still there. It may stay only when it names the
    // configuration this process is about to serve. Any other would vouch for
    // a table that is not live, so nothing is bound and nothing is served.
    if let Some(err) = uncleared {
        if !mjolnir_gateway::publish::applied_is(&state_root, &loaded.digest) {
            error!(
                "{} is left from an earlier process and could be neither removed nor \
                 emptied ({err}). It does not name the configuration being started, so the \
                 gateway is not starting. Remove the file or make {} writable.",
                mjolnir_gateway::publish::applied_path(&state_root).display(),
                state_root.display()
            );
            std::process::exit(1);
        }
        warn!("applied-config from an earlier process could not be cleared ({err}); it names the configuration being started and stays");
    }

    info!(
        event = "gateway.startup",
        source = ?loaded.source,
        apex_count = loaded.apexes.len(),
        route_count = loaded.routes.len(),
        acme_enabled = loaded.acme.enabled,
        "gateway starting"
    );
    for apex in &loaded.apexes {
        info!(event = "apex.configured", apex = %apex.suffix, fallthrough = ?apex.fallthrough);
    }
    for route in &loaded.routes {
        debug!(
            event = "route.configured",
            apex = %route.apex,
            subdomain = %route.subdomain,
            backend = %route.backend
        );
    }

    if loaded.tls_expiry_fail_secs == 0 {
        warn!("tls_expiry_fail_secs=0 disables the Scenario-3 expiring-cert mitigation");
    }

    // The ACME directory is created by the issuer when it writes. A missing
    // directory, or one that is a regular file, does not stop startup.
    let state_dir = state_root.join("acme");

    // ── Bind listeners ────────────────────────────────────────────────────────
    let plain_listener: Option<TcpListener> = if let Some(addr) = loaded.listen {
        let l = TcpListener::bind(addr).await?;
        info!("Plaintext listener on {}", l.local_addr()?);
        Some(l)
    } else {
        info!("Plaintext listener disabled");
        None
    };

    // A missing certificate or token does not stop the gateway. The catalog
    // starts from whatever is already on disk, and issuance runs after bind.
    let catalog = Arc::new(ArcSwap::from_pointee(assemble_catalog(&loaded, &state_dir)));

    let tls_state: Option<Arc<TlsState>> = if loaded.listen_tls.is_none() && loaded.quic.is_none() {
        info!("TLS listener disabled");
        None
    } else {
        Some(TlsState::from_catalog(
            Arc::clone(&catalog),
            loaded.tls_session_cache,
        ))
    };

    let renew_before = loaded.acme_renew_before();
    let gaps = reminders_from_catalog(&catalog.load_full());
    warn_renewal_gaps(&gaps, renew_before);
    let renewal = Arc::new(std::sync::Mutex::new((gaps, renew_before)));
    {
        let renewal = Arc::clone(&renewal);
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(12 * 3600));
            tick.tick().await;
            loop {
                tick.tick().await;
                let guard = renewal.lock().unwrap_or_else(|e| e.into_inner());
                warn_renewal_gaps(&guard.0, guard.1);
            }
        });
    }

    let mut quic_server = if let Some(listener) = &loaded.quic {
        let tls = tls_state.as_ref().ok_or("QUIC requires gateway TLS")?;
        // The cloned config retains the live SNI resolver used by the TCP listener.
        let mut server = iroh_relay::server::ServerConfig::default();
        match listener.protocol {
            config::QuicProtocol::IrohQad => {
                let mut qad = iroh_relay::server::QuicConfig::new(listener.listen);
                qad.server_config = Some(tls.config.load_full().as_ref().clone());
                server.quic = Some(qad);
            }
        }
        server.metrics_addr = listener.metrics;
        let server = iroh_relay::server::Server::spawn(server).await?;
        let addr = server.quic_addr().unwrap_or(listener.listen);
        info!(%addr, protocol = ?listener.protocol, "QUIC listener ready");
        Some(server)
    } else {
        None
    };

    let tls_listener: Option<TcpListener> = if let Some(addr) = loaded.listen_tls {
        let l = TcpListener::bind(addr).await?;
        info!("TLS listener on {}", l.local_addr()?);
        Some(l)
    } else {
        None
    };

    // ── Iroh endpoint + pool ──────────────────────────────────────────────────
    info!("Starting Iroh endpoint...");
    let (endpoint, _relay_monitor) = bind_endpoint().await?;
    // The preferred relay is served by this gateway. Accept HTTPS before rendezvous.
    info!("Iroh endpoint bound");

    let pool = Arc::new(ConnectionPool::new(loaded.pool_ttl(), loaded.pool_max));

    let iroh_cfg = Arc::new(IrohConfig {
        connect_timeout: loaded.connect_timeout(),
        response_timeout: loaded.response_timeout(),
        pool_probe_timeout: loaded.pool_probe_timeout(),
        default_port: loaded.vm_default_port,
    });

    let initial_table = Arc::new(RouteTable::from_config(&loaded));
    let route_table = Arc::new(ArcSwap::from(Arc::clone(&initial_table)));
    // A requests file that is refused never stops a start: the list is empty.
    let requests_read =
        mjolnir_gateway::requests::read_live(&mjolnir_gateway::requests::path_beside(&config_path));
    let requests = Arc::new(mjolnir_gateway::requests::InForce::None.after(&requests_read));
    log_requests_read(&requests_read, &mjolnir_gateway::requests::InForce::None);
    let (issuer, parked_issuer) = mjolnir_gateway::issuer::prepare(
        issuance_snapshot(&loaded, &state_dir, &requests),
        (&requests_read).into(),
        Arc::clone(&catalog),
    );
    let serving = match mjolnir_gateway::serving::start(&loaded, Arc::clone(&initial_table)) {
        Some((writer, reader)) => {
            let view = mjolnir_gateway::certificates::View {
                catalog: Arc::clone(&catalog),
                issuer: issuer.state(),
                tls: tls_listener.is_some(),
                quic: quic_server.is_some(),
                store: state_dir.clone(),
            };
            Some((writer, reader.with_certificates(view)))
        }
        None => {
            mjolnir_gateway::serving::log_no_socket("random source");
            None
        }
    };

    let ctx = Arc::new(AppCtx {
        ep: Arc::new(endpoint),
        pool,
        routes: route_table.clone(),
        iroh_cfg,
        sites_resolver: loaded.sites_resolver.clone(),
        park_cache: Arc::new(sites_mod::ParkSnapshotCache::default()),
    });

    // Dial alias nodes in the background. A failed warm-up only logs.
    spawn_alias_prewarm(
        &loaded,
        Arc::clone(&ctx.ep),
        Arc::clone(&ctx.pool),
        Arc::clone(&ctx.iroh_cfg),
    );

    // ── Accept loop ───────────────────────────────────────────────────────────
    info!(
        "Gateway ready (pool: max={}, ttl={}s, probe={}s)",
        loaded.pool_max, loaded.pool_ttl_secs, loaded.pool_probe_timeout_secs
    );

    // Snapshot the initial listen addrs so SIGHUP can warn if they diverge.
    let initial_listen = loaded.listen;
    let initial_listen_tls = loaded.listen_tls;
    let initial_quic = loaded.quic.clone();

    // Issuance starts only after the listeners are bound and the routes are
    // published. The thread keeps running when ACME is off so a reload can
    // enable it. It never writes the catalog.
    let stored_rx = parked_issuer.start();
    let reload = Arc::new(tokio::sync::Notify::new());
    tokio::spawn(run_publisher(
        stored_rx,
        Arc::clone(&reload),
        PublishState {
            source: loaded.source,
            config_path: config_path.clone(),
            state_root: state_root.clone(),
            state_dir: state_dir.clone(),
            routes: Arc::clone(&route_table),
            catalog: Arc::clone(&catalog),
            issuer,
            requests,
            renewal: Arc::clone(&renewal),
            initial_listen,
            initial_listen_tls,
            initial_quic: initial_quic.clone(),
            ep: Arc::clone(&ctx.ep),
            pool: Arc::clone(&ctx.pool),
            iroh_cfg: Arc::clone(&ctx.iroh_cfg),
            digest: loaded.digest.clone(),
            marker_written: true,
            serving: serving.as_ref().map(|(writer, _)| writer.clone()),
        },
    ));
    let serving_listener = serving.map(|(_, reader)| mjolnir_gateway::serving::spawn(reader));

    loop {
        enum Event {
            Plain(std::io::Result<(tokio::net::TcpStream, SocketAddr)>),
            Tls(std::io::Result<(tokio::net::TcpStream, SocketAddr)>),
            Shutdown,
            QuicStopped,
            #[cfg(unix)]
            Sighup,
        }

        let event = {
            let plain_fut = async {
                match &plain_listener {
                    Some(l) => Event::Plain(l.accept().await),
                    None => std::future::pending().await,
                }
            };
            let tls_fut = async {
                match &tls_listener {
                    Some(l) => Event::Tls(l.accept().await),
                    None => std::future::pending().await,
                }
            };

            let quic_stopped = async {
                if let Some(server) = quic_server.as_mut() {
                    let result = server.join().await;
                    error!(?result, "QUIC listener stopped unexpectedly");
                    Event::QuicStopped
                } else {
                    std::future::pending().await
                }
            };
            #[cfg(unix)]
            {
                tokio::select! {
                    e = quic_stopped => e,
                    e = plain_fut => e,
                    e = tls_fut => e,
                    _ = shutdown_signal() => Event::Shutdown,
                    _ = sighup.recv() => Event::Sighup,
                }
            }
            #[cfg(not(unix))]
            {
                tokio::select! {
                    e = quic_stopped => e,
                    e = plain_fut => e,
                    e = tls_fut => e,
                    _ = shutdown_signal() => Event::Shutdown,
                }
            }
        };

        match event {
            Event::Plain(Ok((stream, peer))) => {
                let ctx = Arc::clone(&ctx);
                tokio::spawn(async move {
                    handle_connection(stream, peer, ctx, ListenerProvenance::Plain).await;
                });
            }
            Event::Plain(Err(e)) => warn!("Plaintext accept error: {}", e),
            Event::Tls(Ok((tcp_stream, peer))) => {
                let tls = Arc::clone(tls_state.as_ref().expect("tls_state present"));
                let ctx = Arc::clone(&ctx);
                tokio::spawn(async move {
                    match tls.acceptor().accept(tcp_stream).await {
                        Ok(tls_stream) => {
                            let sni = tls_stream
                                .get_ref()
                                .1
                                .server_name()
                                .map(|s| s.to_ascii_lowercase());
                            handle_connection(
                                tls_stream,
                                peer,
                                ctx,
                                ListenerProvenance::Tls { sni },
                            )
                            .await;
                        }
                        Err(e) => warn!("{}: TLS handshake failed: {}", peer, e),
                    }
                });
            }
            Event::Tls(Err(e)) => warn!("TLS accept error: {}", e),
            Event::QuicStopped => return Err("QUIC listener exited".into()),
            Event::Shutdown => {
                info!("Shutting down");
                if let Some(listener) = &serving_listener {
                    listener.shutdown().await;
                }
                break;
            }
            #[cfg(unix)]
            Event::Sighup => {
                info!("SIGHUP received — reloading config + certs");
                if loaded.source == config::ConfigSource::Env {
                    info!(
                        "SIGHUP in env mode: env vars are re-read from the process env, \
                         which systemd freezes after startup. To change env values, restart the service."
                    );
                }
                reload.notify_one();
            }
        }
    }

    if let Some(server) = quic_server {
        server.shutdown().await?;
    }
    Ok(())
}

// ── Tests ───────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use mjolnir_gateway::config::{Alias, Apex, Fallthrough, LoadedConfig, Route};

    #[test]
    fn an_ordinary_reissue_directory_and_the_relay_layout_are_allowed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let state = dir.path().join("state");
        std::fs::create_dir_all(state.join("acme")).unwrap();
        let out = dir.path().join("issued");
        std::fs::create_dir(&out).unwrap();
        for name in [
            "fullchain.pem",
            "privkey.pem",
            "cert.pem",
            "chain.pem",
            "metadata.json",
        ] {
            std::fs::write(out.join(name), b"previous").unwrap();
        }
        assert!(refuse_daemon_store(&out, &state).is_ok());
        let relay = dir.path().join("relay-acme").join("media-relay.example");
        std::fs::create_dir_all(&relay).unwrap();
        std::fs::write(relay.join("fullchain.pem"), b"previous").unwrap();
        std::fs::write(relay.join("privkey.pem"), b"previous").unwrap();
        assert!(refuse_daemon_store(&relay, &state).is_ok());
        assert!(refuse_daemon_store(&state.join("acme"), &state).is_err());
        assert!(refuse_daemon_store(&state.join("acme").join("names"), &state).is_err());
        let link = dir.path().join("via-link");
        std::os::unix::fs::symlink(state.join("acme"), &link).unwrap();
        assert!(refuse_daemon_store(&link, &state).is_err());
    }

    #[test]
    fn the_default_daemon_store_is_refused_without_a_state_directory_variable() {
        // Nothing is created here: the path is only compared.
        let root = std::path::Path::new("/var/lib/mjolnir-gateway");
        assert!(refuse_daemon_store(&root.join("acme"), root).is_err());
        assert!(
            refuse_daemon_store(&root.join("acme").join("names").join("a.example"), root).is_err()
        );
    }

    #[test]
    fn production_toml_rejects_issuance_hook_keys() {
        let text = r#"
listen = "127.0.0.1:1"
[acme]
enabled = false
email = "certs@example.com"
directory = "https://acme-v02.api.letsencrypt.org/directory"
cloudflare_api_base = "http://127.0.0.1:1"
"#;
        let err = mjolnir_gateway::config::load_from_toml_str(text).unwrap_err();
        let rendered = err.to_string();
        assert!(rendered.contains("cloudflare_api_base"), "{rendered}");
    }

    #[tokio::test]
    async fn alias_prewarm_failure_does_not_fail_the_caller() {
        let mut saw = Vec::new();
        prewarm_alias_targets(vec!["node-a".into(), "node-b".into()], |target| {
            saw.push(target);
            async { Err("dial refused".into()) }
        })
        .await;
        // The helper returns after every target. A dial error is logged, not
        // returned, so config load and reload stay unblocked.
        assert_eq!(saw, vec!["node-a".to_string(), "node-b".to_string()]);
    }

    // ── extract_host: binary request bodies ──────────────────────────────────
    //
    // read_until_headers hands us the header block plus whatever of the BODY
    // shared the same read. These guard the regression where decoding that
    // whole buffer as UTF-8 failed on binary uploads and surfaced as a 400
    // "Missing Host header" — which broke `mj deploy` entirely.

    fn req_with_body(body: &[u8]) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(b"POST /api/deploy HTTP/1.1\r\nHost: api.vm.worldtree.network\r\n");
        v.extend_from_slice(b"Content-Type: application/octet-stream\r\n\r\n");
        v.extend_from_slice(body);
        v
    }

    #[test]
    fn extract_host_handles_a_gzip_body_in_the_same_read() {
        // 1f 8b is gzip's magic; 0x8b alone is an invalid UTF-8 continuation.
        let req = req_with_body(&[0x1f, 0x8b, 0x08, 0x00, 0xff, 0xfe, 0x00, 0x42]);
        assert_eq!(
            extract_host(&req).as_deref(),
            Some("api.vm.worldtree.network")
        );
    }

    #[test]
    fn extract_host_handles_arbitrary_binary_bodies() {
        let body: Vec<u8> = (0u16..=255).map(|b| b as u8).collect();
        assert_eq!(
            extract_host(&req_with_body(&body)).as_deref(),
            Some("api.vm.worldtree.network")
        );
    }

    #[test]
    fn extract_host_ignores_a_host_line_inside_the_body() {
        // Only the header block is parsed, so a body that happens to contain a
        // Host: line cannot spoof routing.
        let req = req_with_body(b"Host: evil.example.com\r\n");
        assert_eq!(
            extract_host(&req).as_deref(),
            Some("api.vm.worldtree.network")
        );
    }

    #[test]
    fn extract_host_still_works_for_a_plain_bodyless_request() {
        let req = b"GET / HTTP/1.1\r\nHost: zine.identikey.io\r\n\r\n";
        assert_eq!(extract_host(req).as_deref(), Some("zine.identikey.io"));
    }

    #[test]
    fn site_splice_refuses_control_plane_paths() {
        let api = b"POST /api/vms HTTP/1.1\r\nHost: zine.example\r\n\r\n";
        assert_eq!(request_path(api).as_deref(), Some("/api/vms"));
        assert!(is_control_plane("/api/vms"));
        assert!(is_control_plane("/auth/login"));
        let page = b"GET /index.html?x=1 HTTP/1.1\r\nHost: zine.example\r\n\r\n";
        assert_eq!(request_path(page).as_deref(), Some("/index.html"));
        assert!(!is_control_plane("/index.html"));
        assert!(!is_control_plane("/"));
    }

    #[test]
    fn extract_host_is_case_insensitive_and_trims() {
        let req = b"GET / HTTP/1.1\r\nhOsT:   example.com  \r\n\r\n";
        assert_eq!(extract_host(req).as_deref(), Some("example.com"));
    }

    #[test]
    fn extract_host_returns_none_when_genuinely_absent() {
        let req = b"GET / HTTP/1.1\r\nUser-Agent: x\r\n\r\n";
        assert_eq!(extract_host(req), None);
    }

    #[test]
    fn set_or_replace_header_inserts_before_body() {
        let req = req_with_body(b"hello");
        let out = set_or_replace_header(&req, "X-Forwarded-Proto", "https");
        let text = String::from_utf8_lossy(&out);
        assert!(text.contains("Host: api.vm.worldtree.network"));
        assert!(text
            .to_ascii_lowercase()
            .contains("x-forwarded-proto: https"));
        assert!(out.windows(5).any(|w| w == b"hello"));
        // Header terminator still present, body untouched.
        let end = out.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        assert_eq!(&out[end + 4..], b"hello");
    }

    #[test]
    fn set_or_replace_header_overwrites_client_spoof() {
        let req = b"GET / HTTP/1.1\r\nHost: x\r\nX-Forwarded-Proto: http\r\nX-Forwarded-For: 203.0.113.9\r\nX-Forwarded-For: 198.51.100.1\r\n\r\n";
        let out = set_or_replace_header(req, "X-Forwarded-Proto", "https");
        let out = set_or_replace_header(&out, "X-Forwarded-For", "192.0.2.10");
        let text = String::from_utf8_lossy(&out).to_ascii_lowercase();
        assert_eq!(text.matches("x-forwarded-proto:").count(), 1);
        assert!(text.contains("x-forwarded-proto: https"));
        assert!(!text.contains("x-forwarded-proto: http\r\n"));
        assert_eq!(text.matches("x-forwarded-for:").count(), 1);
        assert!(text.contains("x-forwarded-for: 192.0.2.10"));
        assert!(!text.contains("203.0.113.9"));
        assert!(!text.contains("198.51.100.1"));
    }

    #[test]
    fn extract_acme_http01_token_from_get() {
        let req =
            b"GET /.well-known/acme-challenge/Ab_12-x HTTP/1.1\r\nHost: taskmaster.dev\r\n\r\n";
        assert_eq!(extract_acme_http01_token(req).as_deref(), Some("Ab_12-x"));
    }

    #[test]
    fn extract_acme_http01_token_rejects_path_escape() {
        let req = b"GET /.well-known/acme-challenge/../etc/passwd HTTP/1.1\r\nHost: x\r\n\r\n";
        assert_eq!(extract_acme_http01_token(req), None);
    }

    #[test]
    fn extract_acme_http01_token_ignores_normal_gets() {
        let req = b"GET / HTTP/1.1\r\nHost: taskmaster.dev\r\n\r\n";
        assert_eq!(extract_acme_http01_token(req), None);
    }

    #[test]
    fn reject_http01_wildcards_refuses_star_dot() {
        assert!(reject_http01_wildcards(&["taskmaster.dev".into()]).is_ok());
        assert!(reject_http01_wildcards(&["*.taskmaster.dev".into()]).is_err());
        assert!(reject_http01_wildcards(&["a.dev".into(), "*.b.dev".into()]).is_err());
    }

    // ── helpers ──────────────────────────────────────────────────────────────

    /// Build a minimal LoadedConfig suitable for RouteTable construction.
    fn loaded_with(apexes: Vec<Apex>, routes: Vec<Route>) -> LoadedConfig {
        LoadedConfig {
            source: mjolnir_gateway::config::ConfigSource::Toml,
            listen: None,
            listen_tls: None,
            quic: None,
            vm_default_port: 80,
            connect_timeout_secs: 15,
            response_timeout_secs: 0,
            pool_ttl_secs: 300,
            pool_max: 256,
            pool_probe_timeout_secs: 10,
            tls_expiry_fail_secs: 86400,
            tls_session_cache: 4096,
            tls_cert_path: None,
            tls_key_path: None,
            acme: mjolnir_gateway::config::AcmeSettings {
                enabled: false,
                email: String::new(),
                directory: String::new(),
                renew_before_secs: 0,
                cloudflare_api_token_file: None,
                explicit_domains: None,
            },
            apexes,
            routes,
            aliases: Vec::new(),
            extra_certs: Vec::new(),
            sites_resolver: None,
            names: Vec::new(),
            hosts: Vec::new(),
            digest: String::new(),
        }
    }

    #[test]
    fn site_only_cert_does_not_change_classification() {
        let mut cfg = loaded_with(vec![], vec![]);
        cfg.extra_certs = vec![mjolnir_gateway::config::CertEntry {
            host: "blog.example.com".into(),
            cert_path: std::path::PathBuf::from(
                "/etc/mjolnir/certs/blog.example.com/fullchain.pem",
            ),
            key_path: std::path::PathBuf::from("/etc/mjolnir/certs/blog.example.com/privkey.pem"),
        }];
        let table = RouteTable::from_config(&cfg);
        assert!(matches!(
            classify(&table, "blog.example.com"),
            Disposition::Reject(ProxyError::DomainMismatch)
        ));
    }

    // ── Existing tests (unchanged semantics, parse_subdomain retained for BC) ─

    #[test]
    fn test_parse_subdomain_basic() {
        let info = parse_subdomain(
            "ybndrfg8ejkmcpqxot1uwisza345h769ybndrfg8ejkmcpqxot1u.vm.worldtree.network",
            "vm.worldtree.network",
        )
        .unwrap();
        assert_eq!(
            info.node_id_z32,
            "ybndrfg8ejkmcpqxot1uwisza345h769ybndrfg8ejkmcpqxot1u"
        );
        assert_eq!(info.port, None);
    }

    #[test]
    fn test_parse_subdomain_with_port() {
        let info = parse_subdomain(
            "ybndrfg8ejkmcpqxot1uwisza345h769ybndrfg8ejkmcpqxot1u-3000.vm.worldtree.network",
            "vm.worldtree.network",
        )
        .unwrap();
        assert_eq!(info.port, Some(3000));
    }

    #[test]
    fn test_parse_subdomain_with_gateway_port() {
        // Host header with its own :port must still parse.
        let info = parse_subdomain(
            "ybndrfg8ejkmcpqxot1uwisza345h769ybndrfg8ejkmcpqxot1u.vm.worldtree.network:8080",
            "vm.worldtree.network",
        )
        .unwrap();
        assert_eq!(info.port, None);
    }

    #[test]
    fn test_parse_subdomain_wrong_domain() {
        let result = parse_subdomain("something.other.domain", "vm.worldtree.network");
        assert!(matches!(result, Err(ProxyError::DomainMismatch)));
    }

    #[test]
    fn test_parse_subdomain_empty() {
        let result = parse_subdomain("vm.worldtree.network", "vm.worldtree.network");
        assert!(matches!(result, Err(ProxyError::DomainMismatch)));
    }

    #[test]
    fn test_parse_subdomain_case_insensitive() {
        let info = parse_subdomain(
            "YBNDRFG8EJKMCPQXOT1UWISZA345H769YBNDRFG8EJKMCPQXOT1U.VM.WORLDTREE.NETWORK",
            "vm.worldtree.network",
        )
        .unwrap();
        assert_eq!(
            info.node_id_z32,
            "ybndrfg8ejkmcpqxot1uwisza345h769ybndrfg8ejkmcpqxot1u"
        );
    }

    #[test]
    fn test_parse_subdomain_port_5173() {
        let info = parse_subdomain(
            "ybndrfg8ejkmcpqxot1uwisza345h769ybndrfg8ejkmcpqxot1u-5173.vm.worldtree.network",
            "vm.worldtree.network",
        )
        .unwrap();
        assert_eq!(info.port, Some(5173));
    }

    #[test]
    fn test_extract_host_basic() {
        let headers = b"GET / HTTP/1.1\r\nHost: example.com\r\nConnection: close\r\n\r\n";
        assert_eq!(extract_host(headers), Some("example.com".to_string()));
    }

    #[test]
    fn test_extract_host_case_insensitive() {
        let headers = b"GET / HTTP/1.1\r\nhOsT: example.com\r\n\r\n";
        assert_eq!(extract_host(headers), Some("example.com".to_string()));
    }

    #[test]
    fn test_extract_host_with_port() {
        let headers = b"GET / HTTP/1.1\r\nHost: example.com:8080\r\n\r\n";
        assert_eq!(extract_host(headers), Some("example.com:8080".to_string()));
    }

    #[test]
    fn test_extract_host_missing() {
        let headers = b"GET / HTTP/1.1\r\nConnection: close\r\n\r\n";
        assert_eq!(extract_host(headers), None);
    }

    #[test]
    fn test_z32_roundtrip() {
        let secret = iroh::SecretKey::generate();
        let key = secret.public();
        let z32_str = z32::encode(key.as_bytes());
        assert_eq!(z32_str.len(), 52);
        let addr = resolve_ticket(&z32_str).unwrap();
        assert_eq!(addr.id, key);
    }

    #[test]
    fn test_z32_known_vectors() {
        let zeros = [0u8; 32];
        assert_eq!(
            z32::encode(&zeros),
            "yyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyy"
        );

        let ones = [0xffu8; 32];
        assert_eq!(
            z32::encode(&ones),
            "999999999999999999999999999999999999999999999999999o"
        );

        let deadbeef: Vec<u8> = (0..32).map(|i| [0xde, 0xad, 0xbe, 0xef][i % 4]).collect();
        assert_eq!(
            z32::encode(&deadbeef),
            "54s57566is9q9zipz5z77mp679xk5xzx54s57566is9q9zipz5zo"
        );
    }

    #[test]
    fn test_error_responses() {
        let resp = error_to_http_response(&ProxyError::MissingHost);
        let resp_str = String::from_utf8(resp).unwrap();
        assert!(resp_str.starts_with("HTTP/1.1 400 Bad Request"));

        let resp = error_to_http_response(&ProxyError::ConnectTimeout);
        let resp_str = String::from_utf8(resp).unwrap();
        assert!(resp_str.starts_with("HTTP/1.1 504 Gateway Timeout"));

        let resp = error_to_http_response(&ProxyError::HeaderTimeout);
        let resp_str = String::from_utf8(resp).unwrap();
        assert!(resp_str.starts_with("HTTP/1.1 408 Request Timeout"));

        let resp = error_to_http_response(&ProxyError::ResponseTimeout);
        let resp_str = String::from_utf8(resp).unwrap();
        assert!(resp_str.starts_with("HTTP/1.1 504 Gateway Timeout"));
    }

    #[tokio::test]
    async fn write_error_and_shutdown_sends_504_over_duplex() {
        let (client_side, server_side) = tokio::io::duplex(4096);
        let (mut client_read, _client_write) = tokio::io::split(client_side);
        let (_server_read, mut server_write) = tokio::io::split(server_side);

        write_error_and_shutdown(&mut server_write, &ProxyError::ResponseTimeout).await;

        let mut received = Vec::new();
        let _ = tokio::io::copy(&mut client_read, &mut received).await;

        let response_str = String::from_utf8(received).expect("valid utf-8");
        assert!(response_str.starts_with("HTTP/1.1 504 Gateway Timeout"));
        assert!(response_str.contains("VM did not respond in time"));
    }

    // ── New classification tests (multi-apex + route precedence) ─────────────

    fn apex(suffix: &str, ft: Fallthrough) -> Apex {
        Apex {
            suffix: suffix.to_owned(),
            fallthrough: ft,
            wildcard: false,
        }
    }

    fn route(apex: &str, sub: &str, backend: &str) -> Route {
        Route {
            apex: apex.to_owned(),
            subdomain: sub.to_owned(),
            backend: LocalBackend::Tcp(backend.parse().unwrap()),
            fallback_node: None,
            fallback_port: None,
        }
    }

    /// Like `route` but with a retained Iroh fallback (a shadowed alias).
    fn route_with_fallback(
        apex: &str,
        sub: &str,
        backend: &str,
        node: &str,
        port: Option<u16>,
    ) -> Route {
        Route {
            apex: apex.to_owned(),
            subdomain: sub.to_owned(),
            backend: LocalBackend::Tcp(backend.parse().unwrap()),
            fallback_node: Some(node.to_owned()),
            fallback_port: port,
        }
    }

    #[test]
    fn route_precedes_iroh_under_fallthrough_iroh() {
        // Apex is iroh-fallthrough, but `special` is pinned to a local backend.
        let cfg = loaded_with(
            vec![apex("vm.worldtree.network", Fallthrough::Iroh)],
            vec![route("vm.worldtree.network", "special", "127.0.0.1:4000")],
        );
        let table = RouteTable::from_config(&cfg);
        let d = classify(&table, "special.vm.worldtree.network");
        assert!(matches!(d, Disposition::Local(_, _, _, _)));

        // Any other subdomain falls through to Iroh.
        let d = classify(&table, "abcdef.vm.worldtree.network");
        assert!(matches!(d, Disposition::Iroh(_, _)));
    }

    #[test]
    fn fallthrough_none_returns_404_no_iroh_decode() {
        let cfg = loaded_with(
            vec![apex("worldtree.network", Fallthrough::None)],
            vec![route("worldtree.network", "git", "127.0.0.1:3000")],
        );
        let table = RouteTable::from_config(&cfg);

        // Pinned route → Local
        let d = classify(&table, "git.worldtree.network");
        assert!(matches!(d, Disposition::Local(_, _, _, _)));

        // Unpinned → 404 (NotFound)
        let d = classify(&table, "unknown.worldtree.network");
        assert!(matches!(d, Disposition::Reject(ProxyError::NotFound)));
    }

    #[test]
    fn alias_resolves_under_fallthrough_none() {
        // The motivating case: `zine.identikey.io` on a `none` apex with no
        // local route. The alias must short-circuit the 404 and produce an
        // Iroh disposition carrying the synthetic `<node>-<port>` subdomain.
        const NODE: &str = "ybndrfg8ejkmcpqxot1uwisza345h769ybndrfg8ejkmcpqxot1u";
        let mut cfg = loaded_with(vec![apex("identikey.io", Fallthrough::None)], vec![]);
        cfg.aliases = vec![Alias {
            apex: "identikey.io".into(),
            subdomain: "zine".into(),
            node_z32: NODE.into(),
            port: Some(3000),
        }];
        let table = RouteTable::from_config(&cfg);

        match classify(&table, "zine.identikey.io") {
            Disposition::Iroh(a, sub) => {
                assert_eq!(a.suffix, "identikey.io");
                assert_eq!(sub, format!("{NODE}-3000"));
            }
            _ => panic!("expected Iroh disposition from alias hit"),
        }

        // A non-aliased subdomain on the same `none` apex still 404s.
        assert!(matches!(
            classify(&table, "other.identikey.io"),
            Disposition::Reject(ProxyError::NotFound)
        ));
    }

    #[test]
    fn local_disposition_carries_retained_iroh_fallback() {
        // Phase 3: a route that shadowed an alias classifies as Local AND carries
        // the synthetic `<node>-<port>` fallback target for failover.
        const NODE: &str = "ybndrfg8ejkmcpqxot1uwisza345h769ybndrfg8ejkmcpqxot1u";
        let cfg = loaded_with(
            vec![apex("identikey.io", Fallthrough::None)],
            vec![route_with_fallback(
                "identikey.io",
                "zine",
                "10.0.0.5:3000",
                NODE,
                Some(3000),
            )],
        );
        let table = RouteTable::from_config(&cfg);
        match classify(&table, "zine.identikey.io") {
            Disposition::Local(a, sub, _backend, fallback) => {
                assert_eq!(a.suffix, "identikey.io");
                assert_eq!(sub, "zine");
                assert_eq!(fallback.as_deref(), Some(format!("{NODE}-3000").as_str()));
            }
            _ => panic!("expected Local disposition with fallback"),
        }
    }

    #[test]
    fn local_disposition_without_alias_has_no_fallback() {
        let cfg = loaded_with(
            vec![apex("worldtree.network", Fallthrough::None)],
            vec![route("worldtree.network", "git", "127.0.0.1:3000")],
        );
        let table = RouteTable::from_config(&cfg);
        match classify(&table, "git.worldtree.network") {
            Disposition::Local(_, _, _, fallback) => assert!(fallback.is_none()),
            _ => panic!("expected Local disposition"),
        }
    }

    #[test]
    fn domain_mismatch_returns_400_no_routing() {
        let cfg = loaded_with(vec![apex("a.com", Fallthrough::Iroh)], vec![]);
        let table = RouteTable::from_config(&cfg);
        let d = classify(&table, "foo.b.com");
        assert!(matches!(d, Disposition::Reject(ProxyError::DomainMismatch)));
    }

    #[test]
    fn empty_subdomain_returns_400() {
        let cfg = loaded_with(vec![apex("a.com", Fallthrough::Iroh)], vec![]);
        let table = RouteTable::from_config(&cfg);
        let d = classify(&table, "a.com");
        assert!(matches!(d, Disposition::Reject(ProxyError::EmptySubdomain)));
    }

    #[test]
    fn fallthrough_parked_serves_unmatched_and_bare_apex() {
        const NODE: &str = "ybndrfg8ejkmcpqxot1uwisza345h769ybndrfg8ejkmcpqxot1u";
        let mut cfg = loaded_with(
            vec![apex("identikey.me", Fallthrough::Parked)],
            vec![route("identikey.me", "live", "10.0.0.5:3000")],
        );
        cfg.aliases = vec![Alias {
            apex: "identikey.me".into(),
            subdomain: "bound".into(),
            node_z32: NODE.into(),
            port: Some(3000),
        }];
        let table = RouteTable::from_config(&cfg);

        assert!(matches!(
            classify(&table, "park.identikey.me"),
            Disposition::Parked(_, ref sub) if sub == "park"
        ));
        assert!(matches!(
            classify(&table, "identikey.me"),
            Disposition::Parked(_, ref sub) if sub.is_empty()
        ));
        assert!(matches!(
            classify(&table, "live.identikey.me"),
            Disposition::Local(_, _, _, _)
        ));
        match classify(&table, "bound.identikey.me") {
            Disposition::Iroh(a, sub) => {
                assert_eq!(a.suffix, "identikey.me");
                assert_eq!(sub, format!("{NODE}-3000"));
            }
            _ => panic!("bound name must stay an Iroh alias"),
        }
    }

    #[test]
    fn bare_apex_with_apex_route_classifies_local() {
        // A bare apex host served by a matching apex-level route (subdomain="")
        // classifies as Local → its backend, exactly like a subdomain route.
        let cfg = loaded_with(
            vec![apex("startupcentral.build", Fallthrough::None)],
            vec![route("startupcentral.build", "", "127.0.0.1:3000")],
        );
        let table = RouteTable::from_config(&cfg);
        match classify(&table, "startupcentral.build") {
            Disposition::Local(a, sub, backend, fallback) => {
                assert_eq!(a.suffix, "startupcentral.build");
                assert_eq!(sub, "");
                assert_eq!(
                    backend,
                    LocalBackend::Tcp("127.0.0.1:3000".parse().unwrap())
                );
                assert!(fallback.is_none());
            }
            _ => panic!("expected Local disposition for bare apex with apex route"),
        }
    }

    #[test]
    fn bare_apex_without_apex_route_still_returns_400() {
        // Bare apex host with NO apex route falls through to EmptySubdomain,
        // even when the apex is iroh-fallthrough (the Iroh path needs a subdomain).
        let cfg = loaded_with(
            vec![apex("startupcentral.build", Fallthrough::Iroh)],
            vec![route("startupcentral.build", "git", "127.0.0.1:3000")],
        );
        let table = RouteTable::from_config(&cfg);
        let d = classify(&table, "startupcentral.build");
        assert!(matches!(d, Disposition::Reject(ProxyError::EmptySubdomain)));
    }

    #[test]
    fn classify_strips_host_port_before_matching() {
        let cfg = loaded_with(vec![apex("a.com", Fallthrough::Iroh)], vec![]);
        let table = RouteTable::from_config(&cfg);
        let d = classify(&table, "foo.a.com:8080");
        match d {
            Disposition::Iroh(a, sub) => {
                assert_eq!(a.suffix, "a.com");
                assert_eq!(sub, "foo");
            }
            _ => panic!("expected Iroh disposition"),
        }
    }

    #[test]
    fn sni_host_mismatch_returns_421() {
        // Integration-ish: we can't run TLS here, but we can confirm the
        // `handle_connection`-equivalent logic rejects mismatch. We do this
        // via a tiny inlined reproduction of the enforcement branch that
        // mirrors handle_connection's body.
        let sni = "git.worldtree.network".to_string();
        let host = "admin.worldtree.network";
        let host_bare = host_without_port(host).to_ascii_lowercase();
        let mismatch = host_bare != sni.to_ascii_lowercase();
        assert!(mismatch);

        let resp = error_to_http_response(&ProxyError::MisdirectedRequest);
        let resp_str = String::from_utf8(resp).unwrap();
        assert!(resp_str.starts_with("HTTP/1.1 421 Misdirected Request"));
    }

    // ── Integration tests: local-backend byte pass-through ──────────────────

    /// Spec AC 2: with a local route, Host is preserved and X-Forwarded-Proto
    /// is injected (https on the TLS path) so Secure-cookie backends work.
    #[tokio::test]
    async fn local_route_preserves_host_and_injects_forwarded_proto() {
        // Start a stub TCP listener that records whatever it receives.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let backend_addr = listener.local_addr().unwrap();

        let received = Arc::new(tokio::sync::Mutex::new(Vec::<u8>::new()));
        let received_clone = received.clone();
        tokio::spawn(async move {
            if let Ok((mut s, _)) = listener.accept().await {
                let mut buf = [0u8; 4096];
                // Read whatever the client sends, up to first chunk.
                if let Ok(n) = s.read(&mut buf).await {
                    received_clone.lock().await.extend_from_slice(&buf[..n]);
                }
                // Echo back a trivial 200 so the proxy can close cleanly.
                let _ = s
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
                    .await;
                let _ = s.shutdown().await;
            }
        });

        // The "client end" of the duplex pair is driven by a helper task that
        // pre-feeds an HTTP request and then drains whatever the proxy writes
        // back. `proxy_side` is what run_proxy_local operates on — the same
        // role a `TcpStream` plays in production.
        let request_bytes =
            b"GET /foo HTTP/1.1\r\nHost: git.worldtree.network\r\nUser-Agent: test\r\n\r\n";
        let req_bytes: Vec<u8> = request_bytes.to_vec();

        let (client_end, proxy_side) = tokio::io::duplex(8192);
        tokio::spawn(async move {
            let (mut cr, mut cw) = tokio::io::split(client_end);
            cw.write_all(&req_bytes).await.unwrap();
            cw.shutdown().await.ok();
            // Drain the response so run_proxy_local's backend→client copy
            // doesn't block forever on a full pipe.
            let mut sink = Vec::new();
            let _ = tokio::io::copy(&mut cr, &mut sink).await;
        });

        // read_until_headers will pull from proxy_side; we call run_proxy_local
        // after reading the header block — match handle_connection semantics.
        let mut proxy_side = proxy_side;
        let header_buf = read_until_headers(&mut proxy_side, Duration::from_secs(2))
            .await
            .expect("read headers");

        // Sanity check: the parsed Host is what we expect.
        assert_eq!(
            extract_host(&header_buf).as_deref(),
            Some("git.worldtree.network")
        );

        // handle_connection stamps both after Host is parsed. Peer here is the
        // address handle_connection would pass as peer.ip().
        let header_buf = set_or_replace_header(&header_buf, "X-Forwarded-Proto", "https");
        let header_buf = set_or_replace_header(&header_buf, "X-Forwarded-For", "192.0.2.10");

        let backend_stream = dial_local(backend_addr, Duration::from_secs(2))
            .await
            .expect("dial_local should succeed");
        run_proxy_local(proxy_side, backend_stream, header_buf).await;

        // Wait briefly for the stub to finish recording.
        tokio::time::sleep(Duration::from_millis(50)).await;
        let got = received.lock().await.clone();
        let got_str = String::from_utf8(got).expect("utf-8");

        assert!(
            got_str.contains("Host: git.worldtree.network"),
            "original Host must reach backend, got: {:?}",
            got_str
        );
        assert!(
            got_str
                .to_ascii_lowercase()
                .contains("x-forwarded-proto: https"),
            "TLS terminator must tell the backend the client used https, got: {:?}",
            got_str
        );
        let got_lower = got_str.to_ascii_lowercase();
        assert_eq!(got_lower.matches("x-forwarded-for:").count(), 1);
        assert!(
            got_lower.contains("x-forwarded-for: 192.0.2.10"),
            "gateway must replace X-Forwarded-For with the peer, got: {:?}",
            got_str
        );
        assert!(!got_lower.contains("x-forwarded-host"));
        assert!(!got_lower.contains("x-real-ip"));
    }

    /// Spec AC 4: fallthrough="none" request for an unknown subdomain yields
    /// a `Disposition::Reject(NotFound)` — no Iroh endpoint consulted.
    #[test]
    fn fallthrough_none_returns_404_and_does_not_dial_iroh() {
        let cfg = loaded_with(
            vec![apex("worldtree.network", Fallthrough::None)],
            vec![route("worldtree.network", "git", "127.0.0.1:3000")],
        );
        let table = RouteTable::from_config(&cfg);
        let d = classify(&table, "unknown.worldtree.network");
        match d {
            Disposition::Reject(ProxyError::NotFound) => {}
            other => panic!(
                "expected Reject(NotFound), got variant that is not: {:?}",
                match other {
                    Disposition::Local(_, _, _, _) => "Local",
                    Disposition::Iroh(_, _) => "Iroh",
                    Disposition::Parked(_, _) => "Parked",
                    Disposition::Reject(_) => "Reject(other)",
                }
            ),
        }
    }

    /// Fallthrough=iroh → an unmatched subdomain yields `Disposition::Iroh`
    /// which will attempt z32 decode on the subdomain. We assert the
    /// disposition; actual z32 decode is exercised by `test_z32_roundtrip`.
    #[test]
    fn fallthrough_iroh_attempts_z32_decode_when_no_route() {
        let cfg = loaded_with(
            vec![apex("vm.worldtree.network", Fallthrough::Iroh)],
            vec![],
        );
        let table = RouteTable::from_config(&cfg);
        let d = classify(&table, "somesub.vm.worldtree.network");
        match d {
            Disposition::Iroh(a, sub) => {
                assert_eq!(a.suffix, "vm.worldtree.network");
                assert_eq!(sub, "somesub");
                // A non-z32 subdomain would fail parse_z32_subdomain (exercised
                // inside setup_iroh_proxy); `somesub` is z32-valid chars so we
                // assert the attempt by confirming Disposition is Iroh.
            }
            _ => panic!("expected Iroh disposition"),
        }
    }

    #[test]
    fn local_backend_unreachable_body_is_generic() {
        // The body of the 502 must say "Bad Gateway", not leak the backend.
        let e = ProxyError::LocalBackendUnreachable("127.0.0.1:9999 → connection refused".into());
        let resp = error_to_http_response(&e);
        let resp_str = String::from_utf8(resp).unwrap();
        assert!(resp_str.starts_with("HTTP/1.1 502 Bad Gateway"));
        assert!(resp_str.contains("Bad Gateway"));
        assert!(
            !resp_str.contains("127.0.0.1:9999"),
            "backend address must not leak into the response body"
        );
        assert!(
            !resp_str.contains("connection refused"),
            "underlying error must not leak into the response body"
        );
    }

    /// Spec R5: when the local backend port is unbound, the client receives
    /// `HTTP/1.1 502 Bad Gateway` — not a silent connection close.
    /// This drives `handle_connection` end-to-end via a duplex pair.
    #[tokio::test]
    async fn local_backend_unreachable_sends_502_to_client() {
        // Pick a port that is guaranteed unbound by binding then dropping the listener.
        let probe = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let dead_addr = probe.local_addr().unwrap();
        drop(probe); // port is now unbound

        let cfg = loaded_with(
            vec![apex("worldtree.network", Fallthrough::None)],
            vec![route("worldtree.network", "git", &dead_addr.to_string())],
        );
        let table = Arc::new(ArcSwap::from_pointee(RouteTable::from_config(&cfg)));

        let ep = iroh::endpoint::Endpoint::builder(iroh::endpoint::presets::N0)
            .bind()
            .await
            .expect("iroh endpoint");
        let ctx = Arc::new(AppCtx {
            ep: Arc::new(ep),
            pool: Arc::new(ConnectionPool::new(Duration::from_secs(300), 256)),
            routes: table,
            iroh_cfg: Arc::new(IrohConfig {
                connect_timeout: Duration::from_millis(200),
                response_timeout: Duration::from_secs(5),
                pool_probe_timeout: Duration::from_secs(5),
                default_port: 80,
            }),
            sites_resolver: None,
            park_cache: Arc::new(sites_mod::ParkSnapshotCache::default()),
        });

        let (client_end, proxy_side) = tokio::io::duplex(8192);
        let response_collector: Arc<tokio::sync::Mutex<Vec<u8>>> =
            Arc::new(tokio::sync::Mutex::new(Vec::new()));
        let collector_clone = response_collector.clone();

        tokio::spawn(async move {
            let (mut cr, mut cw) = tokio::io::split(client_end);
            cw.write_all(b"GET / HTTP/1.1\r\nHost: git.worldtree.network\r\n\r\n")
                .await
                .unwrap();
            drop(cw);
            let mut buf = Vec::new();
            let _ = tokio::io::copy(&mut cr, &mut buf).await;
            *collector_clone.lock().await = buf;
        });

        handle_connection(
            proxy_side,
            "127.0.0.1:9999".parse().unwrap(),
            ctx,
            ListenerProvenance::Plain,
        )
        .await;

        // Give the collector task time to drain.
        tokio::time::sleep(Duration::from_millis(50)).await;
        let response = response_collector.lock().await.clone();
        let response_str = String::from_utf8(response).expect("utf-8");
        assert!(
            response_str.starts_with("HTTP/1.1 502 Bad Gateway"),
            "expected 502, got: {:?}",
            &response_str[..response_str.len().min(120)]
        );
        assert!(
            !response_str.contains(&dead_addr.to_string()),
            "backend address must not leak: {:?}",
            response_str
        );
    }

    /// AC 5 integration: driving `handle_connection` with SNI != Host yields 421.
    /// If the SNI enforcement branch is deleted, this test will fail because
    /// the proxy will forward instead of rejecting.
    #[tokio::test]
    async fn handle_connection_sni_host_mismatch_returns_421() {
        let cfg = loaded_with(
            vec![apex("worldtree.network", Fallthrough::None)],
            vec![route("worldtree.network", "git", "127.0.0.1:1")],
        );
        let table = Arc::new(ArcSwap::from_pointee(RouteTable::from_config(&cfg)));
        let ep = iroh::endpoint::Endpoint::builder(iroh::endpoint::presets::N0)
            .bind()
            .await
            .expect("iroh endpoint");
        let ctx = Arc::new(AppCtx {
            ep: Arc::new(ep),
            pool: Arc::new(ConnectionPool::new(Duration::from_secs(300), 256)),
            routes: table,
            iroh_cfg: Arc::new(IrohConfig {
                connect_timeout: Duration::from_millis(200),
                response_timeout: Duration::from_secs(5),
                pool_probe_timeout: Duration::from_secs(5),
                default_port: 80,
            }),
            sites_resolver: None,
            park_cache: Arc::new(sites_mod::ParkSnapshotCache::default()),
        });

        // SNI says git.worldtree.network; Host header says admin.worldtree.network.
        let sni = Some("git.worldtree.network".to_string());
        let request = b"GET / HTTP/1.1\r\nHost: admin.worldtree.network\r\n\r\n";

        let (client_end, proxy_side) = tokio::io::duplex(8192);
        let response_collector: Arc<tokio::sync::Mutex<Vec<u8>>> =
            Arc::new(tokio::sync::Mutex::new(Vec::new()));
        let collector_clone = response_collector.clone();
        tokio::spawn(async move {
            let (mut cr, mut cw) = tokio::io::split(client_end);
            cw.write_all(request).await.unwrap();
            drop(cw);
            let mut buf = Vec::new();
            let _ = tokio::io::copy(&mut cr, &mut buf).await;
            *collector_clone.lock().await = buf;
        });

        handle_connection(
            proxy_side,
            "127.0.0.1:9999".parse().unwrap(),
            ctx,
            ListenerProvenance::Tls { sni },
        )
        .await;

        tokio::time::sleep(Duration::from_millis(50)).await;
        let response = response_collector.lock().await.clone();
        let response_str = String::from_utf8(response).expect("utf-8");
        assert!(
            response_str.starts_with("HTTP/1.1 421 Misdirected Request"),
            "expected 421, got: {:?}",
            &response_str[..response_str.len().min(120)]
        );
    }

    // ── Sites: materialized static serving vs. backend fallback ───────────────

    /// Build a `LoadedConfig` whose only apex is unrelated to the test host, so
    /// `classify` rejects with `DomainMismatch` and the sites resolver runs.
    fn sites_ctx(resolver: SitesResolver) -> Arc<AppCtx> {
        sites_ctx_with(
            resolver,
            vec![apex("vm.worldtree.network", Fallthrough::None)],
            vec![],
        )
    }

    /// As `sites_ctx`, but with an explicit apex/route table so a test can
    /// reproduce a real production config.
    fn sites_ctx_with(
        resolver: SitesResolver,
        apexes: Vec<Apex>,
        routes: Vec<Route>,
    ) -> Arc<AppCtx> {
        let cfg = loaded_with(apexes, routes);
        let table = Arc::new(ArcSwap::from_pointee(RouteTable::from_config(&cfg)));
        let ep = futures_block_on_endpoint();
        Arc::new(AppCtx {
            ep: Arc::new(ep),
            pool: Arc::new(ConnectionPool::new(Duration::from_secs(300), 256)),
            routes: table,
            iroh_cfg: Arc::new(IrohConfig {
                connect_timeout: Duration::from_millis(500),
                response_timeout: Duration::from_secs(5),
                pool_probe_timeout: Duration::from_secs(5),
                default_port: 80,
            }),
            sites_resolver: Some(resolver),
            park_cache: Arc::new(sites_mod::ParkSnapshotCache::default()),
        })
    }

    /// The Iroh endpoint is irrelevant to the sites path but `AppCtx` requires
    /// one; bind a throwaway.
    fn futures_block_on_endpoint() -> iroh::endpoint::Endpoint {
        tokio::task::block_in_place(|| {
            tokio::runtime::Handle::current().block_on(async {
                iroh::endpoint::Endpoint::builder(iroh::endpoint::presets::N0)
                    .bind()
                    .await
                    .expect("iroh endpoint")
            })
        })
    }

    /// Drive one request through `handle_connection` and return the response.
    async fn sites_round_trip(ctx: Arc<AppCtx>, request: &'static [u8]) -> String {
        let (client_end, proxy_side) = tokio::io::duplex(65536);
        let collected: Arc<tokio::sync::Mutex<Vec<u8>>> =
            Arc::new(tokio::sync::Mutex::new(Vec::new()));
        let sink = collected.clone();
        tokio::spawn(async move {
            let (mut cr, mut cw) = tokio::io::split(client_end);
            cw.write_all(request).await.unwrap();
            let mut buf = Vec::new();
            let _ = tokio::io::copy(&mut cr, &mut buf).await;
            *sink.lock().await = buf;
        });

        handle_connection(
            proxy_side,
            "127.0.0.1:9999".parse().unwrap(),
            ctx,
            ListenerProvenance::Plain,
        )
        .await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        let bytes = collected.lock().await.clone();
        String::from_utf8_lossy(&bytes).into_owned()
    }

    /// Materialize `<root>/<fp>/<site>/current -> snapshots/h1` holding `index.html`.
    fn materialize(root: &std::path::Path, fp: &str, site: &str, body: &str) {
        let snap = root.join(fp).join(site).join("snapshots").join("h1");
        std::fs::create_dir_all(&snap).unwrap();
        std::fs::write(snap.join("index.html"), body).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&snap, root.join(fp).join(site).join("current")).unwrap();
    }

    /// An alias hit whose materialized snapshot exists is served off disk — the
    /// Mjolnir backend is never dialled (it points at a closed port here, so a
    /// forward would surface as a 502).
    #[tokio::test(flavor = "multi_thread")]
    async fn sites_alias_hit_serves_materialized_snapshot() {
        let mut api = mockito::Server::new_async().await;
        let _m = api
            .mock("GET", "/api/sites/aliases/lookup?host=blog.duke.io")
            .with_status(200)
            .with_body(r#"{"identikey_fp":"fp1","site_name":"mysite"}"#)
            .create_async()
            .await;

        let tmp = tempfile::tempdir().unwrap();
        materialize(tmp.path(), "fp1", "mysite", "<h1>from-disk</h1>");

        // Guaranteed-unbound backend: proves nothing was forwarded.
        let probe = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let dead = probe.local_addr().unwrap();
        drop(probe);

        let ctx = sites_ctx(SitesResolver {
            api_url: api.url(),
            backend: dead,
            sites_root: tmp.path().to_path_buf(),
        });

        let resp = sites_round_trip(
            ctx,
            b"GET / HTTP/1.1\r\nHost: blog.duke.io\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert!(resp.starts_with("HTTP/1.1 200 OK"), "got: {resp}");
        assert!(resp.contains("<h1>from-disk</h1>"), "got: {resp}");
        assert!(
            resp.contains("public, max-age=0, must-revalidate"),
            "got: {resp}"
        );
    }

    /// No materialized directory → the pre-existing behavior is preserved: the
    /// bytes are forwarded verbatim to the Mjolnir backend.
    #[tokio::test(flavor = "multi_thread")]
    async fn sites_alias_hit_without_materialized_dir_forwards_to_backend() {
        let mut api = mockito::Server::new_async().await;
        let _m = api
            .mock("GET", "/api/sites/aliases/lookup?host=blog.duke.io")
            .with_status(200)
            .with_body(r#"{"identikey_fp":"fp1","site_name":"notmaterialized"}"#)
            .create_async()
            .await;

        // sites_root exists but holds no snapshot for this site.
        let tmp = tempfile::tempdir().unwrap();
        materialize(tmp.path(), "fp1", "someothersite", "<h1>irrelevant</h1>");

        // Stub Mjolnir backend that answers every connection.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let backend = listener.local_addr().unwrap();
        tokio::spawn(async move {
            if let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = [0u8; 1024];
                let _ = sock.read(&mut buf).await;
                let _ = sock
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 12\r\nConnection: close\r\n\r\nFROM-BACKEND",
                    )
                    .await;
                let _ = sock.shutdown().await;
            }
        });

        let ctx = sites_ctx(SitesResolver {
            api_url: api.url(),
            backend,
            sites_root: tmp.path().to_path_buf(),
        });

        let resp = sites_round_trip(
            ctx,
            b"GET / HTTP/1.1\r\nHost: blog.duke.io\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert!(
            resp.contains("FROM-BACKEND"),
            "expected backend fallback, got: {resp}"
        );
    }

    /// Reproduces the production `worldtree.network` config exactly: the apex is
    /// DECLARED with fallthrough="none" and carries one unrelated route
    /// (`mimir` → Forgejo). A request for the BARE APEX must reach the sites
    /// resolver and be served from the materialized snapshot.
    ///
    /// Before the resolver arm was widened this returned 400 "Empty subdomain":
    /// `classify` short-circuits at main.rs:585 for an empty subdomain, which
    /// landed in the catch-all `Reject` arm and never consulted Sites.
    #[tokio::test(flavor = "multi_thread")]
    async fn bare_apex_reaches_sites_resolver_and_is_served() {
        let mut api = mockito::Server::new_async().await;
        let _m = api
            .mock("GET", "/api/sites/aliases/lookup?host=worldtree.network")
            .with_status(200)
            .with_body(r#"{"identikey_fp":"fp1","site_name":"wtnf"}"#)
            .create_async()
            .await;

        let tmp = tempfile::tempdir().unwrap();
        materialize(tmp.path(), "fp1", "wtnf", "<h1>apex-from-sites</h1>");

        let probe = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let dead = probe.local_addr().unwrap();
        drop(probe);

        let ctx = sites_ctx_with(
            SitesResolver {
                api_url: api.url(),
                backend: dead,
                sites_root: tmp.path().to_path_buf(),
            },
            vec![apex("worldtree.network", Fallthrough::None)],
            vec![route("worldtree.network", "mimir", "127.0.0.1:3000")],
        );

        let resp = sites_round_trip(
            ctx,
            b"GET / HTTP/1.1\r\nHost: worldtree.network\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert!(resp.starts_with("HTTP/1.1 200 OK"), "got: {resp}");
        assert!(resp.contains("<h1>apex-from-sites</h1>"), "got: {resp}");
        assert!(
            !resp.contains("Empty subdomain"),
            "bare apex must not short-circuit to 400: {resp}"
        );
    }

    /// The existing `mimir` route on the same apex must be unaffected by
    /// widening the resolver arm — a declared [[route]] still wins and never
    /// consults Sites.
    #[tokio::test(flavor = "multi_thread")]
    async fn declared_route_on_same_apex_still_wins_over_sites() {
        // Alias lookup that would answer if (wrongly) consulted.
        let mut api = mockito::Server::new_async().await;
        let _m = api
            .mock(
                "GET",
                "/api/sites/aliases/lookup?host=mimir.worldtree.network",
            )
            .with_status(200)
            .with_body(r#"{"identikey_fp":"fp1","site_name":"wtnf"}"#)
            .expect(0)
            .create_async()
            .await;

        let tmp = tempfile::tempdir().unwrap();
        materialize(tmp.path(), "fp1", "wtnf", "<h1>WRONG-sites-content</h1>");

        // Stub Forgejo.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let forgejo = listener.local_addr().unwrap();
        tokio::spawn(async move {
            if let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = [0u8; 1024];
                let _ = sock.read(&mut buf).await;
                let _ = sock
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 7\r\nConnection: close\r\n\r\nFORGEJO",
                    )
                    .await;
                let _ = sock.shutdown().await;
            }
        });

        let ctx = sites_ctx_with(
            SitesResolver {
                api_url: api.url(),
                backend: forgejo,
                sites_root: tmp.path().to_path_buf(),
            },
            vec![apex("worldtree.network", Fallthrough::None)],
            vec![route("worldtree.network", "mimir", &forgejo.to_string())],
        );

        let resp = sites_round_trip(
            ctx,
            b"GET / HTTP/1.1\r\nHost: mimir.worldtree.network\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert!(
            resp.contains("FORGEJO"),
            "declared route must still win: {resp}"
        );
        assert!(!resp.contains("WRONG-sites-content"), "got: {resp}");
        _m.assert_async().await; // resolver never consulted
    }

    /// A Sites miss on an unknown host 307s to the canonical berth, carrying
    /// the original Host as `?from=`.
    #[tokio::test(flavor = "multi_thread")]
    async fn resolver_miss_redirects_to_park() {
        let mut api = mockito::Server::new_async().await;
        let _m = api
            .mock("GET", "/api/sites/aliases/lookup?host=worldtree.network")
            .with_status(404)
            .with_body(r#"{"error":"not_found"}"#)
            .create_async()
            .await;

        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path()).unwrap();

        let ctx = sites_ctx_with(
            SitesResolver {
                api_url: api.url(),
                backend: "127.0.0.1:1".parse().unwrap(),
                sites_root: tmp.path().to_path_buf(),
            },
            vec![apex("worldtree.network", Fallthrough::None)],
            vec![route("worldtree.network", "mimir", "127.0.0.1:3000")],
        );

        let resp = sites_round_trip(
            ctx,
            b"GET / HTTP/1.1\r\nHost: worldtree.network\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert!(
            resp.starts_with("HTTP/1.1 307 Temporary Redirect")
                && resp
                    .contains("Location: https://park.worldtree.network/?from=worldtree.network"),
            "a Sites miss must redirect to the berth: {resp}"
        );
    }
}

#[cfg(test)]
#[path = "../../../openspec/changes/add-call-e2ee/spikes/c3-ingress/gateway_ingress_tests.rs"]
mod gateway_ingress_tests;
