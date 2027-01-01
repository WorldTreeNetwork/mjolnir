//! Mjolnir host-API data layer: typed response structs + authenticated HTTP
//! helpers. No printing, no CLI config/connect coupling — this is the reusable
//! core shared by the `mjolnir` CLI and external apps (Papyrus).

use anyhow::{Context, Result};
use serde::Deserialize;

// --- Response types ---

#[derive(Deserialize)]
#[allow(dead_code)]
pub struct SpawnResponse {
    pub id: String,
    pub state: String,
    pub ticket: Option<String>,
    #[serde(alias = "pty_ready")]
    pub shell_ready: Option<bool>,
    pub persist_interval_ms: Option<u64>,
    pub web_url: Option<String>,
    /// A unikernel guest's entity name (base58). Its key is never returned.
    #[serde(default)]
    pub entity: Option<String>,
    /// A unikernel guest's space: the cells each run may make.
    #[serde(default)]
    pub space: Option<u64>,
}

#[derive(Deserialize)]
pub struct AwaitShellResponse {
    pub ticket: String,
}

#[derive(Deserialize)]
#[allow(dead_code)]
pub struct VmSummary {
    pub id: String,
    pub state: String,
    pub ticket: Option<String>,
    pub guest_ip: Option<String>,
    #[serde(alias = "pty_ready")]
    pub shell_ready: Option<bool>,
    pub web_url: Option<String>,
    /// The iroh endpoint node-id (hex). This is the box's stable IDENTITY,
    /// served directly by the host (render_vm_summary) — no ticket parsing
    /// needed. `None` until the guest's iroh endpoint is up (identity does not
    /// exist before the endpoint does).
    #[serde(default)]
    pub iroh_node_id: Option<String>,
}

#[derive(Deserialize)]
pub struct ListResponse {
    pub vms: Vec<VmSummary>,
}

#[derive(Deserialize)]
pub struct VmConfig {
    pub vcpu_count: u32,
    pub mem_size_mib: u32,
    pub base_image: String,
    pub snapshot: Option<String>,
    pub rootfs_size_mb: Option<u32>,
}

#[derive(Deserialize)]
pub struct VmInfo {
    pub id: String,
    pub state: String,
    pub ticket: Option<String>,
    pub guest_ip: Option<String>,
    #[serde(alias = "pty_ready")]
    pub shell_ready: Option<bool>,
    pub web_url: Option<String>,
    /// Iroh endpoint node-id (hex) — the box identity. See [`VmSummary::iroh_node_id`].
    /// (The detail view also serves `iroh_addr`, the full EndpointAddr JSON, but
    /// its shape is a nested object — add a typed field for it when a consumer
    /// needs location-from-info.)
    #[serde(default)]
    pub iroh_node_id: Option<String>,
    pub config: Option<VmConfig>,
    pub boot_time: Option<i64>,
    /// Measured CoW-exclusive disk usage of this VM's rootfs (bytes). Null when
    /// not measurable (no live rootfs, or btrfs du unavailable).
    #[serde(default)]
    pub rootfs_bytes: Option<u64>,
    /// UDP ports of the host that go to this guest. Empty for a VM with
    /// none, and for a host that predates the field.
    #[serde(default)]
    pub published_ports: Vec<PublishedPort>,
}

/// One published UDP port as `GET /api/vms/:id` reports it.
#[derive(Deserialize, Debug, Clone, PartialEq)]
pub struct PublishedPort {
    #[serde(default = "udp")]
    pub protocol: String,
    pub host_port: u16,
    pub guest_port: u16,
    /// The host address the rule matches now. `None` when the public
    /// interface has no IPv4 address.
    #[serde(default)]
    pub host_ip: Option<String>,
}

fn udp() -> String {
    "udp".to_string()
}

/// Guest side of a `--publish-udp` request.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GuestPort {
    Number(u16),
    /// The Reflect unikernel's QUIC port. The host derives it from the VM
    /// id, so the caller cannot name it before the spawn.
    Quic,
}

/// A UDP port to publish at spawn: `HOST`, `HOST:GUEST` or `HOST:quic`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PublishUdp {
    pub host_port: u16,
    pub guest_port: GuestPort,
}

impl std::str::FromStr for PublishUdp {
    type Err = String;

    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        let port = |text: &str| {
            match text.parse::<u16>() {
            Ok(0) | Err(_) => Err(format!(
                "`{s}`: expected HOST[:GUEST] with ports in 1..65535 (GUEST may be `quic` for a unikernel)"
            )),
            Ok(n) => Ok(n),
        }
        };
        match s.split_once(':') {
            None => {
                let host_port = port(s)?;
                Ok(Self {
                    host_port,
                    guest_port: GuestPort::Number(host_port),
                })
            }
            Some((host, "quic")) => Ok(Self {
                host_port: port(host)?,
                guest_port: GuestPort::Quic,
            }),
            Some((host, guest)) => Ok(Self {
                host_port: port(host)?,
                guest_port: GuestPort::Number(port(guest)?),
            }),
        }
    }
}

/// The `published_ports` value of a spawn body.
pub fn published_ports_json(ports: &[PublishUdp]) -> serde_json::Value {
    ports
        .iter()
        .map(|p| {
            let guest = match p.guest_port {
                GuestPort::Number(n) => serde_json::json!(n),
                GuestPort::Quic => serde_json::json!("quic"),
            };
            serde_json::json!({"protocol": "udp", "host_port": p.host_port, "guest_port": guest})
        })
        .collect()
}

#[derive(Deserialize)]
pub struct SnapshotMetadata {
    pub name: String,
    pub source_vm_id: String,
    pub created_at: String,
    pub size_bytes: u64,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub parked: Option<bool>,
    #[serde(default)]
    pub source_terminal: Option<bool>,
}

#[derive(Deserialize)]
pub struct SnapshotsResponse {
    pub snapshots: Vec<SnapshotMetadata>,
}

#[derive(Deserialize)]
pub struct SnapshotCreateResponse {
    pub name: String,
    pub source_vm_id: String,
    pub created_at: String,
    pub size_bytes: u64,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub parked: Option<bool>,
    #[serde(default)]
    pub source_terminal: Option<bool>,
}

#[derive(Deserialize)]
pub struct HealthStatus {
    pub state: String,
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Deserialize)]
pub struct HealthCheck {
    pub level: u32,
    pub name: String,
    pub status: HealthStatus,
    #[serde(default)]
    pub action: Option<String>,
}

#[derive(Deserialize)]
pub struct SecretsUnlockFailure {
    pub reason: String,
    pub at: String,
}

#[derive(Deserialize)]
pub struct HealthReport {
    pub overall: String,
    pub checks: Vec<HealthCheck>,
    // mjolnir-3v2: a `secrets_mode: managed` VM whose LUKS unlock failed still
    // boots and reports `overall: ok` — the guest came up fine, it just never
    // got its secrets. Deliberately NOT folded into `checks`/`overall` (see
    // the Elixir-side Mjolnir.Health.check/1 comment): informational so
    // `mj doctor` surfaces it without driving auto-heal.
    #[serde(default)]
    pub secrets_unlock_failed: Option<SecretsUnlockFailure>,
}

#[derive(Deserialize)]
pub struct HostCheck {
    pub name: String,
    pub status: HealthStatus,
    #[serde(default)]
    pub detail: Option<String>,
}

#[derive(Deserialize)]
pub struct HostHealth {
    pub overall: String,
    pub checks: Vec<HostCheck>,
}

#[derive(Deserialize)]
pub struct TicketResponse {
    pub ticket: String,
}

#[derive(Deserialize)]
pub struct DormantEntry {
    pub vm_id: String,
    #[serde(default)]
    pub snapshot_name: Option<String>,
    #[serde(default)]
    pub dormant_since: Option<String>,
    #[serde(default)]
    pub pending_messages: Option<u32>,
}

#[derive(Deserialize)]
pub struct DormantResponse {
    pub dormant: Vec<DormantEntry>,
}

// --- Storage (GET /api/storage) ---

#[derive(Deserialize)]
pub struct DiskUsage {
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub free_bytes: u64,
    pub use_percent: f64,
}

#[derive(Deserialize)]
pub struct StorageArea {
    pub name: String,
    pub count: u64,
    pub total_bytes: Option<u64>,
    pub exclusive_bytes: Option<u64>,
}

#[derive(Deserialize)]
pub struct MemorySnapshots {
    pub count: u64,
    pub logical_bytes: u64,
    pub exclusive_bytes: u64,
}

#[derive(Deserialize)]
pub struct StorageOverview {
    pub disk: Option<DiskUsage>,
    pub areas: Vec<StorageArea>,
    /// Absent on a host that predates the split. Present, including count 0,
    /// once `Mjolnir.Storage.overview/0` reports `@snapshots/*.mem` apart
    /// from the CoW area.
    #[serde(default)]
    pub memory_snapshots: Option<MemorySnapshots>,
}

// --- Trash (GET /api/trash, POST /api/trash/:id/restore) ---

#[derive(Deserialize)]
pub struct TrashEntry {
    pub vm_id: String,
    pub trashed_at: i64,
    pub age_seconds: i64,
    pub reaps_in_seconds: i64,
    pub restorable: bool,
    #[serde(default)]
    pub owner_id: Option<String>,
}

#[derive(Deserialize)]
pub struct TrashResponse {
    pub trash: Vec<TrashEntry>,
}

#[derive(Deserialize)]
pub struct RestoreResponse {
    pub vm_id: String,
    pub resumed: bool,
}

// --- Helpers ---

/// Format a byte count as a human-readable size (e.g. "1.4 GiB").
pub fn human_bytes(n: u64) -> String {
    let units = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < units.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{} {}", n, units[i])
    } else {
        format!("{:.1} {}", v, units[i])
    }
}

/// Format a duration in seconds as a coarse human string (e.g. "6d 4h", "3h").
pub fn human_duration(secs: i64) -> String {
    let secs = secs.max(0);
    let days = secs / 86_400;
    let hours = (secs % 86_400) / 3_600;
    if days > 0 {
        format!("{}d {}h", days, hours)
    } else if hours > 0 {
        format!("{}h", hours)
    } else {
        format!("{}m", (secs % 3_600) / 60)
    }
}

/// Send a request and return the raw response body as text, surfacing the
/// server's error body in the message on non-2xx (more useful than
/// `error_for_status`, which discards the body). Used by all commands that
/// support `--json` passthrough.
pub async fn send_text(req: reqwest::RequestBuilder, ctx: &str) -> Result<String> {
    let resp = req
        .send()
        .await
        .with_context(|| format!("{}: failed to send request", ctx))?;
    let status = resp.status();
    let body = resp
        .text()
        .await
        .with_context(|| format!("{}: failed to read response body", ctx))?;
    if !status.is_success() {
        anyhow::bail!("{}: server returned {} — {}", ctx, status, body.trim());
    }
    Ok(body)
}

/// Build an HTTP client with the resolved bearer token (explicit flag > env >
/// stored `~/.config/mjolnir/token.json`) applied as the `Authorization`
/// header. Passing `&None` rides whatever session the CLI established.
pub async fn api_client(token: &Option<String>) -> reqwest::Client {
    let effective = crate::auth::resolve_token(token).await;
    let mut headers = reqwest::header::HeaderMap::new();
    if let Some(t) = effective {
        if let Ok(val) = reqwest::header::HeaderValue::from_str(&format!("Bearer {}", t)) {
            headers.insert(reqwest::header::AUTHORIZATION, val);
        }
    }
    reqwest::Client::builder()
        .default_headers(headers)
        .build()
        .expect("failed to build HTTP client")
}

/// Fetch the VM list as typed data (no printing). The reusable core behind the
/// CLI's `list` command and external consumers' discovery.
pub async fn fetch_vms(client: &reqwest::Client, base: &str) -> Result<Vec<VmSummary>> {
    let resp: ListResponse = client
        .get(format!("{}/api/vms", base.trim_end_matches('/')))
        .send()
        .await
        .context("failed to fetch VM list")?
        .error_for_status()
        .context("VM list request failed")?
        .json()
        .await
        .context("failed to parse VM list response")?;
    Ok(resp.vms)
}

/// Resolve a VM identifier: if it looks like a UUID, use it directly.
/// Otherwise look it up in the list by VM ID or by ticket.
pub async fn resolve_vm_id(
    client: &reqwest::Client,
    base: &str,
    id_or_ticket: &str,
) -> Result<String> {
    // UUIDs are 36 chars with hyphens
    if id_or_ticket.len() == 36 && id_or_ticket.contains('-') {
        return Ok(id_or_ticket.to_string());
    }
    let vms = fetch_vms(client, base).await?;
    find_vm_id(&vms, id_or_ticket)
        .ok_or_else(|| anyhow::anyhow!("No VM found with id or ticket {}", id_or_ticket))
}

/// Match a VM by its ID or its ticket. VM IDs are short base58 strings, not
/// UUIDs, and a `failed` VM has no ticket — matching by ticket alone made
/// `revive`, `forget` and `info` unable to reach any failed VM.
fn find_vm_id(vms: &[VmSummary], id_or_ticket: &str) -> Option<String> {
    vms.iter()
        .find(|vm| vm.id == id_or_ticket || vm.ticket.as_deref() == Some(id_or_ticket))
        .map(|vm| vm.id.clone())
}

/// Fetch detailed info for one VM (`GET /api/vms/{id}`), as typed data.
pub async fn fetch_info(client: &reqwest::Client, base: &str, id: &str) -> Result<VmInfo> {
    client
        .get(format!("{}/api/vms/{}", base.trim_end_matches('/'), id))
        .send()
        .await
        .context("failed to fetch VM info")?
        .error_for_status()
        .context("VM info request failed")?
        .json()
        .await
        .context("failed to parse VM info response")
}

/// Fetch a VM's current connection ticket (`GET /api/vms/{id}/ticket`). Returns
/// the ticket string. Errors if the VM has no ticket yet — use [`await_pty`] to
/// block until the shell endpoint is online.
pub async fn fetch_ticket(client: &reqwest::Client, base: &str, id: &str) -> Result<String> {
    let tr: TicketResponse = client
        .get(format!(
            "{}/api/vms/{}/ticket",
            base.trim_end_matches('/'),
            id
        ))
        .send()
        .await
        .context("failed to fetch ticket")?
        .error_for_status()
        .context("ticket request failed")?
        .json()
        .await
        .context("failed to parse ticket response")?;
    Ok(tr.ticket)
}

/// Block until a VM's PTY/shell endpoint is online, then return its ticket
/// (`POST /api/vms/{id}/await-pty`). This is how a not-yet-ready box's live
/// location (and thus its node-id identity) is forced to materialize.
pub async fn await_pty(
    client: &reqwest::Client,
    base: &str,
    id: &str,
    timeout_ms: u64,
) -> Result<String> {
    let resp: AwaitShellResponse = client
        .post(format!(
            "{}/api/vms/{}/await-pty",
            base.trim_end_matches('/'),
            id
        ))
        .json(&serde_json::json!({ "timeout": timeout_ms }))
        .send()
        .await
        .context("failed to send await-pty request")?
        .error_for_status()
        .context("await-pty request failed")?
        .json()
        .await
        .context("failed to parse await-pty response")?;
    Ok(resp.ticket)
}

/// Options for spawning a VM. All fields optional; unset fields are omitted from
/// the request body so the host applies its defaults.
#[derive(Default)]
pub struct SpawnOptions {
    pub volumes: Option<serde_json::Value>,
    pub memory_mb: Option<u32>,
    pub snapshot: Option<String>,
    pub base_image: Option<String>,
    pub ssh_public_key: Option<String>,
    pub preserve_iroh_key: Option<bool>,
    pub git_signing: Option<bool>,
    pub metadata: Option<serde_json::Map<String, serde_json::Value>>,
    /// Canonical base58 XID sent as `X-Owner-Id`. The server stores it only
    /// when the caller is the operator principal. A signed-in `sub` ignores it.
    pub owner_id: Option<String>,
    pub kind: Option<String>,
    pub kernel: Option<String>,
    /// A unikernel's entity key: the 32-byte Ed25519 seed as base58. The
    /// caller supplies and keeps it; the host gives it to the guest at boot
    /// and never stores or returns it.
    pub entity_key: Option<String>,
    /// Up to 7 more entity names (base58) the unikernel guest will accept.
    pub allow: Vec<String>,
    /// A unikernel's space: the cells each run may make. `None` is the
    /// host's default (4000000).
    pub space: Option<u64>,
    /// UDP ports of the host to DNAT to the guest. Empty sends no field.
    pub published_ports: Vec<PublishUdp>,
}

/// Spawn a VM (`POST /api/vms`) and return the typed response. The returned
/// VM may not have a ticket yet (`shell_ready == Some(false)`); call
/// [`await_pty`] with the returned `id` to obtain one.
///
/// `opts.snapshot` and `opts.base_image` are mutually exclusive — callers
/// (the CLI) are responsible for rejecting both before calling this. If both
/// are set anyway, BOTH are sent and the host decides: `clone_rootfs/3`
/// tries `config.snapshot` first and only falls through to `base_image`, so
/// the snapshot wins. Do not rely on that — it is host precedence, not a
/// guarantee of this function.
pub async fn spawn_vm(
    client: &reqwest::Client,
    base: &str,
    opts: &SpawnOptions,
) -> Result<SpawnResponse> {
    let mut body = serde_json::json!({});
    if let Some(key) = &opts.ssh_public_key {
        body["ssh_public_key"] = serde_json::Value::String(key.clone());
    }
    if let Some(memory) = opts.memory_mb {
        body["memory_mb"] = serde_json::Value::Number(memory.into());
    }
    if let Some(snap) = &opts.snapshot {
        body["snapshot"] = serde_json::Value::String(snap.clone());
    }
    if let Some(base_image) = &opts.base_image {
        body["base_image"] = serde_json::Value::String(base_image.clone());
    }
    if let Some(kind) = &opts.kind {
        body["kind"] = serde_json::Value::String(kind.clone());
    }
    if let Some(kernel) = &opts.kernel {
        body["kernel"] = serde_json::Value::String(kernel.clone());
    }
    if let Some(key) = &opts.entity_key {
        body["entity_key"] = serde_json::Value::String(key.clone());
    }
    if !opts.allow.is_empty() {
        body["allow"] = serde_json::json!(opts.allow);
    }
    if let Some(space) = opts.space {
        body["space"] = serde_json::json!(space);
    }
    if let Some(volumes) = &opts.volumes {
        body["volumes"] = volumes.clone();
    }
    if !opts.published_ports.is_empty() {
        body["published_ports"] = published_ports_json(&opts.published_ports);
    }
    if let Some(preserve) = opts.preserve_iroh_key {
        body["preserve_iroh_key"] = serde_json::Value::Bool(preserve);
    }
    if let Some(sign) = opts.git_signing {
        body["git_signing"] = serde_json::Value::Bool(sign);
    }
    if let Some(metadata) = &opts.metadata {
        body["metadata"] = serde_json::Value::Object(metadata.clone());
    }

    let mut req = client
        .post(format!("{}/api/vms", base.trim_end_matches('/')))
        .json(&body);
    if let Some(owner_id) = &opts.owner_id {
        req = req.header("X-Owner-Id", owner_id);
    }
    req.send()
        .await
        .context("failed to send spawn request")?
        .error_for_status()
        .context("spawn request failed")?
        .json()
        .await
        .context("failed to parse spawn response")
}

#[cfg(test)]
mod resolve_tests {
    use super::*;

    fn vm(id: &str, ticket: Option<&str>) -> VmSummary {
        VmSummary {
            id: id.to_string(),
            state: if ticket.is_some() {
                "running"
            } else {
                "failed"
            }
            .to_string(),
            ticket: ticket.map(str::to_string),
            guest_ip: None,
            shell_ready: None,
            web_url: None,
            iroh_node_id: None,
        }
    }

    #[test]
    fn finds_a_failed_vm_by_its_short_id() {
        let vms = [
            vm("BRej1C6DQ22SqJ4cCWv19g", Some("zr4k")),
            vm("MQ1Cf6fLpMAnNHFb22sQQh", None),
        ];
        assert_eq!(
            find_vm_id(&vms, "MQ1Cf6fLpMAnNHFb22sQQh").as_deref(),
            Some("MQ1Cf6fLpMAnNHFb22sQQh")
        );
    }

    #[test]
    fn still_finds_a_vm_by_ticket() {
        let vms = [vm("BRej1C6DQ22SqJ4cCWv19g", Some("zr4k"))];
        assert_eq!(
            find_vm_id(&vms, "zr4k").as_deref(),
            Some("BRej1C6DQ22SqJ4cCWv19g")
        );
    }

    #[test]
    fn unknown_identifier_is_none() {
        let vms = [vm("BRej1C6DQ22SqJ4cCWv19g", Some("zr4k"))];
        assert_eq!(find_vm_id(&vms, "nope"), None);
    }
}

#[cfg(test)]
mod publish_tests {
    use super::*;

    #[test]
    fn parses_host_and_guest_ports() {
        let p: PublishUdp = "20001:4433".parse().unwrap();
        assert_eq!(p.host_port, 20001);
        assert_eq!(p.guest_port, GuestPort::Number(4433));
        let p: PublishUdp = "20001".parse().unwrap();
        assert_eq!(p.guest_port, GuestPort::Number(20001));
        let p: PublishUdp = "20001:quic".parse().unwrap();
        assert_eq!(p.guest_port, GuestPort::Quic);
    }

    #[test]
    fn refuses_what_is_not_a_port() {
        for bad in [
            "", "0", "0:1", "1:0", "70000", "a:b", "1:2:3", "quic:1", "-1",
        ] {
            assert!(bad.parse::<PublishUdp>().is_err(), "{bad}");
        }
    }

    #[test]
    fn quic_is_sent_by_name() {
        let ports = ["20001:quic".parse().unwrap()];
        assert_eq!(
            published_ports_json(&ports),
            serde_json::json!([{"protocol": "udp", "host_port": 20001, "guest_port": "quic"}])
        );
    }
}
