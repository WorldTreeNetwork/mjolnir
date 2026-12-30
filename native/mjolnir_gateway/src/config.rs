//! TOML-first configuration loader for mjolnir-gateway with env-var fallback.
//!
//! - If a TOML file exists at the resolved path (default `/etc/mjolnir/gateway.toml`,
//!   overridable via `GATEWAY_CONFIG`), TOML is authoritative and env vars are
//!   ignored (spec Decision 10, startup-only).
//! - Otherwise, fall back to the legacy env-var + clap-driven shape.
//!
//! The primary consumer type is [`LoadedConfig`] — a validated, normalized view
//! of the gateway's runtime configuration.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;
use tracing::{info, warn};

use crate::declare::{self, Certificates, Yielded};

// ── Errors ────────────────────────────────────────────────────────────────────

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("I/O error reading config: {0}")]
    Io(#[from] std::io::Error),
    #[error("TOML parse error: {0}")]
    TomlParse(String),
    #[error("invalid config: {0}")]
    Invalid(String),
    #[error("invalid address {addr}: {source}")]
    InvalidAddr {
        addr: String,
        source: std::net::AddrParseError,
    },
    /// The base file is not there. `config classify` prints `reject` for this
    /// and no other failure.
    #[error("config file is missing")]
    Missing,
}

// ── TOML shape (wire types) ───────────────────────────────────────────────────

/// Raw TOML file shape. Validation and normalization happen in [`LoadedConfig`].
#[derive(Debug, Deserialize, Default, Clone)]
pub struct FileConfig {
    #[serde(default)]
    pub listen: Option<String>,
    #[serde(default)]
    pub listen_tls: Option<String>,
    pub quic: Option<QuicListener>,
    #[serde(default)]
    pub vm_default_port: Option<u16>,
    #[serde(default)]
    pub connect_timeout_secs: Option<u64>,
    #[serde(default)]
    pub response_timeout_secs: Option<u64>,
    #[serde(default)]
    pub pool_ttl_secs: Option<u64>,
    #[serde(default)]
    pub pool_max: Option<usize>,
    #[serde(default)]
    pub pool_probe_timeout_secs: Option<u64>,
    #[serde(default)]
    pub tls_expiry_fail_secs: Option<u64>,
    #[serde(default)]
    pub tls_session_cache: Option<usize>,

    #[serde(default)]
    pub acme: Option<AcmeSection>,
    #[serde(default)]
    pub tls: Option<TlsSection>,
    #[serde(default)]
    pub sites: Option<SitesSection>,

    #[serde(default, rename = "domain")]
    pub domains: Vec<DomainDecl>,

    #[serde(default, rename = "route")]
    pub routes: Vec<RouteDecl>,

    #[serde(default, rename = "alias")]
    pub aliases: Vec<AliasDecl>,

    #[serde(default, rename = "cert")]
    pub certs: Vec<CertDecl>,
}

impl FileConfig {
    /// True if this (drop-in) config declares anything beyond `[[route]]` /
    /// `[[alias]]` — i.e. an apex, a cert, or any server/ACME/TLS scalar. Used to
    /// enforce the drop-in security boundary.
    fn declares_non_route_alias_content(&self) -> bool {
        !self.domains.is_empty()
            || !self.certs.is_empty()
            || self.acme.is_some()
            || self.tls.is_some()
            || self.sites.is_some()
            || self.listen.is_some()
            || self.listen_tls.is_some()
            || self.quic.is_some()
            || self.vm_default_port.is_some()
            || self.connect_timeout_secs.is_some()
            || self.response_timeout_secs.is_some()
            || self.pool_ttl_secs.is_some()
            || self.pool_max.is_some()
            || self.pool_probe_timeout_secs.is_some()
            || self.tls_expiry_fail_secs.is_some()
            || self.tls_session_cache.is_some()
    }
}

/// A QUIC listener is owned by the gateway and runs the named wire protocol.
#[derive(Debug, Deserialize, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct QuicListener {
    pub listen: SocketAddr,
    pub protocol: QuicProtocol,
    pub metrics: Option<SocketAddr>,
}

#[derive(Debug, Deserialize, Clone, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum QuicProtocol {
    IrohQad,
}

#[derive(Debug, Deserialize, Default, Clone)]
#[serde(deny_unknown_fields)]
pub struct AcmeSection {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub directory: Option<String>,
    #[serde(default)]
    pub renew_before_secs: Option<u64>,
    #[serde(default)]
    pub cloudflare_api_token_file: Option<PathBuf>,
    /// Optional explicit name list. When set, it replaces the computed names.
    #[serde(default)]
    pub domains: Option<Vec<String>>,
}

#[derive(Debug, Deserialize, Default, Clone)]
pub struct TlsSection {
    #[serde(default)]
    pub cert: Option<PathBuf>,
    #[serde(default)]
    pub key: Option<PathBuf>,
}

#[derive(Debug, Deserialize, Default, Clone)]
pub struct SitesSection {
    #[serde(default)]
    pub mjolnir_api: Option<String>,
    #[serde(default)]
    pub mjolnir_backend: Option<String>,
    /// Root of the materialized-plaintext site tree the Elixir publisher writes
    /// to. Layout: `<sites_root>/<identikey_fp>/<site_name>/current`. Omitted →
    /// [`DEFAULT_SITES_ROOT`].
    #[serde(default)]
    pub sites_root: Option<PathBuf>,
}

#[derive(Debug, Deserialize, Clone)]
pub struct DomainDecl {
    pub suffix: String,
    #[serde(default)]
    pub fallthrough: Option<String>,
    /// `None` means the historical default: on for iroh, parked and sites;
    /// off for none. Routing does not read this.
    #[serde(default)]
    pub wildcard: Option<bool>,
    /// Who obtains the certificates of this apex's names: `dns-01` (absent
    /// means this), `http-01` or `none`. Routing does not read this. Earlier
    /// binaries ignore the key.
    #[serde(default)]
    pub certificates: Option<String>,
}

#[derive(Debug, Deserialize, Clone)]
pub struct RouteDecl {
    pub apex: String,
    pub subdomain: String,
    pub backend: String,
    /// Required and `true` for every `unix:` backend. Omitted on a TCP backend.
    /// `false` or omitted on a unix backend is a startup/reload error.
    #[serde(default)]
    pub require_tls: Option<bool>,
    /// `gateway.toml` or `gateway.d/<file>`. Not part of the TOML.
    #[serde(skip)]
    pub source_name: String,
}

/// A vanity-subdomain → Iroh node alias as declared in TOML. Unlike a
/// `[[route]]` (which targets a local TCP backend), an `[[alias]]` pins a
/// friendly subdomain to a specific Iroh `node` ID so the request is tunneled
/// over Iroh — exactly as if the subdomain had been the raw z32 node ID.
#[derive(Debug, Deserialize, Clone)]
pub struct AliasDecl {
    pub apex: String,
    pub subdomain: String,
    /// z32-encoded Iroh node ID (the VM's stable identity, e.g. `mj info`'s ticket).
    pub node: String,
    /// Optional target port inside the VM. Omitted → gateway's `vm_default_port`.
    #[serde(default)]
    pub port: Option<u16>,
    /// `gateway.toml` or `gateway.d/<file>`. Not part of the TOML.
    #[serde(skip)]
    pub source_name: String,
}

/// A bring-your-own TLS certificate as declared in TOML. The gateway serves
/// this cert when the TLS ClientHello's SNI exactly matches `host`, falling back
/// to the primary (ACME/static) cert otherwise. Lets an operator front a
/// hostname pointed at the gateway WITHOUT the gateway holding a Cloudflare API
/// token for that host's zone.
#[derive(Debug, Deserialize, Clone)]
pub struct CertDecl {
    pub host: String,
    pub cert: String,
    pub key: String,
}

// ── Normalized / validated view ──────────────────────────────────────────────

/// Fallthrough behavior for an apex when no explicit route matches a subdomain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fallthrough {
    /// Default — decode the subdomain as a z32 Iroh node ID.
    Iroh,
    /// Reject unmatched subdomains with 404.
    None,
    /// Serve the berth page for unmatched (and empty) subdomains. Binding a
    /// name is writing an `[[alias]]` to an Iroh node ID; local `[[route]]`
    /// still wins when the VM is on this host.
    Parked,
    /// Like `None` for routing, with a wildcard certificate. Static sites
    /// (`*.sites.worldtree.network`) are served by the sites resolver.
    Sites,
}

/// A single configured apex (normalized: lowercased).
#[derive(Debug, Clone)]
pub struct Apex {
    pub suffix: String,
    pub fallthrough: Fallthrough,
    /// Whether this apex contributes a one-label wildcard certificate name.
    pub wildcard: bool,
}

impl Fallthrough {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Iroh => "iroh",
            Self::None => "none",
            Self::Parked => "parked",
            Self::Sites => "sites",
        }
    }

    pub fn default_wildcard(self) -> bool {
        match self {
            Self::Iroh | Self::Parked | Self::Sites => true,
            Self::None => false,
        }
    }
}

/// Where a local `[[route]]` dials. TCP is the historical backend. `Unix` is
/// the call-ingress socket and is only constructed when `require_tls = true`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalBackend {
    Tcp(SocketAddr),
    Unix(PathBuf),
}

impl LocalBackend {
    pub fn tcp_addr(&self) -> Option<SocketAddr> {
        match self {
            Self::Tcp(addr) => Some(*addr),
            Self::Unix(_) => None,
        }
    }
}

impl std::fmt::Display for LocalBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Tcp(addr) => write!(f, "{addr}"),
            Self::Unix(path) => write!(f, "unix:{}", path.display()),
        }
    }
}

/// A single configured local-route entry. `subdomain` is lowercased and
/// does NOT contain the apex.
#[derive(Debug, Clone)]
pub struct Route {
    pub apex: String,
    pub subdomain: String,
    pub backend: LocalBackend,
    /// If a `[[route]]` shadows an `[[alias]]` for the same `(apex, subdomain)`,
    /// the alias's Iroh node is retained here so the gateway can fail over to
    /// the global overlay when the local backend is unreachable (Phase 3).
    /// `None` when no alias was shadowed.
    pub fallback_node: Option<String>,
    /// Target port for the retained Iroh `fallback_node` (mirrors `Alias::port`).
    pub fallback_port: Option<u16>,
}

impl Route {
    /// Render the synthetic `<node>[-<port>]` subdomain for the retained Iroh
    /// fallback, ready to feed into the same Iroh proxy path an alias uses.
    /// `None` when this route has no fallback node.
    pub fn fallback_target_subdomain(&self) -> Option<String> {
        self.fallback_node
            .as_ref()
            .map(|node| match self.fallback_port {
                Some(p) => format!("{}-{}", node, p),
                None => node.clone(),
            })
    }
}

/// A validated vanity-subdomain → Iroh node alias. `node_z32` has been verified
/// to decode to a 32-byte key. `subdomain`/`apex` are lowercased.
#[derive(Debug, Clone)]
pub struct Alias {
    pub apex: String,
    pub subdomain: String,
    pub node_z32: String,
    pub port: Option<u16>,
}

impl Alias {
    /// Render the synthetic subdomain string the Iroh proxy path consumes:
    /// `<node>` or `<node>-<port>`. This is fed verbatim into the same
    /// `parse_z32_subdomain` used for raw node-ID subdomains, so the entire
    /// dial/pool/forward machinery is reused unchanged.
    pub fn target_subdomain(&self) -> String {
        match self.port {
            Some(p) => format!("{}-{}", self.node_z32, p),
            None => self.node_z32.clone(),
        }
    }
}

/// A validated bring-your-own cert entry. `host` is lowercased; paths are not
/// required to exist at parse time (files may be dropped in before a SIGHUP).
#[derive(Debug, Clone)]
pub struct CertEntry {
    pub host: String,
    pub cert_path: PathBuf,
    pub key_path: PathBuf,
}

/// ACME configuration in a normalized, ready-to-use shape.
#[derive(Debug, Clone)]
pub struct AcmeSettings {
    pub enabled: bool,
    pub email: String,
    pub directory: String,
    pub renew_before_secs: u64,
    pub cloudflare_api_token_file: Option<PathBuf>,
    /// Explicit name override, if the user set `[acme].domains`.
    pub explicit_domains: Option<Vec<String>>,
}

/// Default root of the materialized-plaintext site tree. Must track the Elixir
/// side's `:mjolnir, :sites_materialized_root` (see `config/config.exs` and
/// `Mjolnir.Sites.Materializer.root/0`) — the two sides meet only here.
pub const DEFAULT_SITES_ROOT: &str = "/var/lib/mjolnir/btrfs/@sites/materialized";

/// Validated sites-alias resolver config. Present only when both `mjolnir_api`
/// and `mjolnir_backend` are set in the `[sites]` section.
#[derive(Debug, Clone)]
pub struct SitesResolver {
    /// Base URL of Mjolnir's HTTP API, e.g. `"http://127.0.0.1:4000"`.
    pub api_url: String,
    /// TCP address to forward bytes to when the site cannot be served locally.
    pub backend: SocketAddr,
    /// Root of the materialized-plaintext site tree. The gateway serves
    /// `<sites_root>/<fp>/<site>/current/` directly when it exists, and only
    /// falls back to `backend` when it doesn't.
    pub sites_root: PathBuf,
}

/// Fully-validated runtime config consumed by `main.rs`.
#[derive(Debug, Clone)]
pub struct LoadedConfig {
    pub source: ConfigSource,
    pub listen: Option<SocketAddr>,
    pub listen_tls: Option<SocketAddr>,
    pub quic: Option<QuicListener>,
    pub vm_default_port: u16,
    pub connect_timeout_secs: u64,
    pub response_timeout_secs: u64,
    pub pool_ttl_secs: u64,
    pub pool_max: usize,
    pub pool_probe_timeout_secs: u64,
    pub tls_expiry_fail_secs: u64,
    pub tls_session_cache: usize,
    pub tls_cert_path: Option<PathBuf>,
    pub tls_key_path: Option<PathBuf>,
    pub acme: AcmeSettings,
    pub apexes: Vec<Apex>,
    pub routes: Vec<Route>,
    pub aliases: Vec<Alias>,
    pub extra_certs: Vec<CertEntry>,
    pub sites_resolver: Option<SitesResolver>,
    /// The DNS-01 list: `[acme].domains` when set, and otherwise every name of
    /// the base file whose issuer is `dns-01`.
    pub names: Vec<String>,
    /// Every accepted route and alias, including an alias a route shadows.
    pub hosts: Vec<CheckedHost>,
    /// SHA-256 over the base bytes and each drop-in name and bytes.
    pub digest: String,
}

/// What a load gives: the configuration, and what its base file says about
/// certificates.
#[derive(Debug, Clone)]
pub struct Loaded {
    pub config: LoadedConfig,
    /// The issuer of every name the base file declares or reserves.
    pub declared: declare::Base,
}

impl std::ops::Deref for Loaded {
    type Target = LoadedConfig;
    fn deref(&self) -> &LoadedConfig {
        &self.config
    }
}

/// One accepted `[[route]]` or `[[alias]]`, in the shape `config check` prints.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedHost {
    pub fqdn: String,
    pub kind: &'static str,
    pub source: String,
    pub backend: String,
    /// The backend as the loader parsed it. An alias has none: version 1 of
    /// the serving answer shows the node id and not the optional port.
    pub endpoint: Option<ParsedEndpoint>,
}

/// A route backend after parsing. An IPv4-mapped IPv6 address is dotted IPv4.
/// `scope` is set only when an IPv6 scope id is not zero.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParsedEndpoint {
    Tcp {
        ip: String,
        port: u16,
        scope: Option<u32>,
    },
    Unix(String),
}

impl ParsedEndpoint {
    pub fn from_tcp(addr: std::net::SocketAddr) -> Self {
        match addr {
            std::net::SocketAddr::V4(v4) => Self::Tcp {
                ip: v4.ip().to_string(),
                port: v4.port(),
                scope: None,
            },
            std::net::SocketAddr::V6(v6) => {
                let scope = v6.scope_id();
                Self::Tcp {
                    ip: match v6.ip().to_ipv4_mapped() {
                        Some(v4) => v4.to_string(),
                        None => v6.ip().to_string(),
                    },
                    port: v6.port(),
                    scope: (scope != 0).then_some(scope),
                }
            }
        }
    }

    pub fn from_unix(path: &Path) -> Self {
        Self::Unix(path.to_string_lossy().into_owned())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigSource {
    Toml,
    Env,
}

// ── Default path resolution ───────────────────────────────────────────────────

/// The resolved path the loader will consult at startup. Respects
/// `GATEWAY_CONFIG` if set.
pub fn resolve_config_path() -> PathBuf {
    std::env::var("GATEWAY_CONFIG")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("/etc/mjolnir/gateway.toml"))
}

// ── Validation helpers ────────────────────────────────────────────────────────

pub(crate) fn is_ascii_fqdn(s: &str) -> bool {
    if s.is_empty() || s.len() > 253 {
        return false;
    }
    // No leading/trailing dots, no empty labels.
    if s.starts_with('.') || s.ends_with('.') {
        return false;
    }
    // ASCII only, letters/digits/hyphens/dots; no underscores, no wildcards.
    if !s.is_ascii() {
        return false;
    }
    for label in s.split('.') {
        if label.is_empty() || label.len() > 63 {
            return false;
        }
        // Labels cannot start or end with hyphen.
        if label.starts_with('-') || label.ends_with('-') {
            return false;
        }
        if !label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            return false;
        }
    }
    true
}

/// Shared pathname cap for the gateway and the controller Unix listener.
/// Counted in bytes, not characters, and excluding the NUL. 100 is inside both
/// `sockaddr_un.sun_path` sizes (macOS 104, Linux 108, each including NUL).
pub const UNIX_SOCKET_PATH_MAX_BYTES: usize = 100;

/// TCP backends are `SocketAddr` text. A port may be written with leading
/// zeroes (`127.0.0.1:` and 1,025 zeroes and `80`); the endpoint uses the
/// numeric port and `CheckedHost.backend` keeps the text as written, with no
/// extra length cap.
fn parse_tcp_backend(backend: &str) -> Result<std::net::SocketAddr, String> {
    if let Ok(addr) = backend.parse() {
        return Ok(addr);
    }
    let Some((host, port)) = backend.rsplit_once(':') else {
        return Err(format!("not a socket address: {backend}"));
    };
    if !port.bytes().all(|b| b.is_ascii_digit()) || port.is_empty() {
        return Err(format!("not a socket address: {backend}"));
    }
    let trimmed = port.trim_start_matches('0');
    let trimmed = if trimmed.is_empty() { "0" } else { trimmed };
    format!("{host}:{trimmed}")
        .parse()
        .map_err(|err| format!("not a socket address: {err}"))
}

/// `unix:<absolute path>` or a hard error if the value claims to be unix.
/// `None` means this is not a unix backend (TCP parsing applies).
///
/// The path is checked as raw text. `Path::components` is not used: it drops
/// interior `.` segments and would accept `/tmp/./call.sock`.
fn unix_backend_path(backend: &str) -> Option<Result<PathBuf, String>> {
    if !backend_claims_unix(backend) {
        return None;
    }
    if backend != backend.trim() {
        return Some(Err(
            "unix backend must not have surrounding whitespace".to_owned()
        ));
    }
    if !backend.starts_with("unix:") {
        return Some(Err("backend prefix must be lowercase 'unix:'".to_owned()));
    }
    Some(validate_unix_socket_path(&backend[5..]))
}

fn validate_unix_socket_path(raw: &str) -> Result<PathBuf, String> {
    if raw.is_empty() {
        return Err("path must be an absolute path with a filename".into());
    }
    if raw.bytes().any(|b| b == 0 || b.is_ascii_control())
        || raw.starts_with(char::is_whitespace)
        || raw.ends_with(char::is_whitespace)
    {
        return Err(
            "path must not include leading or trailing whitespace, NUL, or control bytes".into(),
        );
    }
    if !raw.starts_with('/') {
        return Err("path must be absolute".into());
    }
    if raw.len() > UNIX_SOCKET_PATH_MAX_BYTES {
        return Err(format!(
            "path is {} bytes; the shared unix pathname cap is {UNIX_SOCKET_PATH_MAX_BYTES} bytes plus a NUL",
            raw.len()
        ));
    }
    let mut parts = raw.split('/');
    let lead = parts.next();
    if lead != Some("") {
        return Err("path must be absolute".into());
    }
    let segments: Vec<&str> = parts.collect();
    if segments.iter().any(|s| s.is_empty()) {
        return Err("path must not contain a repeated or trailing '/'".into());
    }
    if segments.iter().any(|s| *s == "." || *s == "..") {
        return Err("path must not contain '.' or '..' segments".into());
    }
    match segments.last() {
        Some(name) if !name.is_empty() => {}
        _ => return Err("path must name a socket file".into()),
    }
    Ok(PathBuf::from(raw))
}

fn is_ascii_label(s: &str) -> bool {
    // A bare subdomain label set (may contain dots for multi-level subdomains like "git.api").
    if s.is_empty() || s.len() > 253 {
        return false;
    }
    if s.starts_with('.') || s.ends_with('.') {
        return false;
    }
    if !s.is_ascii() {
        return false;
    }
    for label in s.split('.') {
        if label.is_empty() || label.len() > 63 {
            return false;
        }
        if label.starts_with('-') || label.ends_with('-') {
            return false;
        }
        if !label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            return false;
        }
    }
    true
}

/// True if `s` is a z32 string that decodes to exactly 32 bytes — the shape of
/// an Iroh node ID / ed25519 public key. Mirrors `main.rs::resolve_ticket`'s
/// decode so a bad `[[alias]]` node is rejected at load time, not per-request.
fn is_valid_node_z32(s: &str) -> bool {
    matches!(z32::decode(s.as_bytes()), Ok(bytes) if bytes.len() == 32)
}

fn parse_fallthrough(s: Option<&str>) -> Result<Fallthrough, ConfigError> {
    match s {
        None => Ok(Fallthrough::Iroh),
        Some("iroh") => Ok(Fallthrough::Iroh),
        Some("none") => Ok(Fallthrough::None),
        Some("parked") => Ok(Fallthrough::Parked),
        Some("sites") => Ok(Fallthrough::Sites),
        Some(other) => Err(ConfigError::Invalid(format!(
            "invalid fallthrough value {:?}; must be \"iroh\", \"none\", \"parked\", or \"sites\"",
            other
        ))),
    }
}

fn parse_optional_socketaddr(s: &Option<String>) -> Result<Option<SocketAddr>, ConfigError> {
    match s {
        None => Ok(None),
        Some(v) if v.is_empty() => Ok(None),
        Some(v) => {
            let addr = v
                .parse::<SocketAddr>()
                .map_err(|e| ConfigError::InvalidAddr {
                    addr: v.clone(),
                    source: e,
                })?;
            Ok(Some(addr))
        }
    }
}

// ── SAN list auto-derivation ──────────────────────────────────────────────────

/// Whether `cert_host` already serves `name`, so the name must not be added to
/// an ACME order. Exact match, or a one-label wildcard (`*.example.com` covers
/// `git.example.com` and not the apex or a multi-label name).
pub fn cert_host_covers(cert_host: &str, name: &str) -> bool {
    fn norm(s: &str) -> String {
        s.trim().trim_end_matches('.').to_ascii_lowercase()
    }
    let host = norm(cert_host);
    let name = norm(name);
    if host.is_empty() || name.is_empty() {
        return false;
    }
    if host == name {
        return true;
    }
    let Some(suffix) = host.strip_prefix("*.") else {
        return false;
    };
    if suffix.is_empty() || suffix.contains('*') {
        return false;
    }
    let Some(rest) = name.strip_suffix(suffix) else {
        return false;
    };
    let Some(label) = rest.strip_suffix('.') else {
        return false;
    };
    !label.is_empty() && !label.contains('.') && label != "*"
}

fn one_token_path(path: &Path) -> Result<PathBuf, ConfigError> {
    let text = path.to_string_lossy();
    if text.is_empty() || text.contains('\n') || text.contains('\0') || text.contains(',') {
        return Err(ConfigError::Invalid(
            "cloudflare_api_token_file must be one path".into(),
        ));
    }
    Ok(path.to_path_buf())
}

/// A gateway that would refuse to bind is not a successful check, classify or reload.
fn require_listener(cfg: &LoadedConfig) -> Result<(), ConfigError> {
    if cfg.listen.is_none() && cfg.listen_tls.is_none() && cfg.quic.is_none() {
        return Err(ConfigError::Invalid("no listeners configured".into()));
    }
    // The TCP sockets. The QUIC listener is UDP and may have the address and
    // port of a TCP listener; its metrics endpoint is TCP.
    let tcp: Vec<(&str, std::net::SocketAddr)> = [
        ("listen", cfg.listen),
        ("listen_tls", cfg.listen_tls),
        ("[quic] metrics", cfg.quic.as_ref().and_then(|q| q.metrics)),
    ]
    .into_iter()
    .filter_map(|(what, addr)| Some((what, addr?)))
    .collect();
    let wildcards = Wildcards::of_this_host();
    for (i, (what, addr)) in tcp.iter().enumerate() {
        for (other_what, other) in &tcp[i + 1..] {
            if tcp_binds_collide(*addr, *other, wildcards) {
                return Err(ConfigError::Invalid(format!(
                    "{what} {addr} and {other_what} {other} share a TCP port; they cannot both bind"
                )));
            }
        }
    }
    Ok(())
}

/// What a wildcard listener keeps other listeners on its port from binding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wildcards {
    /// Nothing but the same address: macOS, where a wildcard shares its port
    /// with a specific address, and two wildcards collide in one bind order
    /// only. Nothing is refused there that some order can bind.
    Shared,
    /// Every address of its family: Linux with `net.ipv6.bindv6only=1`.
    OwnFamily,
    /// The same, and `[::]` takes IPv4 too: Linux by default.
    DualStack,
}

impl Wildcards {
    fn of_this_host() -> Self {
        if !cfg!(target_os = "linux") {
            return Self::Shared;
        }
        match std::fs::read_to_string("/proc/sys/net/ipv6/bindv6only") {
            Ok(value) if value.trim() == "0" => Self::DualStack,
            // Only claim a collision that is certain.
            _ => Self::OwnFamily,
        }
    }
}

/// Whether two TCP listeners cannot both bind: the same port, and the same
/// address or a wildcard that covers the other. Port 0 is chosen by the kernel
/// and never collides.
fn tcp_binds_collide(
    a: std::net::SocketAddr,
    b: std::net::SocketAddr,
    wildcards: Wildcards,
) -> bool {
    use std::net::IpAddr;
    if a.port() == 0 || a.port() != b.port() {
        return false;
    }
    let covers = |wild: IpAddr, other: IpAddr| match wild {
        _ if wildcards == Wildcards::Shared => false,
        IpAddr::V6(v6) => {
            v6.is_unspecified() && (other.is_ipv6() || wildcards == Wildcards::DualStack)
        }
        IpAddr::V4(v4) => v4.is_unspecified() && other.is_ipv4(),
    };
    let (a, b) = (a.ip().to_canonical(), b.ip().to_canonical());
    a == b || covers(a, b) || covers(b, a)
}

// ── Loader entry points ───────────────────────────────────────────────────────

/// Load the gateway configuration.
///
/// If `path` exists, TOML is authoritative: the base file is parsed, then every
/// `*.toml` in the sibling drop-in directory (default `<parent>/gateway.d/`,
/// overridable via `GATEWAY_CONFIG_D`) is merged in — but drop-ins may declare
/// ONLY `[[route]]`/`[[alias]]` entries (a security boundary: they cannot add
/// apexes or change server/ACME/TLS/cert settings). Merging happens *before*
/// validation so a generated route uniformly shadows a base alias.
///
/// Otherwise the env-var fallback path is used (see [`load_from_env`]).
/// How a loader treats a missing base file and a bad drop-in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadMode {
    /// Missing base file falls back to the environment. Bad ordinary drop-ins
    /// are skipped. A unix or `require_tls` drop-in that fails its schema is fatal.
    Server,
    /// No environment. Any drop-in that cannot be read or parsed is fatal.
    Check,
    /// Missing base file is [`ConfigError::Missing`]. An unparseable drop-in is
    /// skipped. Any other base failure is returned.
    Classify,
}

/// Substitute a drop-in that may not exist yet. `file_name` is a bare name.
#[derive(Debug, Clone)]
pub struct ReplaceFile {
    pub file_name: String,
    pub bytes: Vec<u8>,
}

pub fn load(path: &Path) -> Result<Loaded, ConfigError> {
    match load_with(path, LoadMode::Server, None) {
        Err(ConfigError::Missing) => load_from_env(),
        other => other,
    }
}

/// Load a TOML config that is already known to be the process's mode.
/// A missing file is an error. Used by SIGHUP so a deleted file cannot fall
/// through to the environment.
pub fn load_existing(path: &Path) -> Result<Loaded, ConfigError> {
    match load_with(path, LoadMode::Server, None) {
        Err(ConfigError::Missing) => Err(ConfigError::Invalid(format!(
            "config file {} is missing; keeping the running config",
            path.display()
        ))),
        other => other,
    }
}

pub fn load_with(
    path: &Path,
    mode: LoadMode,
    replace: Option<&ReplaceFile>,
) -> Result<Loaded, ConfigError> {
    if mode == LoadMode::Check {
        if let Some(replace) = replace {
            validate_replace_name(&replace.file_name)?;
        }
    }
    let base_bytes = match crate::files::read_regular(path, crate::files::MAX_CONFIG) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(ConfigError::Missing),
        Err(e) => return Err(ConfigError::Io(e)),
    };
    let text = std::str::from_utf8(&base_bytes).map_err(|e| {
        ConfigError::TomlParse(format!("invalid UTF-8 in {}: {}", path.display(), e))
    })?;
    let mut file: FileConfig =
        toml::from_str(text).map_err(|e| ConfigError::TomlParse(e.to_string()))?;
    tag_source(&mut file.routes, &mut file.aliases, "gateway.toml");
    let dropins = read_dropins(path, mode, replace)?;
    merge_parsed_dropins(&mut file, &dropins, mode)?;
    let digest = config_digest(&base_bytes, &dropins);
    let mut loaded = validate_and_normalize(file, ConfigSource::Toml)?;
    loaded.config.digest = digest;
    require_listener(&loaded)?;
    Ok(loaded)
}

fn validate_replace_name(name: &str) -> Result<(), ConfigError> {
    if name.is_empty()
        || name.contains('/')
        || name.contains('\\')
        || name == "."
        || name == ".."
        || !name.ends_with(".toml")
    {
        return Err(ConfigError::Invalid(format!(
            "--replace file must be a bare *.toml name, got {name:?}"
        )));
    }
    Ok(())
}

fn tag_source(routes: &mut [RouteDecl], aliases: &mut [AliasDecl], source: &str) {
    for route in routes {
        route.source_name = source.to_owned();
    }
    for alias in aliases {
        alias.source_name = source.to_owned();
    }
}

/// SHA-256 over the base file bytes and each drop-in's source name and bytes,
/// in sorted name order. A comment-only change changes the digest.
pub fn config_digest(base: &[u8], dropins: &[(String, Vec<u8>)]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"mjolnir-gateway-config-v1\n");
    hasher.update(b"gateway.toml\n");
    hasher.update((base.len() as u64).to_le_bytes());
    hasher.update(base);
    for (name, bytes) in dropins {
        hasher.update(name.as_bytes());
        hasher.update(b"\n");
        hasher.update((bytes.len() as u64).to_le_bytes());
        hasher.update(bytes);
    }
    hex::encode(hasher.finalize())
}

pub fn declared_fqdn(apex: &str, subdomain: &str) -> String {
    if subdomain.is_empty() {
        apex.to_owned()
    } else {
        format!("{subdomain}.{apex}")
    }
}

fn read_dropins(
    base: &Path,
    mode: LoadMode,
    replace: Option<&ReplaceFile>,
) -> Result<Vec<(String, Vec<u8>)>, ConfigError> {
    let dir = if mode == LoadMode::Server {
        config_d_dir(base)
    } else {
        // Check and classify do not consult GATEWAY_CONFIG_D.
        base.parent()
            .unwrap_or_else(|| Path::new("."))
            .join("gateway.d")
    };
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    let meta = match std::fs::symlink_metadata(&dir) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            // An absent directory is optional. A replacement candidate is still
            // checked. A dangling link is not an absent directory.
            if mode == LoadMode::Check {
                if let Some(replace) = replace {
                    files.push((
                        format!("gateway.d/{}", replace.file_name),
                        replace.bytes.clone(),
                    ));
                }
            }
            return Ok(files);
        }
        Err(e) => return Err(ConfigError::Io(e)),
    };
    if meta.file_type().is_symlink() && std::fs::metadata(&dir).is_err() {
        return Err(ConfigError::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("drop-in directory {} is a dangling link", dir.display()),
        )));
    }
    if !meta.file_type().is_dir() && !meta.file_type().is_symlink() {
        return Err(ConfigError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("drop-in path {} is not a directory", dir.display()),
        )));
    }
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(e) => return Err(ConfigError::Io(e)),
    };
    {
        let mut paths: Vec<PathBuf> = Vec::new();
        for entry in entries {
            let entry = entry.map_err(ConfigError::Io)?;
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) == Some("toml") {
                paths.push(path);
            }
        }
        paths.sort();
        for path in paths {
            let file_name = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("drop-in.toml")
                .to_owned();
            let source = format!("gateway.d/{file_name}");
            if mode == LoadMode::Check {
                if let Some(replace) = replace {
                    if replace.file_name == file_name {
                        files.push((source, replace.bytes.clone()));
                        continue;
                    }
                }
            }
            match crate::files::read_regular(&path, crate::files::MAX_CONFIG) {
                Ok(bytes) => files.push((source, bytes)),
                Err(e) => return Err(ConfigError::Io(e)),
            }
        }
    }
    if mode == LoadMode::Check {
        if let Some(replace) = replace {
            let source = format!("gateway.d/{}", replace.file_name);
            if !files.iter().any(|(name, _)| name == &source) {
                files.push((source, replace.bytes.clone()));
                files.sort_by(|a, b| a.0.cmp(&b.0));
            }
        }
    }
    Ok(files)
}

/// Resolve the drop-in directory: `GATEWAY_CONFIG_D` if set, else
/// `<parent-of-base>/gateway.d/`.
fn config_d_dir(base: &Path) -> PathBuf {
    if let Ok(dir) = std::env::var("GATEWAY_CONFIG_D") {
        if !dir.is_empty() {
            return PathBuf::from(dir);
        }
    }
    base.parent()
        .unwrap_or_else(|| Path::new("."))
        .join("gateway.d")
}

fn merge_parsed_dropins(
    base: &mut FileConfig,
    dropins: &[(String, Vec<u8>)],
    mode: LoadMode,
) -> Result<(), ConfigError> {
    for (source, bytes) in dropins {
        let text = match std::str::from_utf8(bytes) {
            Ok(text) => text,
            Err(e) => {
                if mode == LoadMode::Check {
                    return Err(ConfigError::TomlParse(format!(
                        "invalid UTF-8 in {source}: {e}"
                    )));
                }
                warn!(
                    event = "config.dropin_parse_error",
                    path = %source,
                    error = %e,
                    "malformed gateway drop-in — skipping"
                );
                continue;
            }
        };
        let parsed: toml::Value = match toml::from_str(text) {
            Ok(v) => v,
            Err(e) => {
                if mode == LoadMode::Check {
                    return Err(ConfigError::TomlParse(format!(
                        "gateway drop-in {source}: {e}"
                    )));
                }
                warn!(
                    event = "config.dropin_parse_error",
                    path = %source,
                    error = %e,
                    "malformed gateway drop-in — skipping"
                );
                continue;
            }
        };
        let mut dropin: FileConfig = match FileConfig::deserialize(parsed.clone()) {
            Ok(f) => f,
            Err(e) => {
                if dropin_route_schema_is_unix_or_tls(&parsed) && mode != LoadMode::Classify {
                    return Err(ConfigError::Invalid(format!(
                        "gateway drop-in {source} declares a unix or require_tls route that failed schema checks: {e}"
                    )));
                }
                if mode == LoadMode::Check {
                    return Err(ConfigError::TomlParse(format!(
                        "gateway drop-in {source}: {e}"
                    )));
                }
                warn!(
                    event = "config.dropin_parse_error",
                    path = %source,
                    error = %e,
                    "malformed gateway drop-in — skipping"
                );
                continue;
            }
        };
        if dropin.declares_non_route_alias_content() {
            warn!(
                event = "config.dropin_forbidden_section",
                path = %source,
                "gateway drop-in declares apex/cert/server settings — ignoring those; only [[route]]/[[alias]] are merged"
            );
        }
        tag_source(&mut dropin.routes, &mut dropin.aliases, source);
        let n_routes = dropin.routes.len();
        let n_aliases = dropin.aliases.len();
        base.routes.extend(dropin.routes);
        base.aliases.extend(dropin.aliases);
        info!(
            event = "config.dropin_merged",
            path = %source,
            routes = n_routes,
            aliases = n_aliases,
            "merged gateway drop-in"
        );
    }
    Ok(())
}

/// True when a parsed drop-in has a route table that is trying to be the
/// TLS-only unix backend, or that sets `require_tls`, even if serde cannot
/// turn the table into [`RouteDecl`]. Comments and non-route text are ignored
/// because this walks the TOML value, not the source.
fn dropin_route_schema_is_unix_or_tls(doc: &toml::Value) -> bool {
    let Some(routes) = doc.get("route") else {
        return false;
    };
    let claims_protected_route = |route: &toml::Value| {
        let Some(table) = route.as_table() else {
            return false;
        };
        if table.contains_key("require_tls") {
            return true;
        }
        match table.get("backend") {
            Some(toml::Value::String(backend)) => backend_claims_unix(backend),
            _ => false,
        }
    };
    match routes {
        toml::Value::Array(routes) => routes.iter().any(claims_protected_route),
        // A mistaken [route] still declares security-sensitive intent. Its schema
        // error must not turn a protected route into a successful empty reload.
        toml::Value::Table(_) => claims_protected_route(routes),
        _ => false,
    }
}

fn backend_claims_unix(backend: &str) -> bool {
    backend
        .trim_start()
        .get(..5)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("unix:"))
}

/// Parse and validate a TOML document string. Surfaces Decision-6 warnings via
/// the `tracing` crate.
pub fn load_from_toml_str(text: &str) -> Result<Loaded, ConfigError> {
    let file: FileConfig =
        toml::from_str(text).map_err(|e| ConfigError::TomlParse(e.to_string()))?;
    validate_and_normalize(file, ConfigSource::Toml)
}

/// Build a `LoadedConfig` from process environment variables. Preserves the
/// pre-upgrade single-apex deployment semantics (AC 1).
pub fn load_from_env() -> Result<Loaded, ConfigError> {
    // Legacy env-var shape. We read vars manually rather than via clap because
    // we're already inside the unified loader; clap is reserved for env-fallback
    // callers that still use the old argv interface.
    fn env_opt(name: &str) -> Option<String> {
        std::env::var(name).ok().filter(|v| !v.is_empty())
    }

    let domain = env_opt("GATEWAY_DOMAIN").unwrap_or_else(|| "vm.worldtree.network".to_owned());
    let listen = env_opt("GATEWAY_LISTEN").unwrap_or_else(|| "0.0.0.0:8080".to_owned());
    let tls_listen = env_opt("GATEWAY_TLS_LISTEN").unwrap_or_else(|| "0.0.0.0:443".to_owned());

    let vm_default_port: u16 = env_opt("GATEWAY_DEFAULT_PORT")
        .map(|v| v.parse().unwrap_or(80))
        .unwrap_or(80);
    let connect_timeout_secs: u64 = env_opt("GATEWAY_CONNECT_TIMEOUT")
        .map(|v| v.parse().unwrap_or(15))
        .unwrap_or(15);
    let response_timeout_secs: u64 = env_opt("GATEWAY_RESPONSE_TIMEOUT")
        .map(|v| v.parse().unwrap_or(30))
        .unwrap_or(30);
    let pool_ttl_secs: u64 = env_opt("GATEWAY_POOL_TTL")
        .map(|v| v.parse().unwrap_or(300))
        .unwrap_or(300);
    let pool_max: usize = env_opt("GATEWAY_POOL_MAX")
        .map(|v| v.parse().unwrap_or(256))
        .unwrap_or(256);
    let pool_probe_timeout_secs: u64 = env_opt("GATEWAY_POOL_PROBE_TIMEOUT")
        .map(|v| v.parse().unwrap_or(10))
        .unwrap_or(10);
    let tls_expiry_fail_secs: u64 = env_opt("GATEWAY_TLS_EXPIRY_FAIL_SECS")
        .map(|v| v.parse().unwrap_or(86400))
        .unwrap_or(86400);
    let tls_session_cache: usize = env_opt("GATEWAY_TLS_SESSION_CACHE")
        .map(|v| v.parse().unwrap_or(4096))
        .unwrap_or(4096);

    let tls_cert = env_opt("GATEWAY_TLS_CERT").map(PathBuf::from);
    let tls_key = env_opt("GATEWAY_TLS_KEY").map(PathBuf::from);

    let acme_enabled = env_opt("GATEWAY_ACME").as_deref() == Some("enabled");
    let acme_email = env_opt("GATEWAY_ACME_EMAIL").unwrap_or_default();
    let acme_directory = env_opt("GATEWAY_ACME_DIRECTORY")
        .unwrap_or_else(|| "https://acme-v02.api.letsencrypt.org/directory".to_owned());
    let acme_renew_before_secs: u64 = env_opt("GATEWAY_ACME_RENEW_BEFORE_SECS")
        .map(|v| v.parse().unwrap_or(2_592_000))
        .unwrap_or(2_592_000);
    let acme_domains_env = match env_opt("GATEWAY_ACME_DOMAINS") {
        None => None,
        Some(v) => {
            let mut out = Vec::new();
            for name in v.split(',') {
                let name = name.trim().to_ascii_lowercase();
                if name.is_empty() {
                    continue;
                }
                let stripped = name.strip_prefix("*.").unwrap_or(name.as_str());
                if !is_ascii_fqdn(stripped) {
                    return Err(ConfigError::Invalid(format!(
                        "GATEWAY_ACME_DOMAINS entry {name:?} is not a valid ASCII FQDN"
                    )));
                }
                if !out.iter().any(|existing: &String| existing == &name) {
                    out.push(name);
                }
            }
            if out.is_empty() {
                return Err(ConfigError::Invalid(
                    "GATEWAY_ACME_DOMAINS has no names".into(),
                ));
            }
            Some(out)
        }
    };

    // Env-mode always yields exactly one apex, derived from GATEWAY_DOMAIN, with
    // Iroh fallthrough (matches pre-upgrade behavior).
    let suffix_lower = domain.to_ascii_lowercase();
    if !is_ascii_fqdn(&suffix_lower) {
        return Err(ConfigError::Invalid(format!(
            "GATEWAY_DOMAIN {:?} is not a valid FQDN",
            domain
        )));
    }
    let apexes = vec![Apex {
        suffix: suffix_lower.clone(),
        fallthrough: Fallthrough::Iroh,
        wildcard: true,
    }];

    let listen = parse_optional_socketaddr(&Some(listen))?;
    let listen_tls = parse_optional_socketaddr(&Some(tls_listen))?;
    let declared = declare::Base::new(
        acme_domains_env.as_deref(),
        &[],
        &yielded_names(&apexes, &[], &[]),
        &[(suffix_lower, Certificates::Dns01)],
    );

    let config = LoadedConfig {
        source: ConfigSource::Env,
        listen,
        listen_tls,
        quic: None,
        vm_default_port,
        connect_timeout_secs,
        response_timeout_secs,
        pool_ttl_secs,
        pool_max,
        pool_probe_timeout_secs,
        tls_expiry_fail_secs,
        tls_session_cache,
        tls_cert_path: tls_cert,
        tls_key_path: tls_key,
        acme: AcmeSettings {
            enabled: acme_enabled,
            email: acme_email,
            directory: acme_directory,
            renew_before_secs: acme_renew_before_secs,
            cloudflare_api_token_file: None,
            explicit_domains: acme_domains_env,
        },
        apexes,
        routes: Vec::new(),
        aliases: Vec::new(),
        extra_certs: Vec::new(),
        sites_resolver: None,
        names: declared.dns01_names(),
        hosts: Vec::new(),
        digest: config_digest(b"mjolnir-gateway-env\n", &[]),
    };
    require_listener(&config)?;
    Ok(Loaded { config, declared })
}

// ── TOML validation ───────────────────────────────────────────────────────────

fn validate_and_normalize(file: FileConfig, source: ConfigSource) -> Result<Loaded, ConfigError> {
    // ── Apexes ────────────────────────────────────────────────────────────────
    if file.domains.is_empty() {
        return Err(ConfigError::Invalid(
            "empty [[domain]] list — gateway has nothing to serve".into(),
        ));
    }

    let mut apexes: Vec<Apex> = Vec::with_capacity(file.domains.len());
    let mut certificates: Vec<(String, Certificates)> = Vec::with_capacity(file.domains.len());
    for d in &file.domains {
        // Fatal: wildcard or invalid FQDN.
        if d.suffix.contains('*') {
            return Err(ConfigError::Invalid(format!(
                "[[domain]] suffix {:?} contains wildcard; use a bare FQDN (wildcards are added to the cert SAN list automatically)",
                d.suffix
            )));
        }
        let lower = d.suffix.to_ascii_lowercase();
        if !is_ascii_fqdn(&lower) {
            return Err(ConfigError::Invalid(format!(
                "[[domain]] suffix {:?} is not a valid ASCII FQDN (IDN/punycode is not supported)",
                d.suffix
            )));
        }
        let fallthrough = parse_fallthrough(d.fallthrough.as_deref())?;
        let wildcard = d.wildcard.unwrap_or_else(|| fallthrough.default_wildcard());
        let issuer = Certificates::parse(d.certificates.as_deref()).map_err(|detail| {
            ConfigError::Invalid(format!("[[domain]] {:?}: {detail}", d.suffix))
        })?;

        // Warn on duplicate apex; keep first.
        if apexes.iter().any(|a| a.suffix == lower) {
            warn!(
                event = "config.duplicate_apex",
                apex = %lower,
                "duplicate [[domain]] suffix — keeping first declaration"
            );
            continue;
        }

        certificates.push((lower.clone(), issuer));
        apexes.push(Apex {
            suffix: lower,
            fallthrough,
            wildcard,
        });
    }

    if apexes.is_empty() {
        return Err(ConfigError::Invalid(
            "no valid apexes after deduplication".into(),
        ));
    }

    // ── Routes ────────────────────────────────────────────────────────────────
    // Every unix key is known before TCP parsing. A later or earlier TCP
    // declaration on that key is a conflict even when its address is invalid,
    // so the skip path cannot drop it.
    let mut routes: Vec<Route> = Vec::new();
    let mut hosts: Vec<CheckedHost> = Vec::new();
    let mut unix_fqdns: Vec<String> = Vec::new();
    for r in &file.routes {
        if unix_backend_path(&r.backend).is_none() {
            continue;
        }
        let apex_lower = r.apex.to_ascii_lowercase();
        let sub_lower = r.subdomain.to_ascii_lowercase();
        let fqdn = declared_fqdn(&apex_lower, &sub_lower);
        let where_ = format!("{apex_lower}/{sub_lower}");
        let path = unix_backend_path(&r.backend)
            .expect("prefix checked above")
            .map_err(|detail| ConfigError::Invalid(format!("unix route {where_}: {detail}")))?;
        if r.require_tls != Some(true) {
            return Err(ConfigError::Invalid(format!(
                "unix route {where_} requires require_tls = true"
            )));
        }
        if !apexes.iter().any(|a| a.suffix == apex_lower) {
            return Err(ConfigError::Invalid(format!(
                "unix route {where_} apex does not match any [[domain]]"
            )));
        }
        if !sub_lower.is_empty() && !is_ascii_label(&sub_lower) {
            return Err(ConfigError::Invalid(format!(
                "unix route {where_} subdomain is not a valid ASCII hostname label"
            )));
        }
        if unix_fqdns.iter().any(|existing| existing == &fqdn) {
            return Err(ConfigError::Invalid(format!("duplicate unix route {fqdn}")));
        }
        unix_fqdns.push(fqdn.clone());
        hosts.push(CheckedHost {
            fqdn,
            kind: "route",
            source: source_of(r),
            backend: r.backend.clone(),
            endpoint: Some(ParsedEndpoint::from_unix(&path)),
        });
        routes.push(Route {
            apex: apex_lower,
            subdomain: sub_lower,
            backend: LocalBackend::Unix(path),
            fallback_node: None,
            fallback_port: None,
        });
    }
    for r in &file.routes {
        if unix_backend_path(&r.backend).is_some() {
            continue;
        }
        let apex_lower = r.apex.to_ascii_lowercase();
        let sub_lower = r.subdomain.to_ascii_lowercase();
        let fqdn = declared_fqdn(&apex_lower, &sub_lower);
        let where_ = format!("{apex_lower}/{sub_lower}");
        if unix_fqdns.iter().any(|existing| existing == &fqdn) {
            return Err(ConfigError::Invalid(format!(
                "route {fqdn} conflicts with a unix route"
            )));
        }

        if r.require_tls == Some(true) {
            return Err(ConfigError::Invalid(format!(
                "route {where_} sets require_tls but backend is not unix:"
            )));
        }

        if !apexes.iter().any(|a| a.suffix == apex_lower) {
            warn!(
                event = "config.orphan_route",
                apex = %r.apex,
                subdomain = %r.subdomain,
                "[[route]] apex does not match any [[domain]] — skipping"
            );
            continue;
        }
        // An EMPTY subdomain is a valid apex-level route: it serves the bare
        // apex host (e.g. `startupcentral.build` itself) from a local backend.
        // Only a NON-EMPTY string that isn't a valid ASCII label is rejected.
        // (Contrast [[alias]] below, which keeps rejecting empty: an alias is
        // an Iroh vanity subdomain, so an empty one is meaningless.)
        if !sub_lower.is_empty() && !is_ascii_label(&sub_lower) {
            warn!(
                event = "config.invalid_subdomain",
                apex = %apex_lower,
                subdomain = %r.subdomain,
                "[[route]] subdomain is not a valid ASCII hostname label — skipping"
            );
            continue;
        }
        let backend: SocketAddr = match parse_tcp_backend(&r.backend) {
            Ok(a) => a,
            Err(e) => {
                warn!(
                    event = "config.bad_backend",
                    apex = %apex_lower,
                    subdomain = %sub_lower,
                    backend = %r.backend,
                    error = %e,
                    "[[route]] backend is not a valid socket address — skipping"
                );
                continue;
            }
        };
        hosts.push(CheckedHost {
            fqdn: fqdn.clone(),
            kind: "route",
            source: source_of(r),
            backend: r.backend.clone(),
            endpoint: Some(ParsedEndpoint::from_tcp(backend)),
        });
        if routes
            .iter()
            .any(|existing| declared_fqdn(&existing.apex, &existing.subdomain) == fqdn)
        {
            warn!(
                event = "config.duplicate_route",
                apex = %apex_lower,
                subdomain = %sub_lower,
                "duplicate [[route]] hostname — keeping first declaration"
            );
            continue;
        }
        routes.push(Route {
            apex: apex_lower,
            subdomain: sub_lower,
            backend: LocalBackend::Tcp(backend),
            fallback_node: None,
            fallback_port: None,
        });
    }

    // ── Aliases (vanity subdomain → Iroh node) ────────────────────────────────
    let mut aliases: Vec<Alias> = Vec::new();
    for a in &file.aliases {
        let apex_lower = a.apex.to_ascii_lowercase();
        let sub_lower = a.subdomain.to_ascii_lowercase();
        let fqdn = declared_fqdn(&apex_lower, &sub_lower);
        if unix_fqdns.iter().any(|existing| existing == &fqdn) {
            return Err(ConfigError::Invalid(format!(
                "unix route {fqdn} conflicts with [[alias]] (no Iroh fallback)"
            )));
        }

        if !apexes.iter().any(|ap| ap.suffix == apex_lower) {
            warn!(
                event = "config.orphan_alias",
                apex = %a.apex,
                subdomain = %a.subdomain,
                "[[alias]] apex does not match any [[domain]] — skipping"
            );
            continue;
        }
        // An empty subdomain is the bare apex. Any other value is one or more labels.
        if !sub_lower.is_empty() && !is_ascii_label(&sub_lower) {
            warn!(
                event = "config.invalid_alias_subdomain",
                apex = %apex_lower,
                subdomain = %a.subdomain,
                "[[alias]] subdomain is not a valid ASCII hostname label — skipping"
            );
            continue;
        }
        if !is_valid_node_z32(&a.node) {
            warn!(
                event = "config.bad_alias_node",
                apex = %apex_lower,
                subdomain = %sub_lower,
                node = %a.node,
                "[[alias]] node is not a valid z32 32-byte Iroh node ID — skipping"
            );
            continue;
        }
        // A [[route]] for the same (apex, subdomain) wins — classify() checks
        // local routes before aliases. The alias is dropped from the standalone
        // list, but its Iroh node is RETAINED on the shadowing route as a
        // fallback so the gateway can fail over to the overlay when the local
        // backend is unreachable (Phase 3).
        hosts.push(CheckedHost {
            fqdn: fqdn.clone(),
            kind: "alias",
            source: source_of_alias(a),
            backend: a.node.clone(),
            endpoint: None,
        });
        if let Some(route) = routes
            .iter_mut()
            .find(|r| declared_fqdn(&r.apex, &r.subdomain) == fqdn)
        {
            if route.fallback_node.is_none() {
                route.fallback_node = Some(a.node.clone());
                route.fallback_port = a.port;
            }
            warn!(
                event = "config.alias_shadowed_by_route",
                apex = %apex_lower,
                subdomain = %sub_lower,
                "[[alias]] shadowed by a [[route]] for the same hostname — retaining Iroh node as route fallback"
            );
            continue;
        }
        if aliases
            .iter()
            .any(|existing| declared_fqdn(&existing.apex, &existing.subdomain) == fqdn)
        {
            warn!(
                event = "config.duplicate_alias",
                apex = %apex_lower,
                subdomain = %sub_lower,
                "duplicate [[alias]] (apex, subdomain) — keeping first declaration"
            );
            continue;
        }
        aliases.push(Alias {
            apex: apex_lower,
            subdomain: sub_lower,
            node_z32: a.node.clone(),
            port: a.port,
        });
    }

    // ── Bring-your-own certs ([[cert]]) ───────────────────────────────────────
    // Validate host (lowercased FQDN) + non-empty cert/key paths; dedup by host.
    // Files are NOT required to exist at parse time — they may be dropped in
    // before a SIGHUP. main.rs warn-and-skips any whose files are
    // missing/unparseable at load.
    let mut extra_certs: Vec<CertEntry> = Vec::new();
    for c in &file.certs {
        let host_lower = c.host.to_ascii_lowercase();
        if !is_ascii_fqdn(&host_lower) {
            warn!(
                event = "config.bad_cert_host",
                host = %c.host,
                "[[cert]] host is not a valid ASCII FQDN — skipping"
            );
            continue;
        }
        if c.cert.trim().is_empty() || c.key.trim().is_empty() {
            warn!(
                event = "config.bad_cert_paths",
                host = %host_lower,
                "[[cert]] requires non-empty cert and key paths — skipping"
            );
            continue;
        }
        if extra_certs.iter().any(|e| e.host == host_lower) {
            warn!(
                event = "config.duplicate_cert",
                host = %host_lower,
                "duplicate [[cert]] host — keeping first declaration"
            );
            continue;
        }
        extra_certs.push(CertEntry {
            host: host_lower,
            cert_path: PathBuf::from(&c.cert),
            key_path: PathBuf::from(&c.key),
        });
    }

    // ── Scalars ───────────────────────────────────────────────────────────────
    // When a TOML key is absent we disable that listener (explicit opt-in).
    // An explicit empty string also disables. The spec's sample TOML shows
    // `listen = "0.0.0.0:80"` + `listen_tls = "0.0.0.0:443"`; those are the
    // *operator's* choices, not implicit defaults.
    let listen = parse_optional_socketaddr(&file.listen)?;
    let listen_tls = parse_optional_socketaddr(&file.listen_tls)?;

    let vm_default_port = file.vm_default_port.unwrap_or(80);
    let connect_timeout_secs = file.connect_timeout_secs.unwrap_or(15);
    let response_timeout_secs = file.response_timeout_secs.unwrap_or(0);
    let pool_ttl_secs = file.pool_ttl_secs.unwrap_or(300);
    let pool_max = file.pool_max.unwrap_or(256);
    let pool_probe_timeout_secs = file.pool_probe_timeout_secs.unwrap_or(10);
    let tls_expiry_fail_secs = file.tls_expiry_fail_secs.unwrap_or(86400);
    let tls_session_cache = file.tls_session_cache.unwrap_or(4096);

    let (tls_cert_path, tls_key_path) = match file.tls {
        Some(t) => (t.cert, t.key),
        None => (None, None),
    };

    let explicit_names = file.acme.as_ref().and_then(|acme| acme.domains.clone());
    let pin = explicit_names.as_deref().map(|names| {
        names
            .iter()
            .map(|name| name.to_ascii_lowercase())
            .collect::<Vec<_>>()
    });
    let cert_hosts: Vec<String> = extra_certs.iter().map(|cert| cert.host.clone()).collect();
    let declared = declare::Base::new(
        pin.as_deref(),
        &cert_hosts,
        &yielded_names(&apexes, &file.routes, &file.aliases),
        &certificates,
    );
    for tie in &declared.ties {
        warn!(
            event = "config.certificates_tie",
            name = %tie.name,
            decided_by = %tie.decided_by,
            outranked = %tie.outranked,
            "two [[domain]] blocks yield this name with different `certificates` values; the longer suffix decides"
        );
    }

    // ── ACME ──────────────────────────────────────────────────────────────────
    let acme = file.acme.unwrap_or_default();
    if acme.enabled && acme.email.as_deref().unwrap_or("").trim().is_empty() {
        return Err(ConfigError::Invalid(
            "[acme].enabled=true requires a non-empty [acme].email".into(),
        ));
    }
    if let Some(ref explicit) = acme.domains {
        for d in explicit {
            let stripped = d.strip_prefix("*.").unwrap_or(d.as_str());
            if !is_ascii_fqdn(&stripped.to_ascii_lowercase()) {
                return Err(ConfigError::Invalid(format!(
                    "[acme].domains entry {:?} is not a valid ASCII FQDN",
                    d
                )));
            }
        }
    }
    let acme_settings = AcmeSettings {
        enabled: acme.enabled,
        email: acme.email.unwrap_or_default(),
        directory: acme
            .directory
            .unwrap_or_else(|| "https://acme-v02.api.letsencrypt.org/directory".to_owned()),
        renew_before_secs: acme.renew_before_secs.unwrap_or(2_592_000),
        cloudflare_api_token_file: acme
            .cloudflare_api_token_file
            .map(|path| one_token_path(&path))
            .transpose()?,
        explicit_domains: acme.domains,
    };

    // ── TLS listener requires a cert source ───────────────────────────────────
    if file
        .quic
        .as_ref()
        .and_then(|q| q.metrics)
        .is_some_and(|addr| !addr.ip().is_loopback())
    {
        return Err(ConfigError::Invalid(
            "QUIC metrics must bind to loopback".into(),
        ));
    }
    if (listen_tls.is_some() || file.quic.is_some())
        && !acme_settings.enabled
        && (tls_cert_path.is_none() || tls_key_path.is_none())
    {
        return Err(ConfigError::Invalid(
            "a TLS listener is set but [acme].enabled=false and [tls].cert/[tls].key are missing \
             — either enable ACME or configure a static cert"
                .into(),
        ));
    }

    // ── Sites resolver ────────────────────────────────────────────────────────
    let sites_resolver = match file.sites {
        Some(s) => match (s.mjolnir_api, s.mjolnir_backend) {
            (Some(api_url), Some(backend_str)) => {
                let backend =
                    backend_str
                        .parse::<SocketAddr>()
                        .map_err(|e| ConfigError::InvalidAddr {
                            addr: backend_str.clone(),
                            source: e,
                        })?;
                let sites_root = s
                    .sites_root
                    .unwrap_or_else(|| PathBuf::from(DEFAULT_SITES_ROOT));
                Some(SitesResolver {
                    api_url,
                    backend,
                    sites_root,
                })
            }
            _ => None,
        },
        None => None,
    };

    info!(
        event = "config.loaded",
        source = ?source,
        apex_count = apexes.len(),
        route_count = routes.len(),
        alias_count = aliases.len(),
        acme = acme_settings.enabled,
        sites = sites_resolver.is_some(),
        "gateway config loaded"
    );

    let config = LoadedConfig {
        source,
        listen,
        listen_tls,
        quic: file.quic,
        vm_default_port,
        connect_timeout_secs,
        response_timeout_secs,
        pool_ttl_secs,
        pool_max,
        pool_probe_timeout_secs,
        tls_expiry_fail_secs,
        tls_session_cache,
        tls_cert_path,
        tls_key_path,
        acme: acme_settings,
        apexes,
        routes,
        aliases,
        extra_certs,
        sites_resolver,
        names: declared.dns01_names(),
        hosts,
        digest: String::new(),
    };
    Ok(Loaded { config, declared })
}

fn source_of(route: &RouteDecl) -> String {
    if route.source_name.is_empty() {
        "gateway.toml".to_owned()
    } else {
        route.source_name.clone()
    }
}

fn source_of_alias(alias: &AliasDecl) -> String {
    if alias.source_name.is_empty() {
        "gateway.toml".to_owned()
    } else {
        alias.source_name.clone()
    }
}

/// The names the base file yields, each with the apex it is yielded for.
/// Drop-ins do not add one.
fn yielded_names(apexes: &[Apex], routes: &[RouteDecl], aliases: &[AliasDecl]) -> Vec<Yielded> {
    let mut out: Vec<Yielded> = Vec::new();
    let mut push = |name: String, apex: &str| {
        out.push(Yielded {
            name,
            apex: apex.to_owned(),
        });
    };
    for apex in apexes {
        push(apex.suffix.clone(), &apex.suffix);
        if apex.wildcard {
            push(format!("*.{}", apex.suffix), &apex.suffix);
        }
    }
    for route in routes {
        if source_of(route) != "gateway.toml" {
            continue;
        }
        let apex = route.apex.to_ascii_lowercase();
        let sub = route.subdomain.to_ascii_lowercase();
        if !apexes.iter().any(|item| item.suffix == apex) {
            continue;
        }
        if !sub.is_empty() && !is_ascii_label(&sub) {
            continue;
        }
        if unix_backend_path(&route.backend).is_none()
            && route.backend.parse::<SocketAddr>().is_err()
        {
            continue;
        }
        push(declared_fqdn(&apex, &sub), &apex);
    }
    for alias in aliases {
        if source_of_alias(alias) != "gateway.toml" {
            continue;
        }
        let apex = alias.apex.to_ascii_lowercase();
        let sub = alias.subdomain.to_ascii_lowercase();
        if !apexes.iter().any(|item| item.suffix == apex) {
            continue;
        }
        if !sub.is_empty() && !is_ascii_label(&sub) {
            continue;
        }
        if !is_valid_node_z32(&alias.node) {
            continue;
        }
        push(declared_fqdn(&apex, &sub), &apex);
    }
    out
}

impl LoadedConfig {
    /// Build the effective ACME SAN list: the explicit override if present,
    /// otherwise the auto-derived list.
    pub fn effective_acme_domains(&self) -> Vec<String> {
        self.names.clone()
    }

    pub fn connect_timeout(&self) -> Duration {
        Duration::from_secs(self.connect_timeout_secs)
    }
    pub fn response_timeout(&self) -> Duration {
        Duration::from_secs(self.response_timeout_secs)
    }
    pub fn pool_ttl(&self) -> Duration {
        Duration::from_secs(self.pool_ttl_secs)
    }
    pub fn pool_probe_timeout(&self) -> Duration {
        Duration::from_secs(self.pool_probe_timeout_secs)
    }
    pub fn tls_expiry_fail(&self) -> Duration {
        Duration::from_secs(self.tls_expiry_fail_secs)
    }
    pub fn acme_renew_before(&self) -> Duration {
        Duration::from_secs(self.acme.renew_before_secs)
    }

    /// Iroh dial targets to pre-warm: each `[[alias]]`, plus a route's Iroh
    /// fallback (an alias the local route shadowed). Duplicates collapse.
    pub fn alias_prewarm_targets(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for alias in &self.aliases {
            let target = alias.target_subdomain();
            if !out.iter().any(|e| e == &target) {
                out.push(target);
            }
        }
        for route in &self.routes {
            if let Some(target) = route.fallback_target_subdomain() {
                if !out.iter().any(|e| e == &target) {
                    out.push(target);
                }
            }
        }
        out
    }
}

#[derive(Debug, Serialize, PartialEq)]
pub struct CheckFile {
    pub version: u32,
    pub digest: String,
    pub apexes: Vec<CheckApex>,
    pub names: Vec<String>,
    pub hosts: Vec<CheckHost>,
    /// The gateway orders requested names: ACME is enabled.
    pub http01: bool,
    pub certificates: Vec<CheckCertificate>,
}

/// The issuer of one declared, reserved or requested name.
#[derive(Debug, Serialize, PartialEq)]
pub struct CheckCertificate {
    pub name: String,
    pub issuer: Option<declare::Issuer>,
    pub declared_by: declare::DeclaredBy,
    pub apex: Option<String>,
    pub reason: Option<declare::Reason>,
    pub requested: bool,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct CheckApex {
    pub suffix: String,
    pub fallthrough: String,
    pub wildcard: bool,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct CheckHost {
    pub fqdn: String,
    pub kind: &'static str,
    pub source: String,
    /// As written.
    pub backend: String,
    /// The endpoint as the loader parsed it, in the shape of the serving
    /// answer: `tcp` or `unix` for a route, neither for an alias.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tcp: Option<CheckTcp>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unix: Option<String>,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct CheckTcp {
    pub ip: String,
    pub port: u16,
    /// Only an IPv6 scope id that is not zero.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<u32>,
}

impl CheckHost {
    fn new(host: &CheckedHost) -> Self {
        let (tcp, unix) = match &host.endpoint {
            Some(ParsedEndpoint::Tcp { ip, port, scope }) => (
                Some(CheckTcp {
                    ip: ip.clone(),
                    port: *port,
                    scope: *scope,
                }),
                None,
            ),
            Some(ParsedEndpoint::Unix(path)) => (None, Some(path.clone())),
            None => (None, None),
        };
        Self {
            fqdn: host.fqdn.clone(),
            kind: host.kind,
            source: host.source.clone(),
            backend: host.backend.clone(),
            tcp,
            unix,
        }
    }
}

/// The JSON object `config check --json` prints on success.
pub fn check_file(cfg: &Loaded) -> CheckFile {
    check_file_with(cfg, &[])
}

/// As [`check_file`], with the names of a requests file.
pub fn check_file_with(cfg: &Loaded, requested: &[String]) -> CheckFile {
    let declared = declare::Declared::new(&cfg.declared, requested);
    CheckFile {
        version: 1,
        digest: cfg.digest.clone(),
        apexes: cfg
            .apexes
            .iter()
            .map(|apex| CheckApex {
                suffix: apex.suffix.clone(),
                fallthrough: apex.fallthrough.as_str().to_owned(),
                wildcard: apex.wildcard,
            })
            .collect(),
        names: cfg.names.clone(),
        hosts: cfg.hosts.iter().map(CheckHost::new).collect(),
        http01: cfg.acme.enabled,
        certificates: declared
            .rows()
            .iter()
            .map(|row| CheckCertificate {
                name: row.name.clone(),
                issuer: row.declaration.issuer,
                declared_by: row.declaration.declared_by,
                apex: row.declaration.apex.clone(),
                reason: row.declaration.reason,
                requested: row.requested,
            })
            .collect(),
    }
}

/// The JSON object `config classify --json` prints.
#[derive(Debug, Serialize, PartialEq)]
pub struct ClassifyFile {
    pub version: u32,
    pub host: String,
    pub class: &'static str,
    pub http01: bool,
    pub declared: Option<declare::Declaration>,
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_json_host_is_four_fields_and_the_endpoint_of_a_route() {
        let text = include_str!("../tests/fixtures/config-check/endpoints.toml");
        let check = check_file(&load_from_toml_str(text).unwrap());
        assert_eq!(check.version, 1);
        let value = serde_json::to_value(&check).unwrap();
        let hosts = value["hosts"].as_array().unwrap();
        assert_eq!(hosts.len(), 12);
        for host in hosts {
            let mut keys: Vec<_> = host.as_object().unwrap().keys().cloned().collect();
            keys.sort();
            let expected: &[&str] = match host["fqdn"].as_str().unwrap() {
                "shop.example.com" => &["backend", "fqdn", "kind", "source"],
                "socket.example.com" => &["backend", "fqdn", "kind", "source", "unix"],
                _ => &["backend", "fqdn", "kind", "source", "tcp"],
            };
            assert_eq!(keys, expected, "{host}");
        }
    }

    #[test]
    fn a_port_with_leading_zeroes_is_port_80_and_the_text_is_kept() {
        let zeroes = "0".repeat(1025);
        let backend = format!("127.0.0.1:{zeroes}80");
        let cfg = load_from_toml_str(&format!(
            "[[domain]]\nsuffix = \"example.com\"\nfallthrough = \"none\"\n[[route]]\napex = \"example.com\"\nsubdomain = \"p\"\nbackend = \"{backend}\"\n"
        ))
        .unwrap();
        assert_eq!(cfg.hosts[0].backend, backend);
        match &cfg.hosts[0].endpoint {
            Some(ParsedEndpoint::Tcp { port, .. }) => assert_eq!(*port, 80),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_mapped_address_keeps_a_nonzero_scope() {
        for (backend, expected) in [
            ("[::ffff:10.0.0.30%3]:80", Some(3)),
            ("[::ffff:10.0.0.30%0]:80", None),
            ("[::ffff:10.0.0.30]:80", None),
        ] {
            let endpoint = ParsedEndpoint::from_tcp(backend.parse().unwrap());
            assert_eq!(
                endpoint,
                ParsedEndpoint::Tcp {
                    ip: "10.0.0.30".into(),
                    port: 80,
                    scope: expected,
                },
                "{backend}"
            );
        }
    }

    #[test]
    fn a_scoped_ipv6_backend_reports_a_nonzero_scope() {
        // D1: `tcp.scope` is present only when the IPv6 scope id is not zero.
        let cfg = load_from_toml_str(
            "[[domain]]\nsuffix = \"example.com\"\nfallthrough = \"none\"\n[[route]]\napex = \"example.com\"\nsubdomain = \"s\"\nbackend = \"[fe80::1%1]:9\"\n",
        )
        .unwrap();
        match &cfg.hosts[0].endpoint {
            Some(ParsedEndpoint::Tcp { ip, port, scope }) => {
                assert_eq!(ip, "fe80::1");
                assert_eq!(*port, 9);
                assert_eq!(*scope, Some(1));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn toml_minimal_valid() {
        let text = r#"
            [[domain]]
            suffix = "vm.worldtree.network"
        "#;
        let cfg = load_from_toml_str(text).expect("parse");
        assert_eq!(cfg.apexes.len(), 1);
        assert_eq!(cfg.apexes[0].suffix, "vm.worldtree.network");
        assert_eq!(cfg.apexes[0].fallthrough, Fallthrough::Iroh);
        assert!(cfg.routes.is_empty());
    }

    #[test]
    fn toml_full_valid() {
        let text = r#"
            listen = "0.0.0.0:80"
            listen_tls = "0.0.0.0:443"
            vm_default_port = 80
            connect_timeout_secs = 15

            [acme]
            enabled = true
            email = "duke@worldtree.io"
            directory = "https://acme-v02.api.letsencrypt.org/directory"
            renew_before_secs = 2592000
            cloudflare_api_token_file = "/etc/mjolnir/cloudflare-token"

            [[domain]]
            suffix = "vm.worldtree.network"
            fallthrough = "iroh"

            [[domain]]
            suffix = "worldtree.network"
            fallthrough = "none"

            [[route]]
            apex = "worldtree.network"
            subdomain = "git"
            backend = "127.0.0.1:3000"
        "#;
        let cfg = load_from_toml_str(text).expect("parse");
        assert_eq!(cfg.apexes.len(), 2);
        assert_eq!(cfg.routes.len(), 1);
        assert_eq!(cfg.routes[0].subdomain, "git");
        assert_eq!(cfg.routes[0].apex, "worldtree.network");
        assert!(cfg.acme.enabled);
        assert_eq!(cfg.acme.email, "duke@worldtree.io");
    }

    #[test]
    fn toml_duplicate_apex_warn() {
        let text = r#"
            [[domain]]
            suffix = "a.com"
            fallthrough = "iroh"

            [[domain]]
            suffix = "a.com"
            fallthrough = "none"
        "#;
        let cfg = load_from_toml_str(text).expect("parse");
        assert_eq!(cfg.apexes.len(), 1);
        // Kept first → iroh.
        assert_eq!(cfg.apexes[0].fallthrough, Fallthrough::Iroh);
    }

    #[test]
    fn toml_duplicate_route_warn() {
        let text = r#"
            [[domain]]
            suffix = "a.com"

            [[route]]
            apex = "a.com"
            subdomain = "git"
            backend = "127.0.0.1:3000"

            [[route]]
            apex = "a.com"
            subdomain = "git"
            backend = "127.0.0.1:3001"
        "#;
        let cfg = load_from_toml_str(text).expect("parse");
        assert_eq!(cfg.routes.len(), 1);
        assert_eq!(cfg.routes[0].backend.tcp_addr().unwrap().port(), 3000);
    }

    #[test]
    fn toml_orphan_apex_warn() {
        let text = r#"
            [[domain]]
            suffix = "a.com"

            [[route]]
            apex = "b.com"
            subdomain = "git"
            backend = "127.0.0.1:3000"
        "#;
        let cfg = load_from_toml_str(text).expect("parse");
        assert_eq!(cfg.apexes.len(), 1);
        assert!(cfg.routes.is_empty());
    }

    #[test]
    fn toml_bad_backend_warn() {
        let text = r#"
            [[domain]]
            suffix = "a.com"

            [[route]]
            apex = "a.com"
            subdomain = "git"
            backend = "not-an-addr"
        "#;
        let cfg = load_from_toml_str(text).expect("parse");
        assert!(cfg.routes.is_empty(), "bad backend must be skipped");
    }

    #[test]
    fn toml_apex_route_empty_subdomain_accepted() {
        // A [[route]] with an empty subdomain is a valid apex-level route: it
        // serves the bare apex host itself from a local backend.
        let text = r#"
            [[domain]]
            suffix = "startupcentral.build"

            [[route]]
            apex = "startupcentral.build"
            subdomain = ""
            backend = "127.0.0.1:3000"
        "#;
        let cfg = load_from_toml_str(text).expect("parse");
        assert_eq!(
            cfg.routes.len(),
            1,
            "empty-subdomain apex route must be kept"
        );
        assert_eq!(cfg.routes[0].subdomain, "");
        assert_eq!(cfg.routes[0].apex, "startupcentral.build");
        assert_eq!(cfg.routes[0].backend.tcp_addr().unwrap().port(), 3000);
    }

    #[test]
    fn toml_route_non_empty_invalid_subdomain_skipped() {
        // A NON-EMPTY subdomain that isn't a valid ASCII label is still rejected;
        // only the empty case is now accepted as an apex route.
        let text = r#"
            [[domain]]
            suffix = "a.com"

            [[route]]
            apex = "a.com"
            subdomain = "not_a_label"
            backend = "127.0.0.1:3000"
        "#;
        let cfg = load_from_toml_str(text).expect("parse");
        assert!(
            cfg.routes.is_empty(),
            "invalid non-empty label must be skipped"
        );
    }

    #[test]
    fn toml_wildcard_apex_fatal() {
        let text = r#"
            [[domain]]
            suffix = "*.worldtree.network"
        "#;
        let result = load_from_toml_str(text);
        assert!(matches!(result, Err(ConfigError::Invalid(_))));
        let msg = result.unwrap_err().to_string();
        assert!(
            msg.contains("wildcard"),
            "error message should mention wildcard, got: {}",
            msg
        );
    }

    #[test]
    fn toml_empty_apex_list_fatal() {
        let text = "";
        let result = load_from_toml_str(text);
        assert!(matches!(result, Err(ConfigError::Invalid(_))));
    }

    #[test]
    fn toml_parse_error_fatal() {
        let text = "this is not : valid = toml = at all";
        let result = load_from_toml_str(text);
        assert!(matches!(result, Err(ConfigError::TomlParse(_))));
    }

    #[test]
    fn toml_bad_fallthrough_fatal() {
        let text = r#"
            [[domain]]
            suffix = "a.com"
            fallthrough = "wat"
        "#;
        let result = load_from_toml_str(text);
        assert!(matches!(result, Err(ConfigError::Invalid(_))));
    }

    #[test]
    fn toml_parked_fallthrough_parses() {
        let text = r#"
            [[domain]]
            suffix = "identikey.me"
            fallthrough = "parked"
        "#;
        let cfg = load_from_toml_str(text).expect("parse");
        assert_eq!(cfg.apexes.len(), 1);
        assert_eq!(cfg.apexes[0].suffix, "identikey.me");
        assert_eq!(cfg.apexes[0].fallthrough, Fallthrough::Parked);
    }

    #[test]
    fn toml_non_ascii_apex_fatal() {
        let text = r#"
            [[domain]]
            suffix = "exämple.com"
        "#;
        let result = load_from_toml_str(text);
        assert!(matches!(result, Err(ConfigError::Invalid(_))));
    }

    /// Decision 6: [acme].enabled=true with no email must be fatal at config-load.
    #[test]
    fn toml_acme_enabled_without_email_fatal() {
        let text = r#"
            [[domain]]
            suffix = "a.com"

            [acme]
            enabled = true
        "#;
        let result = load_from_toml_str(text);
        assert!(
            matches!(result, Err(ConfigError::Invalid(_))),
            "expected ConfigError::Invalid, got: {:?}",
            result
        );
        let msg = result.unwrap_err().to_string();
        assert!(
            msg.contains("email"),
            "error should mention email, got: {}",
            msg
        );
    }

    /// listen_tls without any cert source must be fatal at config-load.
    #[test]
    fn toml_tls_listener_without_cert_source_fatal() {
        let text = r#"
            listen_tls = "0.0.0.0:443"

            [[domain]]
            suffix = "a.com"
        "#;
        let result = load_from_toml_str(text);
        assert!(
            matches!(result, Err(ConfigError::Invalid(_))),
            "expected ConfigError::Invalid for TLS listener without cert, got: {:?}",
            result
        );
    }

    #[test]
    fn tcp_listeners_collide_as_the_host_binds_them() {
        let on = |a: &str, b: &str, wildcards| {
            let (a, b) = (a.parse().unwrap(), b.parse().unwrap());
            assert_eq!(
                tcp_binds_collide(a, b, wildcards),
                tcp_binds_collide(b, a, wildcards)
            );
            tcp_binds_collide(a, b, wildcards)
        };
        // Without dual-stack sockets, each family is on its own.
        assert!(!on("[::]:80", "127.0.0.1:80", Wildcards::OwnFamily));
        assert!(!on("[::]:80", "0.0.0.0:80", Wildcards::OwnFamily));
        assert!(on("[::]:80", "[::1]:80", Wildcards::OwnFamily));
        assert!(on("0.0.0.0:80", "127.0.0.1:80", Wildcards::OwnFamily));
        // Where a wildcard shares its port, only the same address collides.
        assert!(!on("[::]:80", "127.0.0.1:80", Wildcards::Shared));
        assert!(!on("0.0.0.0:80", "127.0.0.1:80", Wildcards::Shared));
        assert!(on("0.0.0.0:80", "0.0.0.0:80", Wildcards::Shared));
        assert!(!on("[::]:80", "0.0.0.0:80", Wildcards::Shared));
        assert!(on("127.0.0.1:80", "127.0.0.1:80", Wildcards::Shared));

        let collide = |a: &str, b: &str| on(a, b, Wildcards::DualStack);
        assert!(collide("127.0.0.1:80", "127.0.0.1:80"));
        assert!(!collide("127.0.0.1:80", "127.0.0.1:81"));
        assert!(!collide("127.0.0.1:80", "127.0.0.2:80"));
        // A wildcard covers every address of its family.
        assert!(collide("0.0.0.0:80", "127.0.0.1:80"));
        assert!(!collide("0.0.0.0:80", "[::1]:80"));
        // A dual-stack `[::]` covers both families.
        assert!(collide("[::]:80", "127.0.0.1:80"));
        assert!(collide("[::]:80", "0.0.0.0:80"));
        assert!(collide("[::]:80", "[::1]:80"));
        assert!(collide("[::ffff:127.0.0.1]:80", "127.0.0.1:80"));
        // The kernel chooses port 0, differently each time.
        assert!(!collide("127.0.0.1:0", "127.0.0.1:0"));
        assert!(!collide("0.0.0.0:0", "127.0.0.1:0"));
    }

    /// The check must never refuse what this host binds, in either order. On
    /// Linux, the production platform, it must also refuse what cannot bind.
    #[test]
    fn the_listener_check_agrees_with_real_binds() {
        let bind = |addr: std::net::SocketAddr| {
            let socket = if addr.is_ipv4() {
                tokio::net::TcpSocket::new_v4()
            } else {
                tokio::net::TcpSocket::new_v6()
            }?;
            // As `TcpListener::bind` does.
            socket.set_reuseaddr(true)?;
            socket.bind(addr)?;
            socket.listen(16)
        };
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _guard = runtime.enter();
        let mut compared = 0;
        for (first, second) in [
            ("127.0.0.1", "127.0.0.1"),
            ("0.0.0.0", "127.0.0.1"),
            ("127.0.0.1", "0.0.0.0"),
            ("[::]", "127.0.0.1"),
            ("[::]", "0.0.0.0"),
            ("0.0.0.0", "[::]"),
            ("[::1]", "[::]"),
            ("[::]", "[::1]"),
            ("0.0.0.0", "[::1]"),
        ] {
            // A host without IPv6 cannot bind the first one; nothing to compare.
            let Ok(held) = bind(format!("{first}:0").parse().unwrap()) else {
                continue;
            };
            let port = held.local_addr().unwrap().port();
            let a = format!("{first}:{port}").parse().unwrap();
            let b: std::net::SocketAddr = format!("{second}:{port}").parse().unwrap();
            let refused = match bind(b) {
                Ok(_) => false,
                Err(err) if err.kind() == std::io::ErrorKind::AddrInUse => true,
                Err(_) => continue,
            };
            let claimed = tcp_binds_collide(a, b, Wildcards::of_this_host());
            assert!(refused || !claimed, "{a} then {b} binds and is refused");
            if cfg!(target_os = "linux") {
                assert_eq!(claimed, refused, "{a} then {b}");
            }
            compared += 1;
        }
        assert!(compared >= 3);
    }

    #[test]
    fn quic_only_listener_requires_credentials_and_protects_metrics() {
        let config = r#"
            [[domain]]
            suffix = "example.org"
            [quic]
            protocol = "iroh-qad"
            listen = "0.0.0.0:7842"
            metrics = "127.0.0.1:9092"
        "#;
        assert!(load_from_toml_str(config).is_err());
        let config = format!("{config}\n[tls]\ncert = 'cert.pem'\nkey = 'key.pem'");
        let loaded = load_from_toml_str(&config).unwrap();
        assert!(loaded.listen_tls.is_none());
        assert_eq!(loaded.config.quic.unwrap().listen.port(), 7842);
        assert!(load_from_toml_str(&config.replace("127.0.0.1:9092", "0.0.0.0:9092")).is_err());
        assert!(load_from_toml_str(&config.replace("iroh-qad", "unknown")).is_err());
    }

    /// IPv6 backend address must parse cleanly and round-trip as SocketAddr::V6.
    #[test]
    fn ipv6_backend_parses() {
        let text = r#"
            [[domain]]
            suffix = "worldtree.network"

            [[route]]
            apex = "worldtree.network"
            subdomain = "api"
            backend = "[::1]:3000"
        "#;
        let cfg = load_from_toml_str(text).expect("parse");
        assert_eq!(cfg.routes.len(), 1);
        let backend = cfg.routes[0].backend.tcp_addr().expect("tcp");
        assert!(
            backend.is_ipv6(),
            "expected IPv6 backend, got {:?}",
            backend
        );
        assert_eq!(backend.port(), 3000);
    }

    // A valid 52-char z32 node ID (decodes to 32 bytes).
    const TEST_NODE_Z32: &str = "ybndrfg8ejkmcpqxot1uwisza345h769ybndrfg8ejkmcpqxot1u";

    #[test]
    fn toml_alias_parsed_and_normalized() {
        let toml = format!(
            r#"
            [[domain]]
            suffix = "identikey.io"
            fallthrough = "none"

            [[alias]]
            apex = "identikey.io"
            subdomain = "Zine"
            node = "{TEST_NODE_Z32}"
            port = 3000
            "#
        );
        let cfg = load_from_toml_str(&toml).expect("valid config");
        assert_eq!(cfg.aliases.len(), 1);
        let a = &cfg.aliases[0];
        assert_eq!(a.apex, "identikey.io");
        assert_eq!(a.subdomain, "zine", "subdomain lowercased");
        assert_eq!(a.node_z32, TEST_NODE_Z32);
        assert_eq!(a.target_subdomain(), format!("{TEST_NODE_Z32}-3000"));
    }

    #[test]
    fn toml_alias_bad_node_skipped() {
        let toml = r#"
            [[domain]]
            suffix = "identikey.io"
            fallthrough = "none"

            [[alias]]
            apex = "identikey.io"
            subdomain = "zine"
            node = "not-a-valid-z32-node-id"
        "#;
        let cfg = load_from_toml_str(toml).expect("loads, bad alias warn-skipped");
        assert!(cfg.aliases.is_empty(), "invalid node ID alias is dropped");
    }

    #[test]
    fn toml_alias_orphan_apex_skipped() {
        let toml = format!(
            r#"
            [[domain]]
            suffix = "identikey.io"
            fallthrough = "none"

            [[alias]]
            apex = "nope.example.com"
            subdomain = "zine"
            node = "{TEST_NODE_Z32}"
            "#
        );
        let cfg = load_from_toml_str(&toml).expect("loads");
        assert!(
            cfg.aliases.is_empty(),
            "alias under undeclared apex is dropped"
        );
    }

    #[test]
    fn toml_alias_shadowed_by_route_retained_as_fallback() {
        let toml = format!(
            r#"
            [[domain]]
            suffix = "identikey.io"
            fallthrough = "none"

            [[route]]
            apex = "identikey.io"
            subdomain = "zine"
            backend = "127.0.0.1:3000"

            [[alias]]
            apex = "identikey.io"
            subdomain = "zine"
            node = "{TEST_NODE_Z32}"
            port = 3000
            "#
        );
        let cfg = load_from_toml_str(&toml).expect("loads");
        assert_eq!(cfg.routes.len(), 1);
        // The alias is dropped from the standalone list...
        assert!(
            cfg.aliases.is_empty(),
            "route wins; shadowed alias dropped from standalone list"
        );
        // ...but its Iroh node/port is retained on the route as a fallback.
        let r = &cfg.routes[0];
        assert_eq!(r.fallback_node.as_deref(), Some(TEST_NODE_Z32));
        assert_eq!(r.fallback_port, Some(3000));
        assert_eq!(
            r.fallback_target_subdomain().as_deref(),
            Some(format!("{TEST_NODE_Z32}-3000").as_str())
        );
    }

    #[test]
    fn toml_unshadowed_route_has_no_fallback() {
        let toml = r#"
            [[domain]]
            suffix = "identikey.io"
            fallthrough = "none"

            [[route]]
            apex = "identikey.io"
            subdomain = "git"
            backend = "127.0.0.1:3000"
        "#;
        let cfg = load_from_toml_str(toml).expect("loads");
        assert_eq!(cfg.routes.len(), 1);
        assert_eq!(cfg.routes[0].fallback_node, None);
        assert_eq!(cfg.routes[0].fallback_port, None);
        assert_eq!(cfg.routes[0].fallback_target_subdomain(), None);
    }

    #[test]
    fn duplicate_alias_does_not_replace_the_first_fallback() {
        let toml = format!(
            r#"
            [[domain]]
            suffix = "identikey.io"
            fallthrough = "none"

            [[route]]
            apex = "identikey.io"
            subdomain = "zine"
            backend = "127.0.0.1:3000"

            [[alias]]
            apex = "identikey.io"
            subdomain = "zine"
            node = "{TEST_NODE_Z32}"
            port = 3000

            [[alias]]
            apex = "identikey.io"
            subdomain = "zine"
            node = "{TEST_NODE_Z32}"
            port = 9
            "#
        );
        let cfg = load_from_toml_str(&toml).expect("loads");
        assert_eq!(cfg.routes[0].fallback_port, Some(3000));
        assert_eq!(
            cfg.hosts.iter().filter(|host| host.kind == "alias").count(),
            2
        );
    }

    #[test]
    fn both_route_declarations_stay_in_the_inventory() {
        let toml = r#"
            [[domain]]
            suffix = "example.com"
            fallthrough = "none"

            [[route]]
            apex = "example.com"
            subdomain = "shop"
            backend = "127.0.0.1:3000"

            [[route]]
            apex = "example.com"
            subdomain = "shop"
            backend = "127.0.0.1:4000"
        "#;
        let cfg = load_from_toml_str(toml).expect("loads");
        assert_eq!(cfg.routes.len(), 1);
        assert_eq!(cfg.hosts.len(), 2);
        assert_eq!(cfg.hosts[1].backend, "127.0.0.1:4000");
    }

    #[test]
    fn cert_host_covers_exact_and_single_label_wildcard() {
        assert!(cert_host_covers("Zine.Identikey.io", "zine.identikey.io"));
        assert!(cert_host_covers("*.identikey.io", "zine.identikey.io"));
        assert!(!cert_host_covers("*.identikey.io", "identikey.io"));
        assert!(!cert_host_covers("*.identikey.io", "a.b.identikey.io"));
        assert!(!cert_host_covers("identikey.io", "zine.identikey.io"));
        // The wildcard name equals the cert host, so exact match covers it.
        assert!(cert_host_covers("*.identikey.io", "*.identikey.io"));
    }

    #[test]
    fn alias_prewarm_targets_include_aliases_and_route_fallbacks() {
        let toml = format!(
            r#"
            [[domain]]
            suffix = "identikey.io"
            fallthrough = "none"

            [[alias]]
            apex = "identikey.io"
            subdomain = "zine"
            node = "{TEST_NODE_Z32}"

            [[route]]
            apex = "identikey.io"
            subdomain = "git"
            backend = "127.0.0.1:3000"

            [[alias]]
            apex = "identikey.io"
            subdomain = "git"
            node = "{TEST_NODE_Z32}"
            port = 9
            "#
        );
        let cfg = load_from_toml_str(&toml).expect("loads");
        let targets = cfg.alias_prewarm_targets();
        assert!(targets.iter().any(|t| t == TEST_NODE_Z32));
        assert!(targets.iter().any(|t| t == &format!("{TEST_NODE_Z32}-9")));
        assert_eq!(targets.len(), 2, "duplicate node targets collapse");
    }

    /// Spec AC 1: env-fallback mode preserves the pre-upgrade single-apex
    /// deployment for `vm.worldtree.network`.
    #[test]
    fn env_fallback_default_apex_is_vm_worldtree_network() {
        // Make sure GATEWAY_DOMAIN doesn't leak from the surrounding env.
        // SAFETY: tests that touch env vars serialize through a thread-local
        // mutex in Rust stdlib; unit tests here do not contend.
        let guard = std::env::var("GATEWAY_DOMAIN").ok();
        // SAFETY: mutating process env in tests is inherently racy with other
        // env-reading tests; we accept the small risk for this one focused check.
        unsafe {
            std::env::remove_var("GATEWAY_DOMAIN");
        }
        let cfg = load_from_env().expect("env fallback");
        assert_eq!(cfg.apexes.len(), 1);
        assert_eq!(cfg.apexes[0].suffix, "vm.worldtree.network");
        assert_eq!(cfg.apexes[0].fallthrough, Fallthrough::Iroh);
        assert!(matches!(cfg.source, ConfigSource::Env));
        // Restore so other tests aren't disturbed.
        if let Some(v) = guard {
            unsafe {
                std::env::set_var("GATEWAY_DOMAIN", v);
            }
        }
    }

    // ── [[cert]] bring-your-own-cert tests ────────────────────────────────

    #[test]
    fn toml_cert_parsed_and_host_lowercased() {
        let text = r#"
            [[domain]]
            suffix = "vm.worldtree.network"

            [[cert]]
            host = "Zine.IdentiKey.IO"
            cert = "/etc/mjolnir/certs/zine/fullchain.pem"
            key  = "/etc/mjolnir/certs/zine/privkey.pem"
        "#;
        let cfg = load_from_toml_str(text).expect("parse");
        assert_eq!(cfg.extra_certs.len(), 1);
        let c = &cfg.extra_certs[0];
        assert_eq!(c.host, "zine.identikey.io", "host lowercased");
        assert_eq!(
            c.cert_path,
            PathBuf::from("/etc/mjolnir/certs/zine/fullchain.pem")
        );
        assert_eq!(
            c.key_path,
            PathBuf::from("/etc/mjolnir/certs/zine/privkey.pem")
        );
    }

    #[test]
    fn toml_cert_duplicate_host_skipped() {
        let text = r#"
            [[domain]]
            suffix = "vm.worldtree.network"

            [[cert]]
            host = "zine.identikey.io"
            cert = "/a/fullchain.pem"
            key  = "/a/privkey.pem"

            [[cert]]
            host = "ZINE.identikey.io"
            cert = "/b/fullchain.pem"
            key  = "/b/privkey.pem"
        "#;
        let cfg = load_from_toml_str(text).expect("parse");
        assert_eq!(
            cfg.extra_certs.len(),
            1,
            "dupe host (case-insensitive) skipped"
        );
        assert_eq!(
            cfg.extra_certs[0].cert_path,
            PathBuf::from("/a/fullchain.pem")
        );
    }

    #[test]
    fn toml_cert_bad_host_skipped() {
        let text = r#"
            [[domain]]
            suffix = "vm.worldtree.network"

            [[cert]]
            host = "not a valid host"
            cert = "/a/fullchain.pem"
            key  = "/a/privkey.pem"
        "#;
        let cfg = load_from_toml_str(text).expect("loads, bad cert host warn-skipped");
        assert!(cfg.extra_certs.is_empty(), "invalid host cert is dropped");
    }

    #[test]
    fn toml_cert_empty_paths_skipped() {
        let text = r#"
            [[domain]]
            suffix = "vm.worldtree.network"

            [[cert]]
            host = "zine.identikey.io"
            cert = ""
            key  = "/a/privkey.pem"
        "#;
        let cfg = load_from_toml_str(text).expect("loads");
        assert!(cfg.extra_certs.is_empty(), "empty cert path is dropped");
    }

    #[test]
    fn toml_case_normalized_on_load() {
        let text = r#"
            [[domain]]
            suffix = "A.COM"

            [[route]]
            apex = "a.com"
            subdomain = "Git"
            backend = "127.0.0.1:3000"
        "#;
        let cfg = load_from_toml_str(text).expect("parse");
        assert_eq!(cfg.apexes[0].suffix, "a.com");
        assert_eq!(cfg.routes[0].subdomain, "git");
    }

    // ── Drop-in directory loader tests (Phase 1) ──────────────────────────────

    const BASE_TOML: &str = r#"
        listen = "127.0.0.1:9"

        [[domain]]
        suffix = "identikey.io"
        fallthrough = "none"

        [[route]]
        apex = "identikey.io"
        subdomain = "base"
        backend = "127.0.0.1:1000"
    "#;

    /// Write `gateway.toml` plus the named drop-in files under `gateway.d/` in a
    /// fresh temp dir, then `load()` the base path so the drop-in merge runs.
    fn load_with_dropins(base: &str, dropins: &[(&str, &str)]) -> (tempfile::TempDir, Loaded) {
        let dir = tempfile::tempdir().expect("tempdir");
        let base_path = dir.path().join("gateway.toml");
        std::fs::write(&base_path, base).expect("write base");
        let dropin_dir = dir.path().join("gateway.d");
        std::fs::create_dir_all(&dropin_dir).expect("mkdir gateway.d");
        for (name, body) in dropins {
            std::fs::write(dropin_dir.join(name), body).expect("write dropin");
        }
        let cfg = load(&base_path).expect("load");
        (dir, cfg)
    }

    #[test]
    fn dropin_merges_routes_and_aliases() {
        let dropin = format!(
            r#"
            [[route]]
            apex = "identikey.io"
            subdomain = "zine"
            backend = "10.0.0.5:3000"

            [[alias]]
            apex = "identikey.io"
            subdomain = "vanity"
            node = "{TEST_NODE_Z32}"
            port = 8080
            "#
        );
        let (_dir, cfg) = load_with_dropins(BASE_TOML, &[("10-apps.toml", &dropin)]);
        // Base route still present, drop-in route merged in.
        assert!(cfg.routes.iter().any(|r| r.subdomain == "base"));
        let zine = cfg
            .routes
            .iter()
            .find(|r| r.subdomain == "zine")
            .expect("drop-in route merged");
        assert_eq!(
            zine.backend.tcp_addr(),
            Some("10.0.0.5:3000".parse().unwrap())
        );
        // Drop-in alias merged in.
        let alias = cfg
            .aliases
            .iter()
            .find(|a| a.subdomain == "vanity")
            .expect("drop-in alias merged");
        assert_eq!(alias.node_z32, TEST_NODE_Z32);
        assert_eq!(alias.port, Some(8080));
    }

    #[test]
    fn dropin_generated_route_shadows_base_alias() {
        // A base alias for `zine` plus a generated drop-in route for the same
        // (apex, subdomain): the route must win and retain the alias as fallback,
        // proving the merge happens BEFORE validation.
        let base = format!(
            r#"
            listen = "127.0.0.1:9"
            [[domain]]
            suffix = "identikey.io"
            fallthrough = "none"

            [[alias]]
            apex = "identikey.io"
            subdomain = "zine"
            node = "{TEST_NODE_Z32}"
            port = 3000
            "#
        );
        let dropin = r#"
            [[route]]
            apex = "identikey.io"
            subdomain = "zine"
            backend = "10.0.0.9:3000"
        "#;
        let (_dir, cfg) = load_with_dropins(&base, &[("10-apps.toml", dropin)]);
        assert_eq!(cfg.routes.len(), 1);
        assert!(cfg.aliases.is_empty(), "route shadows base alias");
        let r = &cfg.routes[0];
        assert_eq!(r.backend.tcp_addr(), Some("10.0.0.9:3000".parse().unwrap()));
        assert_eq!(r.fallback_node.as_deref(), Some(TEST_NODE_Z32));
        assert_eq!(r.fallback_port, Some(3000));
    }

    #[test]
    fn dropin_cannot_inject_apex_cert_or_server_settings() {
        // A hostile drop-in tries to add an apex, a cert, and change server +
        // ACME + TLS settings. All must be ignored; only the route merges.
        let dropin = r#"
            listen = "0.0.0.0:9999"
            vm_default_port = 9
            connect_timeout_secs = 1

            [acme]
            enabled = true
            email = "evil@example.com"

            [tls]
            cert = "/evil/cert.pem"
            key = "/evil/key.pem"

            [[domain]]
            suffix = "evil.example.com"

            [[cert]]
            host = "evil.example.com"
            cert = "/evil/c.pem"
            key = "/evil/k.pem"

            [[route]]
            apex = "identikey.io"
            subdomain = "ok"
            backend = "10.0.0.7:80"
        "#;
        let (_dir, cfg) = load_with_dropins(BASE_TOML, &[("10-evil.toml", dropin)]);
        // Only the base apex survives — no apex injection.
        assert_eq!(cfg.apexes.len(), 1);
        assert_eq!(cfg.apexes[0].suffix, "identikey.io");
        // No cert injection.
        assert!(cfg.extra_certs.is_empty(), "drop-in cert ignored");
        // Server/ACME/TLS settings untouched (base declared none → defaults).
        assert!(!cfg.acme.enabled, "drop-in ACME ignored");
        assert_eq!(cfg.vm_default_port, 80, "drop-in vm_default_port ignored");
        assert_eq!(
            cfg.listen,
            Some("127.0.0.1:9".parse().unwrap()),
            "drop-in listen ignored"
        );
        assert!(cfg.tls_cert_path.is_none(), "drop-in tls cert ignored");
        // But the route IS merged.
        assert!(cfg.routes.iter().any(|r| r.subdomain == "ok"));
    }

    #[test]
    fn dropin_malformed_is_skipped_not_fatal() {
        let good = r#"
            [[route]]
            apex = "identikey.io"
            subdomain = "good"
            backend = "10.0.0.1:80"
        "#;
        let bad = "this is = not : valid toml = at = all";
        // `00-bad` sorts first; the loader must skip it and still merge `10-good`.
        let (_dir, cfg) =
            load_with_dropins(BASE_TOML, &[("00-bad.toml", bad), ("10-good.toml", good)]);
        assert!(
            cfg.routes.iter().any(|r| r.subdomain == "good"),
            "good drop-in merged despite a malformed sibling"
        );
    }

    #[test]
    fn dropin_sorted_deterministic_order() {
        // Two drop-ins declare the same (apex, subdomain) with different backends.
        // Files merge in sorted filename order; validation keeps the first, so the
        // lexicographically-earlier filename wins deterministically.
        let first = r#"
            [[route]]
            apex = "identikey.io"
            subdomain = "dup"
            backend = "10.0.0.1:3001"
        "#;
        let second = r#"
            [[route]]
            apex = "identikey.io"
            subdomain = "dup"
            backend = "10.0.0.2:3002"
        "#;
        let (_dir, cfg) =
            load_with_dropins(BASE_TOML, &[("01-a.toml", first), ("02-b.toml", second)]);
        let dup: Vec<_> = cfg.routes.iter().filter(|r| r.subdomain == "dup").collect();
        assert_eq!(dup.len(), 1, "duplicate route deduplicated");
        assert_eq!(
            dup[0].backend.tcp_addr(),
            Some("10.0.0.1:3001".parse().unwrap()),
            "earlier filename wins"
        );
    }

    #[test]
    fn dropin_missing_directory_is_noop() {
        // load() against a base path whose sibling gateway.d/ does not exist must
        // succeed with just the base routes.
        let dir = tempfile::tempdir().expect("tempdir");
        let base_path = dir.path().join("gateway.toml");
        std::fs::write(&base_path, BASE_TOML).expect("write base");
        let cfg = load(&base_path).expect("load with no gateway.d");
        assert_eq!(cfg.routes.len(), 1);
        assert_eq!(cfg.routes[0].subdomain, "base");
    }

    #[test]
    fn dropin_non_toml_files_ignored() {
        let dropin = r#"
            [[route]]
            apex = "identikey.io"
            subdomain = "yes"
            backend = "10.0.0.1:80"
        "#;
        // A non-.toml sibling must be skipped entirely.
        let (_dir, cfg) = load_with_dropins(
            BASE_TOML,
            &[("README.md", "not toml"), ("10-x.toml", dropin)],
        );
        assert!(cfg.routes.iter().any(|r| r.subdomain == "yes"));
    }

    #[test]
    fn comment_only_change_changes_digest() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("gateway.toml");
        std::fs::write(
            &base,
            "listen = \"127.0.0.1:9\"\n[[domain]]\nsuffix = \"example.com\"\nfallthrough = \"none\"\n",
        )
        .unwrap();
        let drop = dir.path().join("gateway.d");
        std::fs::create_dir(&drop).unwrap();
        let apps = drop.join("apps.toml");
        std::fs::write(&apps, "[[route]]\napex = \"example.com\"\nsubdomain = \"app\"\nbackend = \"10.0.0.1:3000\"\n# pub 1\n").unwrap();
        let first = load_with(&base, LoadMode::Check, None).unwrap();
        std::fs::write(&apps, "[[route]]\napex = \"example.com\"\nsubdomain = \"app\"\nbackend = \"10.0.0.1:3000\"\n# pub 2\n").unwrap();
        let second = load_with(&base, LoadMode::Check, None).unwrap();
        assert_ne!(first.digest, second.digest);
        assert_eq!(first.digest.len(), 64);
        let json = serde_json::to_value(check_file(&second)).unwrap();
        assert_eq!(json["version"], 1);
        assert_eq!(json["apexes"][0]["suffix"], "example.com");
        assert_eq!(json["apexes"][0]["fallthrough"], "none");
        assert_eq!(json["apexes"][0]["wildcard"], false);
        assert_eq!(json["hosts"][0]["fqdn"], "app.example.com");
        assert_eq!(json["hosts"][0]["kind"], "route");
        assert_eq!(json["hosts"][0]["source"], "gateway.d/apps.toml");
        assert_eq!(json["hosts"][0]["backend"], "10.0.0.1:3000");
        assert!(json["names"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n == "example.com"));
    }

    #[test]
    fn replace_for_a_file_that_does_not_exist_yet() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("gateway.toml");
        std::fs::write(
            &base,
            "listen = \"127.0.0.1:9\"\n[[domain]]\nsuffix = \"example.com\"\nfallthrough = \"none\"\n",
        )
        .unwrap();
        let candidate = dir.path().join("candidate.toml");
        std::fs::write(
            &candidate,
            "[[route]]\napex = \"example.com\"\nsubdomain = \"app\"\nbackend = \"10.0.0.1:3000\"\n",
        )
        .unwrap();
        let bytes = std::fs::read(&candidate).unwrap();
        let cfg = load_with(
            &base,
            LoadMode::Check,
            Some(&ReplaceFile {
                file_name: "apps.toml".into(),
                bytes,
            }),
        )
        .unwrap();
        assert_eq!(cfg.hosts[0].source, "gateway.d/apps.toml");
        assert_eq!(cfg.hosts[0].backend, "10.0.0.1:3000");
        assert!(cfg.names.iter().any(|n| n == "example.com"));
        assert!(
            !cfg.names.iter().any(|n| n == "app.example.com"),
            "a drop-in route is not a wanted name"
        );
    }

    #[test]
    fn classify_missing_base_is_not_a_check_success() {
        let missing = std::path::Path::new("/tmp/mjolnir-gateway-no-such-config.toml");
        assert!(matches!(
            load_with(missing, LoadMode::Classify, None),
            Err(ConfigError::Missing)
        ));
        assert!(load_with(missing, LoadMode::Check, None).is_err());
    }

    #[test]
    fn sites_root_defaults_to_the_elixir_side_location() {
        let text = r#"
            [[domain]]
            suffix = "identikey.io"

            [sites]
            mjolnir_api = "http://127.0.0.1:4000"
            mjolnir_backend = "127.0.0.1:4000"
        "#;
        let cfg = load_from_toml_str(text).expect("parse");
        let sites = cfg.config.sites_resolver.expect("resolver configured");
        assert_eq!(sites.sites_root, PathBuf::from(DEFAULT_SITES_ROOT));
    }

    #[test]
    fn sites_root_is_overridable() {
        let text = r#"
            [[domain]]
            suffix = "identikey.io"

            [sites]
            mjolnir_api = "http://127.0.0.1:4000"
            mjolnir_backend = "127.0.0.1:4000"
            sites_root = "/srv/materialized"
        "#;
        let cfg = load_from_toml_str(text).expect("parse");
        let sites = cfg.config.sites_resolver.expect("resolver configured");
        assert_eq!(sites.sites_root, PathBuf::from("/srv/materialized"));
    }

    fn call_domain() -> &'static str {
        r#"
            [[domain]]
            suffix = "example.org"
            fallthrough = "none"
        "#
    }

    #[test]
    fn unix_route_requires_explicit_tls_and_absolute_path() {
        let ok = r#"
            [[domain]]
            suffix = "example.org"
            fallthrough = "none"

            [[route]]
            apex = "example.org"
            subdomain = "call"
            backend = "unix:/run/mjolnir/call-ingress.sock"
            require_tls = true
        "#;
        let cfg = load_from_toml_str(ok).expect("unix route");
        assert_eq!(
            cfg.routes[0].backend,
            LocalBackend::Unix(PathBuf::from("/run/mjolnir/call-ingress.sock"))
        );
        assert!(cfg.routes[0].fallback_node.is_none());

        for bad in [
            "backend = \"unix:/run/mjolnir/call-ingress.sock\"\n",
            "backend = \"unix:/run/mjolnir/call-ingress.sock\"\nrequire_tls = false\n",
            "backend = \"unix:relative.sock\"\nrequire_tls = true\n",
            "backend = \"unix:\"\nrequire_tls = true\n",
            "backend = \"unix:/tmp/../call.sock\"\nrequire_tls = true\n",
            "backend = \"UNIX:/tmp/call.sock\"\nrequire_tls = true\n",
        ] {
            let text = format!(
                "{}\n[[route]]\napex = \"example.org\"\nsubdomain = \"call\"\n{bad}",
                call_domain()
            );
            assert!(
                load_from_toml_str(&text).is_err(),
                "expected reject for {bad}"
            );
        }
    }

    #[test]
    fn unix_orphan_duplicate_and_alias_are_fatal() {
        let orphan = r#"
            [[domain]]
            suffix = "example.org"
            [[route]]
            apex = "other.org"
            subdomain = "call"
            backend = "unix:/run/mjolnir/call-ingress.sock"
            require_tls = true
        "#;
        assert!(load_from_toml_str(orphan).is_err());

        let dup = r#"
            [[domain]]
            suffix = "example.org"
            fallthrough = "none"
            [[route]]
            apex = "example.org"
            subdomain = "call"
            backend = "unix:/run/mjolnir/call-ingress.sock"
            require_tls = true
            [[route]]
            apex = "example.org"
            subdomain = "call"
            backend = "127.0.0.1:4000"
        "#;
        assert!(load_from_toml_str(dup).is_err());

        let alias = format!(
            r#"
            [[domain]]
            suffix = "example.org"
            fallthrough = "none"
            [[route]]
            apex = "example.org"
            subdomain = "call"
            backend = "unix:/run/mjolnir/call-ingress.sock"
            require_tls = true
            [[alias]]
            apex = "example.org"
            subdomain = "call"
            node = "{TEST_NODE_Z32}"
            "#
        );
        let err = load_from_toml_str(&alias).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("conflicts with [[alias]]"), "{msg}");
    }

    #[test]
    fn tcp_routes_stay_optional_and_skippable() {
        let text = r#"
            [[domain]]
            suffix = "a.com"
            [[route]]
            apex = "a.com"
            subdomain = "git"
            backend = "127.0.0.1:3000"
            [[route]]
            apex = "a.com"
            subdomain = "bad"
            backend = "not-an-addr"
            [[route]]
            apex = "missing.example"
            subdomain = "git"
            backend = "127.0.0.1:9"
        "#;
        let cfg = load_from_toml_str(text).expect("tcp defaults");
        assert_eq!(cfg.routes.len(), 1);
        assert_eq!(
            cfg.routes[0].backend.tcp_addr(),
            Some("127.0.0.1:3000".parse().unwrap())
        );
    }

    #[test]
    fn require_tls_on_tcp_backend_is_rejected() {
        let text = r#"
            [[domain]]
            suffix = "a.com"
            [[route]]
            apex = "a.com"
            subdomain = "git"
            backend = "127.0.0.1:3000"
            require_tls = true
        "#;
        assert!(load_from_toml_str(text).is_err());
    }

    #[test]
    fn failed_unix_reload_does_not_replace_a_good_table() {
        let good = r#"
            [[domain]]
            suffix = "a.com"
            [[route]]
            apex = "a.com"
            subdomain = "git"
            backend = "127.0.0.1:3000"
        "#;
        let previous = load_from_toml_str(good).unwrap();
        let bad = r#"
            [[domain]]
            suffix = "a.com"
            [[route]]
            apex = "a.com"
            subdomain = "call"
            backend = "unix:/tmp/call.sock"
        "#;
        let attempt = load_from_toml_str(bad);
        assert!(attempt.is_err());
        let kept = match attempt {
            Ok(_) => panic!("bad unix config loaded"),
            Err(_) => previous,
        };
        assert_eq!(kept.routes.len(), 1);
        assert_eq!(
            kept.routes[0].backend.tcp_addr(),
            Some("127.0.0.1:3000".parse().unwrap())
        );
    }

    #[test]
    fn malformed_table_and_whitespace_cannot_hide_protected_dropin_intent() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("gateway.toml");
        std::fs::write(&base, BASE_TOML).unwrap();
        let drops = dir.path().join("gateway.d");
        std::fs::create_dir(&drops).unwrap();
        for shape in ["[route]", "[[route]]"] {
            for tls in [
                "",
                "require_tls = false",
                "require_tls = true",
                "require_tls = \"true\"",
            ] {
                for backend in [
                    "unix:/tmp/call.sock",
                    " unix:/tmp/call.sock",
                    "\tunix:/tmp/call.sock",
                ] {
                    let text = format!("{shape}\napex = \"identikey.io\"\nsubdomain = \"call\"\nbackend = {backend:?}\n{tls}\n");
                    std::fs::write(drops.join("call.toml"), &text).unwrap();
                    let valid = shape == "[[route]]"
                        && tls == "require_tls = true"
                        && backend == "unix:/tmp/call.sock";
                    assert_eq!(load(&base).is_ok(), valid, "{text}");
                }
            }
        }
        std::fs::write(drops.join("call.toml"), "[route]\nrequire_tls = false\n").unwrap();
        assert!(
            load(&base).is_err(),
            "TLS intent remains recognizable without a backend"
        );
    }

    #[test]
    fn unix_dropin_schema_error_cannot_install_a_replacement() {
        let dir = tempfile::tempdir().expect("tempdir");
        let base_path = dir.path().join("gateway.toml");
        std::fs::write(
            &base_path,
            r#"
            listen = "127.0.0.1:9"
            [[domain]]
            suffix = "example.org"
            fallthrough = "none"

            [[route]]
            apex = "example.org"
            subdomain = "call"
            backend = "unix:/tmp/call.sock"
            require_tls = true
            "#,
        )
        .unwrap();
        let previous = load(&base_path).expect("good unix route");
        assert!(matches!(previous.routes[0].backend, LocalBackend::Unix(_)));

        let dropin_dir = dir.path().join("gateway.d");
        std::fs::create_dir(&dropin_dir).unwrap();
        std::fs::write(
            dropin_dir.join("10-bad.toml"),
            r#"
            [[route]]
            apex = "example.org"
            subdomain = "other"
            backend = "unix:/tmp/other.sock"
            require_tls = "true"
            "#,
        )
        .unwrap();
        // load() returns Err, so there is no LoadedConfig to swap in.
        // This does not signal a running gateway.
        let attempt = load(&base_path);
        assert!(
            attempt.is_err(),
            "wrong-typed require_tls must fail the load"
        );
        assert!(matches!(previous.routes[0].backend, LocalBackend::Unix(_)));

        std::fs::write(
            &base_path,
            r#"
            [[domain]]
            suffix = "example.org"
            fallthrough = "none"
            "#,
        )
        .unwrap();
        std::fs::write(
            dropin_dir.join("10-bad.toml"),
            r#"
            [[route]]
            backend = "unix:/tmp/call.sock"
            require_tls = true
            "#,
        )
        .unwrap();
        assert!(
            load(&base_path).is_err(),
            "a unix route missing required fields must not load as zero routes"
        );
    }

    #[test]
    fn ordinary_tcp_dropin_schema_and_comments_still_skip() {
        let dir = tempfile::tempdir().expect("tempdir");
        let base_path = dir.path().join("gateway.toml");
        std::fs::write(
            &base_path,
            r#"
            listen = "127.0.0.1:9"
            [[domain]]
            suffix = "example.org"
            fallthrough = "none"
            [[route]]
            apex = "example.org"
            subdomain = "git"
            backend = "127.0.0.1:3000"
            "#,
        )
        .unwrap();
        let dropin_dir = dir.path().join("gateway.d");
        std::fs::create_dir(&dropin_dir).unwrap();
        std::fs::write(dropin_dir.join("00-syntax.toml"), "this is = not : toml").unwrap();
        std::fs::write(
            dropin_dir.join("10-number.toml"),
            r#"
            [[route]]
            apex = "example.org"
            subdomain = "num"
            backend = 12
            "#,
        )
        .unwrap();
        std::fs::write(
            dropin_dir.join("20-comment.toml"),
            r#"
            # backend = "unix:/tmp/call.sock"
            # require_tls = true
            [[route]]
            apex = "example.org"
            subdomain = "gone"
            backend = "not-an-addr"
            "#,
        )
        .unwrap();
        let cfg = load(&base_path).expect("tcp drop-in problems stay non-fatal");
        assert_eq!(cfg.routes.len(), 1);
        assert_eq!(cfg.routes[0].subdomain, "git");
    }

    #[test]
    fn unix_path_rejects_noncanonical_spelling_and_limits_bytes() {
        fn route(path: &str) -> String {
            format!(
                r#"
                [[domain]]
                suffix = "example.org"
                fallthrough = "none"
                [[route]]
                apex = "example.org"
                subdomain = "call"
                backend = "unix:{path}"
                require_tls = true
                "#
            )
        }
        assert!(load_from_toml_str(&route("/tmp/call.sock")).is_ok());
        assert!(load_from_toml_str(&route("/no/such/call.sock")).is_ok());
        for bad in [
            "/tmp/./call.sock",
            "/tmp/../call.sock",
            "/tmp//call.sock",
            "/tmp/call.sock/",
            "/",
            "relative.sock",
            "/tmp/call.sock ",
            " /tmp/call.sock",
        ] {
            assert!(
                load_from_toml_str(&route(bad)).is_err(),
                "accepted noncanonical path {bad}"
            );
        }
        let ok_103 = format!("/{}", "a".repeat(UNIX_SOCKET_PATH_MAX_BYTES - 1));
        assert_eq!(ok_103.len(), UNIX_SOCKET_PATH_MAX_BYTES);
        assert!(load_from_toml_str(&route(&ok_103)).is_ok());
        let bad_104 = format!("/{}", "a".repeat(UNIX_SOCKET_PATH_MAX_BYTES));
        assert_eq!(bad_104.len(), UNIX_SOCKET_PATH_MAX_BYTES + 1);
        assert!(load_from_toml_str(&route(&bad_104)).is_err());
        let multi_ok = format!("/{}", "a".repeat(UNIX_SOCKET_PATH_MAX_BYTES - 1 - 2) + "é");
        assert_eq!(multi_ok.len(), UNIX_SOCKET_PATH_MAX_BYTES);
        assert!(load_from_toml_str(&route(&multi_ok)).is_ok(), "{multi_ok}");
        let multi_bad = format!("/{}", "a".repeat(UNIX_SOCKET_PATH_MAX_BYTES - 2) + "é");
        assert_eq!(multi_bad.len(), UNIX_SOCKET_PATH_MAX_BYTES + 1);
        assert!(load_from_toml_str(&route(&multi_bad)).is_err());

        let upper = r#"
            [[domain]]
            suffix = "example.org"
            [[route]]
            apex = "example.org"
            subdomain = "call"
            backend = "UNIX:/tmp/call.sock"
            require_tls = true
        "#;
        assert!(load_from_toml_str(upper).is_err());
    }

    #[test]
    fn unix_key_conflict_is_fatal_before_legacy_skips() {
        let domain = r#"
            [[domain]]
            suffix = "example.org"
            fallthrough = "none"
        "#;
        let unix = r#"
            [[route]]
            apex = "example.org"
            subdomain = "call"
            backend = "unix:/tmp/call.sock"
            require_tls = true
        "#;
        let bad_tcp = r#"
            [[route]]
            apex = "example.org"
            subdomain = "call"
            backend = "not-an-addr"
        "#;
        assert!(load_from_toml_str(&format!("{domain}{unix}{bad_tcp}")).is_err());
        assert!(load_from_toml_str(&format!("{domain}{bad_tcp}{unix}")).is_err());

        let bad_alias = r#"
            [[alias]]
            apex = "example.org"
            subdomain = "call"
            node = "not-a-node"
        "#;
        assert!(load_from_toml_str(&format!("{domain}{unix}{bad_alias}")).is_err());
        assert!(load_from_toml_str(&format!("{domain}{bad_alias}{unix}")).is_err());

        let empty = r#"
            [[route]]
            apex = "example.org"
            subdomain = ""
            backend = "unix:/tmp/apex.sock"
            require_tls = true
            [[alias]]
            apex = "example.org"
            subdomain = ""
            node = "not-a-node"
        "#;
        assert!(load_from_toml_str(&format!("{domain}{empty}")).is_err());

        let legacy = r#"
            [[domain]]
            suffix = "example.org"
            fallthrough = "none"
            [[route]]
            apex = "example.org"
            subdomain = "git"
            backend = "127.0.0.1:3000"
            [[route]]
            apex = "example.org"
            subdomain = "git"
            backend = "not-an-addr"
            [[alias]]
            apex = "example.org"
            subdomain = "git"
            node = "not-a-node"
            [[alias]]
            apex = "example.org"
            subdomain = ""
            node = "not-a-node"
        "#;
        let cfg = load_from_toml_str(legacy).expect("non-unix keys keep skip semantics");
        assert_eq!(cfg.routes.len(), 1);
        assert!(cfg.aliases.is_empty());
        assert_eq!(
            cfg.routes[0].backend.tcp_addr(),
            Some("127.0.0.1:3000".parse().unwrap())
        );
    }
}
