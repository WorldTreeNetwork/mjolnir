//! CLI command implementations (presentation layer).
//!
//! The typed response structs + authenticated HTTP helpers now live in the
//! shared `mjolnir-api` crate (`mjolnir_api::api`); this module keeps the
//! CLI-facing `cmd_*` functions that format output and depend on CLI config /
//! connect machinery. The glob re-export below also preserves existing
//! `crate::api::*` paths (e.g. `crate::api::api_client` used by forge).

use anyhow::{Context, Result};
use serde::Deserialize;

pub use mjolnir_api::api::*;

use crate::config::Profile;

// CLI-only response shape (not part of the shared data layer).
#[derive(Deserialize)]
struct ExecResponse {
    output: Option<String>,
    exit_code: Option<i32>,
    stderr: Option<String>,
}

// --- API commands ---

pub(crate) async fn cmd_volume(
    profile: &Profile,
    api: &Option<String>,
    token: &Option<String>,
    owner: Option<String>,
    action: crate::VolumeAction,
) -> Result<()> {
    let body = match action {
        crate::VolumeAction::List => None,
        _ => Some(serde_json::to_value(action)?),
    };
    let path = "/api/volumes";
    let text = if let Some(sock) = operator_socket() {
        curl_operator(
            &sock,
            if body.is_some() { "POST" } else { "GET" },
            path,
            owner
                .as_deref()
                .context("operator volume requires --owner")?,
            body.as_ref(),
        )
        .await?
    } else {
        let client = api_client(token).await;
        let base = crate::config::resolve_api(api, profile);
        let url = format!("{}{path}", base.trim_end_matches('/'));
        let request = match body {
            Some(params) => client.post(url).json(&params),
            None => client.get(url),
        };
        send_text(request, "volume").await?
    };
    println!("{text}");
    Ok(())
}

pub async fn cmd_spawn(
    profile: &Profile,
    api_flag: &Option<String>,
    token: &Option<String>,
    owner: &Option<String>,
    connect: bool,
    memory_mb: &Option<u32>,
    snapshot: &Option<String>,
    base_image: &Option<String>,
    target: Option<&str>,
    manifest_path: &str,
    dry_run: bool,
    kind: Option<&str>,
    kernel: Option<&str>,
    entity_key_file: Option<&str>,
    allow: &[String],
    space: Option<u64>,
    publish_udp: &[PublishUdp],
    volumes: &crate::VolumeMount,
    mk: &crate::microkernel::MkFlags<'_>,
) -> Result<()> {
    if volumes.workspace.is_some()
        && (target.is_some() || mk.wants_microkernel() || kind == Some("unikernel"))
    {
        anyhow::bail!("--workspace requires a regular Linux spawn without --target");
    }
    if target.is_some() && !publish_udp.is_empty() {
        anyhow::bail!("--publish-udp is not available with --target");
    }
    // bun-microkernel: a target that is one, or any flag only it takes.
    if let Some(name) = target {
        let toml_path = std::path::Path::new(manifest_path).join("mjolnir.toml");
        let raw = std::fs::read_to_string(&toml_path)
            .with_context(|| format!("read {}", toml_path.display()))?;
        if mk.wants_microkernel() || crate::microkernel::is_microkernel_target(&raw, name)? {
            if snapshot.is_some() {
                anyhow::bail!("--snapshot is not available for a bun-microkernel target");
            }
            let spec = crate::microkernel::from_target(
                &raw,
                name,
                std::path::Path::new(manifest_path),
                &crate::microkernel::MkFlags {
                    base: base_image.as_deref(),
                    memory_mb: *memory_mb,
                    ..*mk
                },
            )?;
            return cmd_spawn_microkernel(profile, api_flag, token, owner, &spec, dry_run, connect)
                .await;
        }
    } else if mk.wants_microkernel() {
        if snapshot.is_some() || kernel.is_some() || entity_key_file.is_some() {
            anyhow::bail!("--snapshot, --kernel and --entity-key-file are not available for a bun-microkernel spawn");
        }
        if !publish_udp.is_empty() || !allow.is_empty() || space.is_some() {
            anyhow::bail!(
                "--publish-udp, --allow and --space are not available for a bun-microkernel spawn"
            );
        }
        let spec = crate::microkernel::from_flags(&crate::microkernel::MkFlags {
            base: base_image.as_deref(),
            memory_mb: *memory_mb,
            ..*mk
        })?;
        return cmd_spawn_microkernel(profile, api_flag, token, owner, &spec, dry_run, connect)
            .await;
    }
    if let Some(name) = target {
        return cmd_spawn_target(
            profile,
            api_flag,
            token,
            owner,
            name,
            manifest_path,
            dry_run,
            memory_mb,
            snapshot,
            base_image,
        )
        .await;
    }
    if dry_run {
        anyhow::bail!("--dry-run is only valid with --target or a bun-microkernel spawn");
    }
    if snapshot.is_some() && base_image.is_some() {
        anyhow::bail!("--snapshot and --base are mutually exclusive; pass at most one");
    }

    let client = api_client(token).await;
    let api = crate::config::resolve_api(api_flag, profile);
    let base = api.trim_end_matches('/');

    // Resolve the SSH public key from CLI config (a presentation/config
    // concern that stays in the bin; the lib's spawn_vm just takes the key).
    let ssh_public_key = crate::config::resolve_ssh_key_path().and_then(|key_path| {
        crate::config::read_ssh_public_key(profile).map(|ssh_key| {
            eprintln!("Using SSH key: {}", key_path);
            ssh_key
        })
    });
    if let Some(snap) = snapshot {
        eprintln!("Spawning from snapshot: {}", snap);
    }
    if let Some(img) = base_image {
        eprintln!("Spawning from base image: {}", img);
    }

    if kind == Some("unikernel") && connect {
        anyhow::bail!("--connect is not available for a unikernel guest");
    }
    if kind != Some("unikernel")
        && (entity_key_file.is_some() || !allow.is_empty() || space.is_some())
    {
        anyhow::bail!("--entity-key-file, --allow and --space are for --kind unikernel");
    }
    if kind == Some("unikernel") && entity_key_file.is_none() {
        anyhow::bail!(
            "--kind unikernel needs --entity-key-file <path> (32 bytes, your entity's key)"
        );
    }
    // Read here and sent as base58. The key is never printed.
    let entity_key = match entity_key_file {
        Some(path) => Some(crate::entity::base58(&crate::entity::read_key_file(path)?)),
        None => None,
    };

    let opts = SpawnOptions {
        memory_mb: *memory_mb,
        snapshot: snapshot.clone(),
        base_image: base_image.clone(),
        ssh_public_key,
        owner_id: owner.clone(),
        kind: kind.map(str::to_string),
        kernel: kernel.map(str::to_string),
        entity_key,
        allow: allow.to_vec(),
        space,
        volumes: volumes
            .workspace
            .as_ref()
            .map(|_| serde_json::json!(volumes)),
        published_ports: publish_udp.to_vec(),
        ..SpawnOptions::default()
    };

    eprintln!("Spawning VM...");
    let resp = if let Some(sock) = operator_socket() {
        let owner_id = owner.as_deref().context(
            "operator spawn requires --owner (canonical base58 XID). The operator principal is not an account",
        )?;
        spawn_operator_socket(&sock, owner_id, &opts).await?
    } else {
        spawn_vm(&client, base, &opts).await?
    };

    // Print the VM id prominently and early: every follow-up verb (exec, kill,
    // info, snapshot) takes this id, not the ticket. Without it printed here,
    // the only way to find it again is `mj list`, and picking the wrong entry
    // out of that list is exactly how the wrong VM gets killed (mjolnir-aip).
    // Emitted on stderr so stdout keeps carrying only the ticket, unchanged,
    // for anything scripting off `mj spawn` output.
    eprintln!("\x1b[1;32mVM:\x1b[0m           {}", resp.id);
    if let Some(entity) = &resp.entity {
        eprintln!("Entity:       {entity}");
    }
    if let Some(space) = resp.space {
        eprintln!("Space:        {space} cells");
    }
    for p in publish_udp {
        match p.guest_port {
            GuestPort::Number(guest) => {
                eprintln!("Published:    udp {} -> guest {}", p.host_port, guest)
            }
            GuestPort::Quic => eprintln!("Published:    udp {} -> guest quic", p.host_port),
        }
    }

    // If shell not ready yet, await it. The operator socket has no bearer
    // token, so the wait has to use the same socket as the spawn.
    let ticket = if kind == Some("unikernel") {
        None
    } else if resp.shell_ready == Some(true) {
        resp.ticket.clone()
    } else if let Some(sock) = operator_socket() {
        eprintln!("Waiting for shell...");
        let owner_id = owner.as_deref().context(
            "operator spawn requires --owner (canonical base58 XID). The operator principal is not an account",
        )?;
        Some(await_operator_pty(&sock, owner_id, &resp.id, 30_000).await?)
    } else {
        eprintln!("Waiting for shell...");
        Some(await_pty(&client, base, &resp.id, 30000).await?)
    };

    if let Some(ref t) = ticket {
        println!("{}", t);
    } else {
        eprintln!(
            "(no ticket yet — use `mj ticket get {}` once ready)",
            resp.id
        );
    }

    // Show persist interval so users know their worst-case backup window
    match resp.persist_interval_ms {
        Some(0) => eprintln!("\x1b[36m⚡ Persist: instant (every change)\x1b[0m"),
        Some(ms) => eprintln!("\x1b[36m💾 Persist interval: {}ms\x1b[0m", ms),
        None => {}
    }

    if connect {
        let ticket_str = ticket.ok_or_else(|| anyhow::anyhow!("No ticket available"))?;
        let addr = crate::connect::resolve_addr(&ticket_str, None, &[])?;
        crate::connect::connect_to_vm(addr, None).await?;
    }

    Ok(())
}

/// `mj spawn` for a base of kind bun-microkernel: select and pack the files
/// locally, then `POST /api/vms` with the upload. `--dry-run` prints the
/// image's file list and kernel command line. Env values are never printed.
async fn cmd_spawn_microkernel(
    profile: &Profile,
    api_flag: &Option<String>,
    token: &Option<String>,
    owner: &Option<String>,
    spec: &crate::microkernel::MkSpawn,
    dry_run: bool,
    connect: bool,
) -> Result<()> {
    if connect {
        anyhow::bail!("--connect is not available for a bun-microkernel guest (it has no shell)");
    }
    let (files, body) = crate::microkernel::prepare(spec, dry_run)?;
    if !dry_run {
        eprintln!(
            "Packing {} file(s) from {} for {}...",
            files.len(),
            spec.path.display(),
            spec.base
        );
    }

    let text = if let Some(sock) = operator_socket() {
        let owner_id = owner.as_deref().context(
            "operator spawn requires --owner (canonical base58 XID). The operator principal is not an account",
        )?;
        curl_operator(&sock, "POST", "/api/vms", owner_id, Some(&body)).await?
    } else {
        let client = api_client(token).await;
        let api = crate::config::resolve_api(api_flag, profile);
        let base = api.trim_end_matches('/');
        let mut req = client.post(format!("{}/api/vms", base)).json(&body);
        if let Some(owner_id) = owner {
            req = req.header("X-Owner-Id", owner_id);
        }
        send_text(req, "spawn").await?
    };
    let resp: serde_json::Value =
        serde_json::from_str(&text).context("failed to parse spawn response")?;

    if dry_run {
        print!("{}", crate::microkernel::format_dry_run(&resp));
        return Ok(());
    }
    let id = resp["id"].as_str().unwrap_or("?");
    eprintln!("\x1b[1;32mVM:\x1b[0m           {}", id);
    if let Some(pin) = resp["guest_pin"].as_str() {
        eprintln!("Guest:        bun-microkernel → {pin}");
    }
    if let Some(ip) = resp["guest_ip"].as_str() {
        let port = resp["port"]
            .as_u64()
            .or(spec.port.map(u64::from))
            .unwrap_or(3000);
        eprintln!("App:          http://{ip}:{port}");
    }
    println!("{id}");
    Ok(())
}

fn operator_socket() -> Option<String> {
    std::env::var("MJOLNIR_OPERATOR_SOCKET")
        .ok()
        .map(|sock| sock.trim().to_string())
        .filter(|sock| !sock.is_empty())
}

/// `MJOLNIR_OPERATOR_SOCKET` is the break-glass listener. curl speaks Unix
/// sockets; reqwest does not. The socket mode is the credential, so this
/// path sends no bearer token. `--owner` is the account stamped on the VM.
async fn spawn_operator_socket(
    sock: &str,
    owner_id: &str,
    opts: &SpawnOptions,
) -> Result<SpawnResponse> {
    let text = curl_operator(sock, "POST", "/api/vms", owner_id, Some(&spawn_body(opts))).await?;
    serde_json::from_str(&text).context("failed to parse spawn response")
}

async fn await_operator_pty(
    sock: &str,
    owner_id: &str,
    id: &str,
    timeout_ms: u64,
) -> Result<String> {
    let path = format!("/api/vms/{id}/await-pty");
    let body = serde_json::json!({ "timeout": timeout_ms });
    let text = curl_operator(sock, "POST", &path, owner_id, Some(&body)).await?;
    let resp: serde_json::Value =
        serde_json::from_str(&text).context("failed to parse await-pty response")?;
    resp["ticket"]
        .as_str()
        .map(str::to_string)
        .context("await-pty response missing ticket")
}

async fn curl_operator(
    sock: &str,
    method: &str,
    path: &str,
    owner_id: &str,
    body: Option<&serde_json::Value>,
) -> Result<String> {
    let mut cmd = tokio::process::Command::new("curl");
    cmd.arg("-sS")
        .arg("-w")
        .arg("\n%{http_code}")
        .arg("--unix-socket")
        .arg(sock)
        .arg("-X")
        .arg(method)
        .arg("-H")
        .arg(format!("X-Owner-Id: {owner_id}"))
        .arg("-H")
        .arg("Content-Type: application/json");
    // The body goes on stdin, not argv: a spawn body can hold an entity key,
    // and every local user can read a process's arguments.
    if body.is_some() {
        cmd.arg("--data-binary").arg("@-");
    }
    cmd.arg(format!("http://localhost{path}"));
    cmd.stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let mut child = cmd.spawn().context("operator socket curl failed")?;
    {
        use tokio::io::AsyncWriteExt;
        let mut stdin = child
            .stdin
            .take()
            .context("operator socket curl has no stdin")?;
        if let Some(body) = body {
            stdin
                .write_all(body.to_string().as_bytes())
                .await
                .context("operator socket curl stdin")?;
        }
        // Dropping stdin closes it, so curl sees the end of the body.
    }
    let out = child
        .wait_with_output()
        .await
        .context("operator socket curl failed")?;
    if !out.status.success() {
        anyhow::bail!(
            "operator socket curl failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let text = String::from_utf8(out.stdout).context("operator socket response was not utf-8")?;
    let (payload, code) = text.rsplit_once('\n').unwrap_or((text.as_str(), ""));
    let code: u16 = code.trim().parse().unwrap_or(0);
    if !(200..300).contains(&code) {
        anyhow::bail!("spawn: server returned {code} — {}", payload.trim());
    }
    Ok(payload.to_string())
}

/// Turn repeated `--filter key=value` flags into `metadata.<key>=<value>` query
/// pairs for reqwest to encode.
///
/// A flag without `=`, or with an empty key, is a usage error rather than a
/// silently-ignored filter: quietly dropping a selector would widen a
/// destructive `mj list | xargs` pipeline instead of narrowing it.
fn metadata_query(filters: &[String]) -> Result<Vec<(String, String)>> {
    filters
        .iter()
        .map(|f| {
            let (key, value) = f
                .split_once('=')
                .with_context(|| format!("--filter must be key=value, got `{f}`"))?;
            if key.is_empty() {
                anyhow::bail!("--filter key cannot be empty (got `{f}`)");
            }
            Ok((format!("metadata.{key}"), value.to_string()))
        })
        .collect()
}

pub async fn cmd_list(
    profile: &Profile,
    api_flag: &Option<String>,
    token: &Option<String>,
    dormant: bool,
    filters: &[String],
    json: bool,
) -> Result<()> {
    let client = api_client(token).await;
    let api = crate::config::resolve_api(api_flag, profile);
    let base = api.trim_end_matches('/');
    let query = metadata_query(filters)?;

    let list_body = send_text(
        client.get(format!("{}/api/vms", base)).query(&query),
        "VM list",
    )
    .await?;
    let dormant_body = if dormant {
        Some(send_text(client.get(format!("{}/api/dormant", base)), "dormant list").await?)
    } else {
        None
    };

    if json {
        match &dormant_body {
            Some(d) => {
                let combined = serde_json::json!({
                    "vms": serde_json::from_str::<serde_json::Value>(&list_body)?,
                    "dormant": serde_json::from_str::<serde_json::Value>(d)?,
                });
                println!("{}", serde_json::to_string_pretty(&combined)?);
            }
            None => println!("{}", list_body),
        }
        return Ok(());
    }

    let resp: ListResponse =
        serde_json::from_str(&list_body).context("failed to parse VM list response")?;

    if resp.vms.is_empty() {
        eprintln!("No VMs running.");
    } else {
        let names = crate::domain::vm_app_names(profile, api_flag, token).await;
        println!(
            "{:<22} {:<10} {:<16} {:<6} {:<38} {}",
            "NAME", "STATE", "IP", "SHELL", "ID", "TICKET"
        );
        for vm in &resp.vms {
            println!(
                "{:<22} {:<10} {:<16} {:<6} {:<38} {}",
                names.get(&vm.id).map(String::as_str).unwrap_or("-"),
                vm.state,
                vm.guest_ip.as_deref().unwrap_or("-"),
                if vm.shell_ready == Some(true) {
                    "ready"
                } else {
                    "-"
                },
                vm.id,
                vm.ticket.as_deref().unwrap_or("-"),
            );
        }
    }

    if let Some(d) = dormant_body {
        let dorm: DormantResponse =
            serde_json::from_str(&d).context("failed to parse dormant list response")?;
        if dorm.dormant.is_empty() {
            eprintln!("\nNo dormant VMs.");
        } else {
            println!(
                "\n{:<38} {:<24} {:<10} {}",
                "ID", "SNAPSHOT", "MESSAGES", "DORMANT SINCE"
            );
            for e in &dorm.dormant {
                println!(
                    "{:<38} {:<24} {:<10} {}",
                    e.vm_id,
                    e.snapshot_name.as_deref().unwrap_or("-"),
                    e.pending_messages.unwrap_or(0),
                    e.dormant_since.as_deref().unwrap_or("-"),
                );
            }
        }
    }

    Ok(())
}

/// Stop and destroy every running VM.
pub async fn cmd_kill_all(
    profile: &Profile,
    api_flag: &Option<String>,
    token: &Option<String>,
) -> Result<()> {
    let client = api_client(token).await;
    let api = crate::config::resolve_api(api_flag, profile);
    let base = api.trim_end_matches('/');

    let vms = fetch_vms(&client, base).await?;

    if vms.is_empty() {
        eprintln!("No VMs running.");
        return Ok(());
    }

    for vm in &vms {
        send_text(client.delete(format!("{}/api/vms/{}", base, vm.id)), "kill").await?;
        eprintln!("Killed {}", vm.id);
    }

    Ok(())
}

pub async fn cmd_info(
    profile: &Profile,
    api_flag: &Option<String>,
    token: &Option<String>,
    id_or_ticket: &str,
    json: bool,
) -> Result<()> {
    let client = api_client(token).await;
    let api = crate::config::resolve_api(api_flag, profile);
    let base = api.trim_end_matches('/');

    let id = resolve_vm_id(&client, base, id_or_ticket).await?;

    let body = send_text(client.get(format!("{}/api/vms/{}", base, &id)), "VM info").await?;
    if json {
        println!("{}", body);
        return Ok(());
    }
    let resp: VmInfo = serde_json::from_str(&body).context("failed to parse VM info response")?;

    println!("VM Information");
    println!("═══════════════════════════════════════════════════════");
    println!("ID:           {}", resp.id);
    println!("State:        {}", resp.state);
    println!(
        "Shell Ready:  {}",
        if resp.shell_ready == Some(true) {
            "yes"
        } else {
            "no"
        }
    );

    if let Some(ref ip) = resp.guest_ip {
        println!("Guest IP:     {}", ip);
    }

    if !resp.published_ports.is_empty() {
        println!("\nPublished Ports");
        println!("───────────────────────────────────────────────────────");
        for line in published_port_lines(&resp.published_ports, resp.guest_ip.as_deref()) {
            println!("{}", line);
        }
    }

    if let Some(ref ticket) = resp.ticket {
        println!("\nConnection");
        println!("───────────────────────────────────────────────────────");
        println!("Ticket:       {}", ticket);
        if let Some(ref url) = resp.web_url {
            println!("Web URL:      {}", url);
        }
    }

    if let Some(config) = resp.config {
        println!("\nResources");
        println!("───────────────────────────────────────────────────────");
        println!("vCPUs:        {}", config.vcpu_count);
        println!("Memory:       {} MiB", config.mem_size_mib);
        println!("Base Image:   {}", config.base_image);
        if let Some(snapshot) = config.snapshot {
            println!("Snapshot:     {}", snapshot);
        }
        if let Some(size) = config.rootfs_size_mb {
            println!("Rootfs Size:  {} MiB", size);
        }
        if let Some(bytes) = resp.rootfs_bytes {
            println!(
                "Disk Used:    {} (exclusive of shared base)",
                human_bytes(bytes)
            );
        }
    }

    if let Some(boot_time) = resp.boot_time {
        println!("\nTiming");
        println!("───────────────────────────────────────────────────────");
        println!("Boot Time:    {} (unix ms)", boot_time);
    }

    Ok(())
}

/// `mj storage` — whole-disk usage + per-area CoW-aware breakdown.
pub async fn cmd_storage(
    profile: &Profile,
    api_flag: &Option<String>,
    token: &Option<String>,
    json: bool,
) -> Result<()> {
    let client = api_client(token).await;
    let api = crate::config::resolve_api(api_flag, profile);
    let base = api.trim_end_matches('/');

    let body = send_text(client.get(format!("{}/api/storage", base)), "storage").await?;
    if json {
        println!("{}", body);
        return Ok(());
    }
    let resp: StorageOverview =
        serde_json::from_str(&body).context("failed to parse storage response")?;

    if let Some(d) = &resp.disk {
        println!(
            "Disk:  {} used / {} total  ({:.1}% used, {} free)",
            human_bytes(d.used_bytes),
            human_bytes(d.total_bytes),
            d.use_percent,
            human_bytes(d.free_bytes)
        );
        println!();
    }
    println!(
        "{:<14} {:>7} {:>14} {:>14}",
        "AREA", "COUNT", "EXCLUSIVE", "LOGICAL"
    );
    for a in &resp.areas {
        let excl = a
            .exclusive_bytes
            .map(human_bytes)
            .unwrap_or_else(|| "-".into());
        let total = a.total_bytes.map(human_bytes).unwrap_or_else(|| "-".into());
        println!("{:<14} {:>7} {:>14} {:>14}", a.name, a.count, excl, total);
    }
    if let Some(m) = &resp.memory_snapshots {
        println!(
            "{:<14} {:>7} {:>14} {:>14}",
            "mem-snapshots",
            m.count,
            human_bytes(m.exclusive_bytes),
            human_bytes(m.logical_bytes)
        );
    }
    println!();
    println!("EXCLUSIVE = data unique to that area; LOGICAL counts CoW-shared blocks");
    println!("(pre-compression — physical disk use is the 'Disk' line above).");
    println!("mem-snapshots is @snapshots/*.mem (RAM images), not a second compressor.");
    Ok(())
}

/// `mj trash list` — soft-deleted VMs still recoverable within the GC window.
pub async fn cmd_trash_list(
    profile: &Profile,
    api_flag: &Option<String>,
    token: &Option<String>,
    json: bool,
) -> Result<()> {
    let client = api_client(token).await;
    let api = crate::config::resolve_api(api_flag, profile);
    let base = api.trim_end_matches('/');

    let body = send_text(client.get(format!("{}/api/trash", base)), "trash").await?;
    if json {
        println!("{}", body);
        return Ok(());
    }
    let resp: TrashResponse =
        serde_json::from_str(&body).context("failed to parse trash response")?;

    if resp.trash.is_empty() {
        eprintln!("Trash is empty.");
        return Ok(());
    }
    println!(
        "{:<38} {:>10} {:>12} {:>11}",
        "VM ID", "AGE", "REAPS IN", "RESTORABLE"
    );
    for e in &resp.trash {
        println!(
            "{:<38} {:>10} {:>12} {:>11}",
            e.vm_id,
            human_duration(e.age_seconds),
            human_duration(e.reaps_in_seconds),
            if e.restorable { "yes" } else { "no" }
        );
    }
    println!();
    println!("Undo a kill within the window:  mj trash restore <VM ID>");
    Ok(())
}

/// `mj trash restore <id>` — undo a kill: restore the rootfs and resume the VM.
pub async fn cmd_trash_restore(
    profile: &Profile,
    api_flag: &Option<String>,
    token: &Option<String>,
    id: &str,
    json: bool,
) -> Result<()> {
    let client = api_client(token).await;
    let api = crate::config::resolve_api(api_flag, profile);
    let base = api.trim_end_matches('/');

    let body = send_text(
        client.post(format!("{}/api/trash/{}/restore", base, id)),
        "trash restore",
    )
    .await?;
    if json {
        println!("{}", body);
        return Ok(());
    }
    let resp: RestoreResponse =
        serde_json::from_str(&body).context("failed to parse restore response")?;

    if resp.resumed {
        println!("Restored {} — Reconcile is resuming it now.", resp.vm_id);
    } else {
        println!(
            "Restored {} rootfs (no saved config — re-spawn to start it).",
            resp.vm_id
        );
    }
    Ok(())
}

pub async fn cmd_kill(
    profile: &Profile,
    api_flag: &Option<String>,
    token: &Option<String>,
    owner: &Option<String>,
    id_or_ticket: &str,
) -> Result<()> {
    if let Some(sock) = operator_socket() {
        let owner_id = owner.as_deref().context(
            "operator kill requires --owner (canonical base58 XID). The operator principal is not an account",
        )?;
        let _ = curl_operator(
            &sock,
            "DELETE",
            &format!("/api/vms/{id_or_ticket}"),
            owner_id,
            None,
        )
        .await?;
        eprintln!("Killed {}", id_or_ticket);
        return Ok(());
    }
    let client = api_client(token).await;
    let api = crate::config::resolve_api(api_flag, profile);
    let base = api.trim_end_matches('/');

    let id = resolve_vm_id(&client, base, id_or_ticket).await?;

    // Echo exactly what is about to be destroyed, BEFORE destroying it — no
    // confirmation prompt (that would break scripted/`--all` use), just
    // visibility. Best-effort: a VM that's already gone or unreachable still
    // gets killed, it just prints with fewer details (mjolnir-aip).
    describe_kill_target(&client, base, &id).await;

    client
        .delete(format!("{}/api/vms/{}", base, &id))
        .send()
        .await
        .context("failed to send kill request")?
        .error_for_status()
        .context("kill request failed")?;

    eprintln!("Killed {}", id);
    Ok(())
}

/// Print what a kill is about to destroy: id, base_image/snapshot, and boot
/// time, pulled from the same `GET /api/vms/{id}` info endpoint `mj info`
/// uses. Failure to fetch info is non-fatal — the kill proceeds regardless,
/// just with a bare id line instead of full detail.
async fn describe_kill_target(client: &reqwest::Client, base: &str, id: &str) {
    match fetch_info(client, base, id).await {
        Ok(info) => {
            for line in kill_target_lines(&info) {
                eprintln!("{}", line);
            }
        }
        Err(_) => {
            eprintln!("Killing {} (could not fetch details)", id);
        }
    }
}

/// Pure formatting seam for [`describe_kill_target`]: turns a fetched
/// `VmInfo` into the lines to print before destroying it. Split out from the
/// network call so the formatting is unit-testable without a mock server.
fn kill_target_lines(info: &VmInfo) -> Vec<String> {
    let mut lines = vec![format!("Killing {}", info.id)];
    if let Some(cfg) = &info.config {
        match &cfg.snapshot {
            Some(snap) => lines.push(format!("  from snapshot:   {}", snap)),
            None => lines.push(format!("  from base image: {}", cfg.base_image)),
        }
    }
    if let Some(boot_time) = info.boot_time {
        // Milliseconds, not seconds: the server sets this with
        // System.system_time(:millisecond) (vm.ex:1033). Calling it a "unix
        // timestamp" unqualified invites someone to read it as seconds and
        // conclude the VM booted in 1970.
        lines.push(format!("  booted at:       {} (unix ms)", boot_time));
    }
    lines
}

/// Retire a stranded VM record to `:failed` so Reconcile stops trying to resume
/// it (`POST /api/vms/{id}/retire`). The rootfs subvolume is preserved — revive
/// it later with [`cmd_revive`]. See mjolnir-5fu.
pub async fn cmd_retire(
    profile: &Profile,
    api_flag: &Option<String>,
    token: &Option<String>,
    id_or_ticket: &str,
) -> Result<()> {
    let client = api_client(token).await;
    let api = crate::config::resolve_api(api_flag, profile);
    let base = api.trim_end_matches('/');

    let id = resolve_vm_id(&client, base, id_or_ticket).await?;

    send_text(
        client.post(format!("{}/api/vms/{}/retire", base, &id)),
        "retire",
    )
    .await?;

    eprintln!(
        "Retired {} (state=failed; rootfs preserved, revive to retry)",
        id
    );
    Ok(())
}

/// Revive a `:failed` record back to `:running` so the next Reconcile pass boots
/// it (`POST /api/vms/{id}/revive`). Clears the resume-failure counter.
pub async fn cmd_revive(
    profile: &Profile,
    api_flag: &Option<String>,
    token: &Option<String>,
    id_or_ticket: &str,
) -> Result<()> {
    let client = api_client(token).await;
    let api = crate::config::resolve_api(api_flag, profile);
    let base = api.trim_end_matches('/');

    let id = resolve_vm_id(&client, base, id_or_ticket).await?;

    send_text(
        client.post(format!("{}/api/vms/{}/revive", base, &id)),
        "revive",
    )
    .await?;

    eprintln!(
        "Revived {} (state=running; Reconcile will resume it shortly)",
        id
    );
    Ok(())
}

/// Reboot a running VM's guest in place and re-attach the control plane
/// (`POST /api/vms/{id}/reboot`). Recovery for a guest that is wedged while the
/// hypervisor still reports Running — e.g. after a snapshot pause/resume
/// (mjolnir-l4i). The server returns a non-2xx (surfaced here as an error) if
/// the guest does not answer after the reboot, so a failed recovery is loud.
pub async fn cmd_reboot(
    profile: &Profile,
    api_flag: &Option<String>,
    token: &Option<String>,
    id_or_ticket: &str,
) -> Result<()> {
    let client = api_client(token).await;
    let api = crate::config::resolve_api(api_flag, profile);
    let base = api.trim_end_matches('/');

    let id = resolve_vm_id(&client, base, id_or_ticket).await?;

    let body = send_text(
        client.post(format!("{}/api/vms/{}/reboot", base, &id)),
        "reboot",
    )
    .await?;

    let healthy = serde_json::from_str::<serde_json::Value>(&body)
        .ok()
        .and_then(|v| v.get("guest_healthy").and_then(|h| h.as_bool()))
        .unwrap_or(false);

    if healthy {
        eprintln!("Rebooted {} (guest healthy, control plane re-attached)", id);
    } else {
        eprintln!(
            "Rebooted {} (warning: guest did not answer after reboot)",
            id
        );
    }
    Ok(())
}

/// Permanently dispose of a stranded/`:failed` record: soft-delete its rootfs to
/// `@trash` and remove the record (`POST /api/vms/{id}/forget`). Recoverable
/// from `@trash` until reaped.
pub async fn cmd_forget(
    profile: &Profile,
    api_flag: &Option<String>,
    token: &Option<String>,
    id_or_ticket: &str,
) -> Result<()> {
    let client = api_client(token).await;
    let api = crate::config::resolve_api(api_flag, profile);
    let base = api.trim_end_matches('/');

    let id = resolve_vm_id(&client, base, id_or_ticket).await?;

    send_text(
        client.post(format!("{}/api/vms/{}/forget", base, &id)),
        "forget",
    )
    .await?;

    eprintln!(
        "Forgot {} (rootfs soft-deleted to @trash, record removed)",
        id
    );
    Ok(())
}

pub async fn cmd_snapshot_create(
    profile: &Profile,
    api_flag: &Option<String>,
    token: &Option<String>,
    id_or_ticket: &str,
    name: &str,
    compact: bool,
    json: bool,
) -> Result<()> {
    let client = api_client(token).await;
    let api = crate::config::resolve_api(api_flag, profile);
    let base = api.trim_end_matches('/');

    let id = resolve_vm_id(&client, base, id_or_ticket).await?;

    eprintln!(
        "Creating snapshot '{}'{}...",
        name,
        if compact { " (compact)" } else { "" }
    );

    let mut body = serde_json::json!({
        "name": name
    });
    if compact {
        body["compact"] = serde_json::Value::Bool(true);
    }

    let resp_body = send_text(
        client
            .post(format!("{}/api/vms/{}/snapshots", base, &id))
            .json(&body),
        "snapshot create",
    )
    .await?;
    if json {
        println!("{}", resp_body);
        return Ok(());
    }
    let resp: SnapshotCreateResponse =
        serde_json::from_str(&resp_body).context("failed to parse snapshot response")?;

    let size_mb = resp.size_bytes / 1024 / 1024;
    eprintln!("Snapshot '{}' created successfully", resp.name);
    eprintln!("  Size: {} MB", size_mb);
    eprintln!("  Source VM: {}", resp.source_vm_id);
    eprintln!("  Created: {}", resp.created_at);

    Ok(())
}

#[derive(Deserialize)]
struct BaseImageEntry {
    name: String,
    status: String,
    present: bool,
    default: bool,
    /// Guest kind from the entry's guest.json; older servers omit it.
    #[serde(default)]
    kind: Option<String>,
    /// For an alias that is a symlink to a pin: the pin name.
    #[serde(default)]
    target: Option<String>,
}

/// NAME column for `mj bases`: an alias shows `alias -> pin`.
fn base_display_name(image: &BaseImageEntry) -> String {
    match &image.target {
        Some(pin) => format!("{} -> {}", image.name, pin),
        None => image.name.clone(),
    }
}

fn format_bases(images: &[BaseImageEntry]) -> String {
    let rows: Vec<(String, &BaseImageEntry)> =
        images.iter().map(|i| (base_display_name(i), i)).collect();
    let width = rows.iter().map(|(n, _)| n.len()).max().unwrap_or(0).max(28);
    let mut out = format!(
        "{:<width$} {:<16} {:<12} {:<8} {}\n",
        "NAME", "KIND", "STATUS", "PRESENT", "DEFAULT"
    );
    for (name, image) in rows {
        out.push_str(&format!(
            "{:<width$} {:<16} {:<12} {:<8} {}\n",
            name,
            image.kind.as_deref().unwrap_or("linux"),
            image.status,
            image.present,
            if image.default { "yes" } else { "" }
        ));
    }
    out
}

#[derive(Deserialize)]
struct BaseImagesResponse {
    base_images: Vec<BaseImageEntry>,
}

pub async fn cmd_bases(
    profile: &Profile,
    api_flag: &Option<String>,
    token: &Option<String>,
    json: bool,
) -> Result<()> {
    let client = api_client(token).await;
    let api = crate::config::resolve_api(api_flag, profile);
    let base = api.trim_end_matches('/');

    let body = send_text(
        client.get(format!("{}/api/base-images", base)),
        "base images",
    )
    .await?;
    if json {
        println!("{}", body);
        return Ok(());
    }
    let resp: BaseImagesResponse =
        serde_json::from_str(&body).context("failed to parse base images response")?;

    print!("{}", format_bases(&resp.base_images));
    Ok(())
}

pub async fn cmd_snapshots(
    profile: &Profile,
    api_flag: &Option<String>,
    token: &Option<String>,
    json: bool,
) -> Result<()> {
    let client = api_client(token).await;
    let api = crate::config::resolve_api(api_flag, profile);
    let base = api.trim_end_matches('/');

    let body = send_text(client.get(format!("{}/api/snapshots", base)), "snapshots").await?;
    if json {
        println!("{}", body);
        return Ok(());
    }
    let resp: SnapshotsResponse =
        serde_json::from_str(&body).context("failed to parse snapshots response")?;

    if resp.snapshots.is_empty() {
        eprintln!("No snapshots found.");
        return Ok(());
    }

    // Header
    println!(
        "{:<30} {:<12} {:<38} {:<28} {:>12}",
        "NAME", "KIND", "SOURCE VM", "CREATED AT", "SIZE"
    );

    for snap in &resp.snapshots {
        let size_mb = snap.size_bytes / 1024 / 1024;
        let kind = snap.kind.as_deref().unwrap_or("filesystem");
        println!(
            "{:<30} {:<12} {:<38} {:<28} {:>9} MB",
            snap.name, kind, snap.source_vm_id, snap.created_at, size_mb
        );
    }

    Ok(())
}

pub async fn cmd_snapshot_show(
    profile: &Profile,
    api_flag: &Option<String>,
    token: &Option<String>,
    name: &str,
    json: bool,
) -> Result<()> {
    let client = api_client(token).await;
    let api = crate::config::resolve_api(api_flag, profile);
    let base = api.trim_end_matches('/');

    let body = send_text(
        client.get(format!("{}/api/snapshots/{}", base, name)),
        "snapshot",
    )
    .await?;
    if json {
        println!("{}", body);
        return Ok(());
    }
    let m: SnapshotMetadata =
        serde_json::from_str(&body).context("failed to parse snapshot response")?;
    let size_mb = m.size_bytes / 1024 / 1024;
    println!("Snapshot");
    println!("═══════════════════════════════════════════════════════");
    println!("Name:         {}", m.name);
    println!(
        "Kind:         {}",
        m.kind.as_deref().unwrap_or("filesystem")
    );
    println!("Source VM:    {}", m.source_vm_id);
    println!("Created At:    {}", m.created_at);
    println!("Size:         {} MB", size_mb);
    Ok(())
}

pub async fn cmd_freeze(
    profile: &Profile,
    api_flag: &Option<String>,
    token: &Option<String>,
    id_or_ticket: &str,
    name: &str,
    json: bool,
) -> Result<()> {
    let client = api_client(token).await;
    let api = crate::config::resolve_api(api_flag, profile);
    let base = api.trim_end_matches('/');

    let id = resolve_vm_id(&client, base, id_or_ticket).await?;

    eprintln!(
        "Parking VM {} as memory snapshot '{}' — the VM will STOP.",
        id, name
    );

    let body = serde_json::json!({ "name": name });
    let resp_body = send_text(
        client
            .post(format!("{}/api/vms/{}/freeze", base, &id))
            .json(&body),
        "freeze",
    )
    .await?;
    if json {
        println!("{}", resp_body);
        return Ok(());
    }
    let resp: SnapshotCreateResponse =
        serde_json::from_str(&resp_body).context("failed to parse freeze response")?;

    eprintln!("Parked VM {} as '{}'.", id, resp.name);
    eprintln!("The VM has stopped. Restore with: mj thaw {}", resp.name);
    Ok(())
}

pub async fn cmd_thaw(
    profile: &Profile,
    api_flag: &Option<String>,
    token: &Option<String>,
    name: &str,
    json: bool,
) -> Result<()> {
    let client = api_client(token).await;
    let api = crate::config::resolve_api(api_flag, profile);
    let base = api.trim_end_matches('/');

    eprintln!("Thawing memory snapshot '{}' (same VM id)...", name);

    let resp_body = send_text(
        client.post(format!("{}/api/snapshots/{}/thaw", base, name)),
        "thaw",
    )
    .await?;
    if json {
        println!("{}", resp_body);
        return Ok(());
    }
    let resp: SpawnResponse =
        serde_json::from_str(&resp_body).context("failed to parse thaw response")?;

    eprintln!("\x1b[1;32mVM:\x1b[0m           {}", resp.id);
    if let Some(ticket) = resp.ticket.as_deref() {
        println!("{}", ticket);
    }
    Ok(())
}

pub async fn cmd_snapshot_rm(
    profile: &Profile,
    api_flag: &Option<String>,
    token: &Option<String>,
    name: &str,
    json: bool,
) -> Result<()> {
    let client = api_client(token).await;
    let api = crate::config::resolve_api(api_flag, profile);
    let base = api.trim_end_matches('/');

    let body = send_text(
        client.delete(format!("{}/api/snapshots/{}", base, name)),
        "snapshot delete",
    )
    .await?;
    if json {
        println!("{}", body);
    } else {
        eprintln!("Deleted snapshot {}", name);
    }
    Ok(())
}

pub async fn cmd_url(
    profile: &Profile,
    api_flag: &Option<String>,
    token: &Option<String>,
    id_or_ticket: &str,
    port: Option<u16>,
) -> Result<()> {
    let client = api_client(token).await;
    let api = crate::config::resolve_api(api_flag, profile);
    let base = api.trim_end_matches('/');

    let id = resolve_vm_id(&client, base, id_or_ticket).await?;

    let resp: VmInfo = client
        .get(format!("{}/api/vms/{}", base, &id))
        .send()
        .await
        .context("failed to fetch VM info")?
        .error_for_status()
        .context("VM info request failed")?
        .json()
        .await
        .context("failed to parse VM info response")?;

    match resp.web_url {
        Some(url) => {
            if let Some(p) = port {
                // Insert port suffix before the domain: https://<ticket>-<port>.<domain>
                // The web_url is https://<ticket>.<domain>, so insert -<port> before the first dot
                if let Some(dot_pos) = url.find('.') {
                    println!("{}-{}{}", &url[..dot_pos], p, &url[dot_pos..]);
                } else {
                    println!("{}", url);
                }
            } else {
                println!("{}", url);
            }
        }
        None => {
            anyhow::bail!(
                "VM {} does not have Iroh enabled (no web URL available)",
                id
            );
        }
    }

    Ok(())
}

async fn cmd_spawn_target(
    profile: &Profile,
    api_flag: &Option<String>,
    token: &Option<String>,
    owner: &Option<String>,
    name: &str,
    path: &str,
    dry_run: bool,
    memory_override: &Option<u32>,
    snapshot_override: &Option<String>,
    base_override: &Option<String>,
) -> Result<()> {
    if operator_socket().is_some() {
        anyhow::bail!(
            "mj spawn --target uses the configured API. Unset MJOLNIR_OPERATOR_SOCKET, or spawn without --target and pass --owner"
        );
    }
    let dev = crate::dev_manifest::load(std::path::Path::new(path), name)?;
    eprintln!(
        "target {name}: {} memory={} port={} sign={}",
        dev.snapshot
            .as_deref()
            .or(dev.base.as_deref())
            .unwrap_or("?"),
        dev.memory_mb,
        dev.port,
        dev.git_sign
    );
    if dry_run {
        println!("{}", crate::dev_manifest::start_script(name, &dev));
        return Ok(());
    }

    let client = api_client(token).await;
    let api = crate::config::resolve_api(api_flag, profile);
    let base = api.trim_end_matches('/');
    if let Some(existing) = find_target_vm(&client, base, name).await? {
        eprintln!("reusing {name} VM {} (already running)", existing.id);
        return finish_target(
            &client,
            base,
            &existing.id,
            existing.web_url,
            existing.ticket,
            name,
            &dev,
        )
        .await;
    }

    let ssh_public_key = crate::config::resolve_ssh_key_path().and_then(|key_path| {
        crate::config::read_ssh_public_key(profile).map(|ssh_key| {
            eprintln!("Using SSH key: {}", key_path);
            ssh_key
        })
    });
    let mut metadata = serde_json::Map::new();
    metadata.insert("role".into(), serde_json::json!(name));
    if let Some(remote) = &dev.git_remote {
        metadata.insert("git_remote".into(), serde_json::json!(remote));
    }

    let snapshot = snapshot_override.clone().or(dev.snapshot.clone());
    let base_image = if snapshot.is_some() {
        None
    } else {
        base_override.clone().or(dev.base.clone())
    };
    let opts = SpawnOptions {
        memory_mb: Some(memory_override.unwrap_or(dev.memory_mb)),
        snapshot,
        base_image,
        ssh_public_key,
        preserve_iroh_key: Some(dev.preserve_iroh_key),
        git_signing: Some(dev.git_sign),
        metadata: Some(metadata),
        owner_id: owner.clone(),
        ..SpawnOptions::default()
    };

    eprintln!("Spawning target {name}...");
    let mut req = client
        .post(format!("{}/api/vms", base))
        .json(&spawn_body(&opts));
    if let Some(owner_id) = owner {
        req = req.header("X-Owner-Id", owner_id);
    }
    let spawned = req.send().await.context("failed to send spawn request")?;
    if spawned.status() == reqwest::StatusCode::CONFLICT {
        let body: serde_json::Value = spawned.json().await.context("409 body")?;
        let id = body["vm_id"]
            .as_str()
            .context("iroh_identity_in_use missing vm_id")?
            .to_string();
        eprintln!("reusing {name} VM {id} (Iroh identity already live)");
        let url = body
            .get("web_url")
            .and_then(|v| v.as_str())
            .map(str::to_string);
        let ticket = body
            .get("ticket")
            .and_then(|v| v.as_str())
            .map(str::to_string);
        return finish_target(&client, base, &id, url, ticket, name, &dev).await;
    }
    let spawned = spawned.error_for_status().context("spawn request failed")?;
    let resp: SpawnResponse = spawned
        .json()
        .await
        .context("failed to parse spawn response")?;
    eprintln!("\x1b[1;32mVM:\x1b[0m           {}", resp.id);
    if resp.shell_ready != Some(true) {
        eprintln!("Waiting for shell...");
        let _ = await_pty(&client, base, &resp.id, 120_000).await?;
    }
    finish_target(
        &client,
        base,
        &resp.id,
        resp.web_url,
        resp.ticket,
        name,
        &dev,
    )
    .await
}

/// `udp 192.0.2.7:20001 -> 10.200.3.4:4433`, one line per published port.
fn published_port_lines(ports: &[PublishedPort], guest_ip: Option<&str>) -> Vec<String> {
    ports
        .iter()
        .map(|p| {
            format!(
                "{} {}:{} -> {}:{}",
                p.protocol,
                p.host_ip.as_deref().unwrap_or("<no public address>"),
                p.host_port,
                guest_ip.unwrap_or("guest"),
                p.guest_port
            )
        })
        .collect()
}

fn spawn_body(opts: &SpawnOptions) -> serde_json::Value {
    let mut body = serde_json::json!({});
    if let Some(key) = &opts.ssh_public_key {
        body["ssh_public_key"] = serde_json::json!(key);
    }
    if let Some(memory) = opts.memory_mb {
        body["memory_mb"] = serde_json::json!(memory);
    }
    if let Some(snap) = &opts.snapshot {
        body["snapshot"] = serde_json::json!(snap);
    }
    if let Some(base_image) = &opts.base_image {
        body["base_image"] = serde_json::json!(base_image);
    }
    if let Some(kind) = &opts.kind {
        body["kind"] = serde_json::json!(kind);
    }
    if let Some(kernel) = &opts.kernel {
        body["kernel"] = serde_json::json!(kernel);
    }
    if let Some(key) = &opts.entity_key {
        body["entity_key"] = serde_json::json!(key);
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
        body["preserve_iroh_key"] = serde_json::json!(preserve);
    }
    if let Some(sign) = opts.git_signing {
        body["git_signing"] = serde_json::json!(sign);
    }
    if let Some(metadata) = &opts.metadata {
        body["metadata"] = serde_json::Value::Object(metadata.clone());
    }
    body
}

struct ListedVm {
    id: String,
    web_url: Option<String>,
    ticket: Option<String>,
}

async fn find_target_vm(
    client: &reqwest::Client,
    base: &str,
    name: &str,
) -> Result<Option<ListedVm>> {
    let resp = client
        .get(format!("{}/api/vms", base))
        .query(&[("metadata.role", name)])
        .send()
        .await
        .context("list VMs")?
        .error_for_status()
        .context("list VMs failed")?;
    let body: serde_json::Value = resp.json().await.context("list VMs body")?;
    let Some(vms) = body["vms"].as_array() else {
        return Ok(None);
    };
    let Some(vm) = vms.iter().find(|vm| vm["state"] == "running") else {
        return Ok(None);
    };
    Ok(Some(ListedVm {
        id: vm["id"].as_str().unwrap_or_default().to_string(),
        web_url: vm["web_url"].as_str().map(str::to_string),
        ticket: vm["ticket"].as_str().map(str::to_string),
    }))
}

async fn finish_target(
    client: &reqwest::Client,
    base: &str,
    id: &str,
    web_url: Option<String>,
    ticket: Option<String>,
    name: &str,
    dev: &crate::dev_manifest::DevTarget,
) -> Result<()> {
    let script = crate::dev_manifest::start_script(name, dev);
    let exec_resp: ExecResponse = client
        .post(format!("{}/api/vms/{}/exec", base, id))
        .json(&serde_json::json!({ "command": script }))
        .send()
        .await
        .context("failed to start target command")?
        .error_for_status()
        .context("target start exec failed")?
        .json()
        .await
        .context("failed to parse target start response")?;
    if let Some(output) = &exec_resp.output {
        eprint!("{output}");
    }
    if let Some(url) = web_url {
        println!("{url}");
    } else if let Some(ticket) = ticket.as_deref() {
        println!("https://{ticket}.vm.worldtree.network");
    }
    Ok(())
}

pub async fn cmd_exec(
    profile: &Profile,
    api_flag: &Option<String>,
    token: &Option<String>,
    id_or_ticket: &str,
    cmd: &str,
) -> Result<()> {
    let client = api_client(token).await;
    let api = crate::config::resolve_api(api_flag, profile);
    let base = api.trim_end_matches('/');

    let id = resolve_vm_id(&client, base, id_or_ticket)
        .await
        .context("failed to resolve VM ID")?;

    let resp: ExecResponse = client
        .post(format!("{}/api/vms/{}/exec", base, &id))
        .json(&serde_json::json!({ "command": cmd }))
        .send()
        .await
        .context("failed to send exec request")?
        .error_for_status()
        .context("exec request failed")?
        .json()
        .await
        .context("failed to parse exec response")?;

    if let Some(output) = resp.output {
        print!("{}", output);
        return Ok(());
    }

    if let Some(code) = resp.exit_code {
        if let Some(stderr) = resp.stderr {
            eprint!("{}", stderr);
        }
        std::process::exit(code);
    }

    Ok(())
}

// --- Health / doctor ---

fn paint_state(state: &str) -> &'static str {
    match state {
        "ok" => "\x1b[32mok\x1b[0m",
        // Neither of these is a fault: the VM is doing something we asked, or
        // is still coming up. Rendering them as a bare "?" read as broken.
        "busy" => "\x1b[36mbusy\x1b[0m",
        "booting" => "\x1b[36mbooting\x1b[0m",
        "degraded" => "\x1b[33mdegraded\x1b[0m",
        "dead" => "\x1b[31mdead\x1b[0m",
        _ => "\x1b[90m?\x1b[0m",
    }
}

/// `mj doctor <id>` — probe a VM's health ladder (L0..); with `--fix`, heal
/// degraded/dead checks up to `max_level` (default 2). Read-only without --fix.
/// Exits non-zero if the VM is not fully healthy after the run.
pub async fn cmd_doctor(
    profile: &Profile,
    api_flag: &Option<String>,
    token: &Option<String>,
    id_or_ticket: &str,
    fix: bool,
    max_level: Option<u32>,
    json: bool,
) -> Result<()> {
    let client = api_client(token).await;
    let api = crate::config::resolve_api(api_flag, profile);
    let base = api.trim_end_matches('/');

    let id = resolve_vm_id(&client, base, id_or_ticket).await?;

    let body = if fix {
        send_text(
            client
                .post(format!("{}/api/vms/{}/heal", base, &id))
                .json(&serde_json::json!({ "max_level": max_level.unwrap_or(2) })),
            "heal",
        )
        .await?
    } else {
        send_text(
            client.get(format!("{}/api/vms/{}/health", base, &id)),
            "health",
        )
        .await?
    };

    if json {
        println!("{}", body);
        let report: HealthReport = serde_json::from_str(&body)?;
        if report.overall != "ok" {
            std::process::exit(1);
        }
        return Ok(());
    }

    let report: HealthReport =
        serde_json::from_str(&body).context("failed to parse health report")?;

    println!("VM {}  —  {}", id, paint_state(&report.overall));
    println!("───────────────────────────────────────────────────────");
    for c in &report.checks {
        let mut line = format!(
            "  L{} {:<20} {}",
            c.level,
            c.name,
            paint_state(&c.status.state)
        );
        if let Some(r) = &c.status.reason {
            line.push_str(&format!("  ({})", r));
        }
        if let Some(a) = &c.action {
            line.push_str(&format!("  → {}", a));
        }
        println!("{}", line);
    }

    // mjolnir-3v2: shown regardless of `overall` — a failed managed-secrets
    // unlock does not fail any check above (deliberately, to avoid driving
    // auto-heal), so this is the only place an operator running `mj doctor`
    // sees it.
    if let Some(f) = &report.secrets_unlock_failed {
        println!("───────────────────────────────────────────────────────");
        println!(
            "  \x1b[33msecrets unlock failed\x1b[0m  reason={}  at={}",
            f.reason, f.at
        );
        println!("  VM is running WITHOUT its managed secrets. Re-unlock deliberately.");
    }

    if report.overall != "ok" {
        std::process::exit(1);
    }
    Ok(())
}

/// `mj doctor` (no id) — check API reachability + host health (KVM, vsock,
/// IP forwarding, BTRFS mount, ...); with `--fix`, run the host heal.
pub async fn cmd_doctor_host(
    profile: &Profile,
    api_flag: &Option<String>,
    token: &Option<String>,
    fix: bool,
    json: bool,
) -> Result<()> {
    let client = api_client(token).await;
    let api = crate::config::resolve_api(api_flag, profile);
    let base = api.trim_end_matches('/');

    let api_body = send_text(client.get(format!("{}/api/health", base)), "API health").await?;
    let host_body = if fix {
        send_text(
            client.post(format!("{}/api/health/host/heal", base)),
            "host heal",
        )
        .await?
    } else {
        send_text(
            client.get(format!("{}/api/health/host", base)),
            "host health",
        )
        .await?
    };

    if json {
        let combined = serde_json::json!({
            "api": serde_json::from_str::<serde_json::Value>(&api_body)?,
            "host": serde_json::from_str::<serde_json::Value>(&host_body)?,
        });
        println!("{}", serde_json::to_string_pretty(&combined)?);
        let host: HostHealth = serde_json::from_str(&host_body)?;
        if host.overall != "ok" {
            std::process::exit(1);
        }
        return Ok(());
    }

    let host: HostHealth =
        serde_json::from_str(&host_body).context("failed to parse host health")?;

    println!("API {}  —  reachable ({})", paint_state("ok"), base);
    println!("Host  —  {}", paint_state(&host.overall));
    println!("───────────────────────────────────────────────────────");
    for c in &host.checks {
        let mut line = format!("  {:<24} {}", c.name, paint_state(&c.status.state));
        if let Some(d) = &c.detail {
            line.push_str(&format!("  ({})", d));
        }
        if let Some(r) = &c.status.reason {
            line.push_str(&format!("  ({})", r));
        }
        println!("{}", line);
    }

    if host.overall != "ok" {
        std::process::exit(1);
    }
    Ok(())
}

/// `mj message [--id <producer-id>] <id> <json>` — deliver a JSON payload
/// into a VM; wakes a dormant VM if it is parked. A producer `--id` makes
/// retries duplicate-safe (host 200 `duplicate`).
async fn cmd_unikernel_message(
    profile: &Profile,
    api_flag: &Option<String>,
    token: &Option<String>,
    id_or_ticket: &str,
    program_path: &str,
    producer_id: Option<&str>,
    budget: u64,
    json: bool,
) -> Result<()> {
    let bytes =
        std::fs::read(program_path).with_context(|| format!("read program {}", program_path))?;
    let client = api_client(token).await;
    let api = crate::config::resolve_api(api_flag, profile);
    let base = api.trim_end_matches('/');
    let id = resolve_vm_id(&client, base, id_or_ticket).await?;
    let mut req_body = serde_json::json!({
        "program_b64": base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &bytes),
        "budget": budget,
    });
    if let Some(pid) = producer_id {
        req_body["id"] = serde_json::Value::String(pid.to_string());
    }
    let body = send_text(
        client
            .post(format!("{}/api/vms/{}/messages", base, &id))
            .json(&req_body),
        "message",
    )
    .await?;
    let parsed: serde_json::Value = serde_json::from_str(&body).context("message response")?;
    if parsed.get("error").is_some()
        && parsed.get("transport_status").and_then(|v| v.as_i64()) != Some(0)
        && parsed.get("ok").and_then(|v| v.as_bool()) != Some(true)
    {
        anyhow::bail!(
            "{}",
            parsed["error"]
                .as_str()
                .unwrap_or("unikernel message failed")
        );
    }
    let reply = parsed
        .get("reply_b64")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let raw = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, reply)
        .context("reply_b64")?;
    if json {
        println!("{}", body);
    } else {
        std::io::Write::write_all(&mut std::io::stdout(), &raw)?;
        if let Some(line) = outcome_line(&parsed) {
            eprintln!("{line}");
        }
    }
    Ok(())
}

/// The stderr line for a reply that did not end in a value: the run's
/// outcome by name (`budget`, `space`, ...). Stdout keeps only the bytes.
fn outcome_line(parsed: &serde_json::Value) -> Option<String> {
    match parsed.get("outcome").and_then(|v| v.as_str()) {
        Some("value") | None => None,
        Some(name) => Some(format!("mj: outcome {name}")),
    }
}

async fn cmd_unikernel_message_operator(
    sock: &str,
    owner: &Option<String>,
    id: &str,
    program_path: &str,
    producer_id: Option<&str>,
    budget: u64,
    json: bool,
) -> Result<()> {
    let owner_id = owner.as_deref().context(
        "operator message requires --owner (canonical base58 XID). The operator principal is not an account",
    )?;
    let bytes =
        std::fs::read(program_path).with_context(|| format!("read program {}", program_path))?;
    let mut req_body = serde_json::json!({
        "program_b64": base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &bytes),
        "budget": budget,
    });
    if let Some(pid) = producer_id {
        req_body["id"] = serde_json::Value::String(pid.to_string());
    }
    let body = curl_operator(
        sock,
        "POST",
        &format!("/api/vms/{id}/messages"),
        owner_id,
        Some(&req_body),
    )
    .await?;
    let parsed: serde_json::Value = serde_json::from_str(&body).context("message response")?;
    if parsed.get("error").is_some()
        && parsed.get("transport_status").and_then(|v| v.as_i64()) != Some(0)
        && parsed.get("ok").and_then(|v| v.as_bool()) != Some(true)
    {
        anyhow::bail!(
            "{}",
            parsed["error"]
                .as_str()
                .unwrap_or("unikernel message failed")
        );
    }
    let reply = parsed
        .get("reply_b64")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let raw = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, reply)
        .context("reply_b64")?;
    if json {
        println!("{}", body);
    } else {
        std::io::Write::write_all(&mut std::io::stdout(), &raw)?;
        if let Some(line) = outcome_line(&parsed) {
            eprintln!("{line}");
        }
    }
    Ok(())
}

pub async fn cmd_message(
    profile: &Profile,
    api_flag: &Option<String>,
    token: &Option<String>,
    owner: &Option<String>,
    id_or_ticket: &str,
    payload: &str,
    producer_id: Option<&str>,
    budget: Option<u64>,
    json: bool,
) -> Result<()> {
    if let Some(budget) = budget {
        if let Some(sock) = operator_socket() {
            return cmd_unikernel_message_operator(
                &sock,
                owner,
                id_or_ticket,
                payload,
                producer_id,
                budget,
                json,
            )
            .await;
        }
        return cmd_unikernel_message(
            profile,
            api_flag,
            token,
            id_or_ticket,
            payload,
            producer_id,
            budget,
            json,
        )
        .await;
    }
    if let Some(sock) = operator_socket() {
        let owner_id = owner.as_deref().context(
            "operator message requires --owner (canonical base58 XID). The operator principal is not an account",
        )?;
        let payload_value: serde_json::Value =
            serde_json::from_str(payload).context("payload must be valid JSON")?;
        let mut req_body = serde_json::json!({ "payload": payload_value });
        if let Some(pid) = producer_id {
            req_body["id"] = serde_json::Value::String(pid.to_string());
        }
        let body = curl_operator(
            &sock,
            "POST",
            &format!("/api/vms/{id_or_ticket}/messages"),
            owner_id,
            Some(&req_body),
        )
        .await?;
        if json {
            println!("{}", body);
        } else {
            eprintln!("Accepted message for {}", id_or_ticket);
        }
        return Ok(());
    }
    let payload_value: serde_json::Value =
        serde_json::from_str(payload).context("payload must be valid JSON")?;

    let client = api_client(token).await;
    let api = crate::config::resolve_api(api_flag, profile);
    let base = api.trim_end_matches('/');

    let id = resolve_vm_id(&client, base, id_or_ticket).await?;

    let mut req_body = serde_json::json!({ "payload": payload_value });
    if let Some(pid) = producer_id {
        req_body["id"] = serde_json::Value::String(pid.to_string());
    }

    let body = send_text(
        client
            .post(format!("{}/api/vms/{}/messages", base, &id))
            .json(&req_body),
        "message",
    )
    .await?;

    if json {
        println!("{}", body);
    } else {
        let parsed: serde_json::Value =
            serde_json::from_str(&body).unwrap_or(serde_json::Value::Null);
        let mid = parsed
            .get("message_id")
            .and_then(|v| v.as_str())
            .unwrap_or("?");
        let status = parsed
            .get("status")
            .and_then(|v| v.as_str())
            .unwrap_or("queued");
        eprintln!("Accepted message {} for {} ({})", mid, id, status);
    }
    Ok(())
}

/// `mj ticket get <id>` — fetch a VM's connection ticket; with `--wait`,
/// block until the PTY is ready first (the await-pty path).
pub async fn cmd_ticket_get(
    profile: &Profile,
    api_flag: &Option<String>,
    token: &Option<String>,
    id_or_ticket: &str,
    wait: bool,
    timeout: Option<u64>,
    json: bool,
) -> Result<()> {
    let client = api_client(token).await;
    let api = crate::config::resolve_api(api_flag, profile);
    let base = api.trim_end_matches('/');

    let id = resolve_vm_id(&client, base, id_or_ticket).await?;

    let body = if wait {
        send_text(
            client
                .post(format!("{}/api/vms/{}/await-pty", base, &id))
                .json(&serde_json::json!({ "timeout": timeout.unwrap_or(30000) })),
            "await-pty",
        )
        .await?
    } else {
        send_text(
            client.get(format!("{}/api/vms/{}/ticket", base, &id)),
            "ticket",
        )
        .await?
    };

    if json {
        println!("{}", body);
        return Ok(());
    }
    let tr: TicketResponse =
        serde_json::from_str(&body).context("failed to parse ticket response")?;
    println!("{}", tr.ticket);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::metadata_query;
    use super::{VmConfig, VmInfo};

    #[test]
    fn builds_prefixed_pairs_in_order() {
        let filters = vec!["app=buzz".to_string(), "id=aaa".to_string()];
        let got = metadata_query(&filters).unwrap();
        assert_eq!(
            got,
            vec![
                ("metadata.app".to_string(), "buzz".to_string()),
                ("metadata.id".to_string(), "aaa".to_string()),
            ]
        );
    }

    #[test]
    fn no_filters_is_an_empty_query_not_an_error() {
        assert!(metadata_query(&[]).unwrap().is_empty());
    }

    #[test]
    fn a_value_may_contain_equals_signs() {
        // Only the first `=` separates; base64-ish values survive intact.
        let got = metadata_query(&["k=a=b=c".to_string()]).unwrap();
        assert_eq!(got, vec![("metadata.k".to_string(), "a=b=c".to_string())]);
    }

    #[test]
    fn an_empty_value_is_allowed() {
        let got = metadata_query(&["k=".to_string()]).unwrap();
        assert_eq!(got, vec![("metadata.k".to_string(), String::new())]);
    }

    #[test]
    fn a_malformed_filter_is_an_error_not_a_dropped_selector() {
        // Silently ignoring this would WIDEN a `mj list --filter ... | xargs mj kill`
        // pipeline from "my VMs" to "every VM". Fail loudly.
        assert!(metadata_query(&["nokey".to_string()]).is_err());
        assert!(metadata_query(&["=value".to_string()]).is_err());
    }

    #[tokio::test]
    async fn spawn_rejects_both_snapshot_and_base_before_touching_the_network() {
        // --snapshot and --base name disjoint namespaces (@snapshots/ vs @base/);
        // silently preferring one would spawn from the wrong image. This must
        // fail fast, before any client/API resolution — no server needed to
        // exercise it. clap's `conflicts_with` also catches this at parse time,
        // but cmd_spawn is a public fn other callers (tests, MCP, etc.) can
        // invoke directly, so it needs to guard itself too.
        let profile = crate::config::Profile::default();
        let result = super::cmd_spawn(
            &profile,
            &None,
            &None,
            &None,
            false,
            &None,
            &Some("my-snapshot".to_string()),
            &Some("my-base-image".to_string()),
            None,
            ".",
            false,
            None,
            None,
            None,
            &[],
            None,
            &[],
            &crate::VolumeMount::default(),
            &crate::microkernel::MkFlags {
                base: None,
                kind: None,
                runtime: None,
                command: None,
                files: &[],
                port: None,
                memory_mb: None,
                env: &[],
                path: ".",
            },
        )
        .await;
        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("mutually exclusive"));
    }

    #[test]
    fn outcome_line_names_every_outcome_but_value() {
        let o = |v: serde_json::Value| super::outcome_line(&v);
        assert_eq!(o(serde_json::json!({"outcome": "value"})), None);
        assert_eq!(o(serde_json::json!({})), None);
        assert_eq!(
            o(serde_json::json!({"outcome": "space"})).as_deref(),
            Some("mj: outcome space")
        );
        assert_eq!(
            o(serde_json::json!({"outcome": "budget"})).as_deref(),
            Some("mj: outcome budget")
        );
    }

    #[test]
    fn spawn_body_carries_space() {
        let opts = super::SpawnOptions {
            kind: Some("unikernel".into()),
            space: Some(100_000),
            ..super::SpawnOptions::default()
        };
        assert_eq!(super::spawn_body(&opts)["space"], 100_000);
        assert!(super::spawn_body(&super::SpawnOptions::default())
            .get("space")
            .is_none());
    }

    #[test]
    fn publish_udp_reaches_the_operator_spawn_body() {
        let opts = super::SpawnOptions {
            published_ports: vec!["20001:4433".parse().unwrap(), "20002".parse().unwrap()],
            ..Default::default()
        };
        assert_eq!(
            super::spawn_body(&opts)["published_ports"],
            serde_json::json!([
                {"protocol": "udp", "host_port": 20001, "guest_port": 4433},
                {"protocol": "udp", "host_port": 20002, "guest_port": 20002}
            ])
        );
        // Unset: the field is absent, so an older host sees the body it always saw.
        let plain = super::spawn_body(&super::SpawnOptions::default());
        assert!(plain.get("published_ports").is_none());
    }

    #[test]
    fn entity_key_and_allow_reach_the_spawn_body() {
        let opts = super::SpawnOptions {
            kind: Some("unikernel".into()),
            entity_key: Some(crate::entity::base58(&[0x11; 32])),
            allow: vec!["6mUFfKo4KPLqjeAVqthhCZB82jgWjbo3RPJAAWdTynq1".into()],
            ..Default::default()
        };
        let body = super::spawn_body(&opts);
        assert_eq!(
            body["entity_key"],
            serde_json::json!(crate::entity::base58(&[0x11; 32]))
        );
        assert_eq!(
            body["allow"],
            serde_json::json!(["6mUFfKo4KPLqjeAVqthhCZB82jgWjbo3RPJAAWdTynq1"])
        );
        assert!(body.get("peer_pin").is_none());
        let plain = super::spawn_body(&super::SpawnOptions::default());
        assert!(plain.get("entity_key").is_none() && plain.get("allow").is_none());
    }

    #[test]
    fn info_lists_published_ports() {
        let info: super::VmInfo = serde_json::from_str(
            r#"{"id":"a","state":"running","guest_ip":"10.200.3.4",
                "published_ports":[{"protocol":"udp","host_port":20001,"guest_port":4433,"host_ip":"192.0.2.7"},
                                   {"host_port":20002,"guest_port":20002,"host_ip":null}]}"#,
        )
        .unwrap();
        assert_eq!(
            super::published_port_lines(&info.published_ports, info.guest_ip.as_deref()),
            vec![
                "udp 192.0.2.7:20001 -> 10.200.3.4:4433",
                "udp <no public address>:20002 -> 10.200.3.4:20002"
            ]
        );
        // A host that predates the field.
        let old: super::VmInfo = serde_json::from_str(r#"{"id":"a","state":"running"}"#).unwrap();
        assert!(old.published_ports.is_empty());
    }

    fn sample_vm_info(config: Option<VmConfig>, boot_time: Option<i64>) -> VmInfo {
        VmInfo {
            id: "3f9e2b1c-0000-0000-0000-000000000001".to_string(),
            state: "running".to_string(),
            ticket: None,
            guest_ip: None,
            shell_ready: None,
            web_url: None,
            iroh_node_id: None,
            config,
            boot_time,
            rootfs_bytes: None,
            published_ports: Vec::new(),
        }
    }

    #[test]
    fn kill_target_lines_shows_snapshot_when_spawned_from_one() {
        let info = sample_vm_info(
            Some(VmConfig {
                vcpu_count: 2,
                mem_size_mib: 512,
                base_image: "arch".to_string(),
                snapshot: Some("nightly-2026-08-11".to_string()),
                rootfs_size_mb: None,
            }),
            Some(1_755_000_000),
        );
        let lines = super::kill_target_lines(&info);
        assert_eq!(lines[0], "Killing 3f9e2b1c-0000-0000-0000-000000000001");
        assert!(lines
            .iter()
            .any(|l| l.contains("from snapshot:") && l.contains("nightly-2026-08-11")));
        assert!(!lines.iter().any(|l| l.contains("from base image:")));
        assert!(lines.iter().any(|l| l.contains("booted at:")));
    }

    #[test]
    fn kill_target_lines_shows_base_image_when_no_snapshot() {
        let info = sample_vm_info(
            Some(VmConfig {
                vcpu_count: 2,
                mem_size_mib: 512,
                base_image: "ubuntu-24.04".to_string(),
                snapshot: None,
                rootfs_size_mb: None,
            }),
            None,
        );
        let lines = super::kill_target_lines(&info);
        assert!(lines
            .iter()
            .any(|l| l.contains("from base image:") && l.contains("ubuntu-24.04")));
        assert!(!lines.iter().any(|l| l.contains("from snapshot:")));
        assert!(!lines.iter().any(|l| l.contains("boot time:")));
    }

    #[test]
    fn kill_target_lines_degrades_to_bare_id_when_config_unknown() {
        // fetch_info can succeed but return a VM record with no config (e.g.
        // mid-boot); the id line must still be present and nothing panics on
        // the missing fields.
        let info = sample_vm_info(None, None);
        let lines = super::kill_target_lines(&info);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0], "Killing 3f9e2b1c-0000-0000-0000-000000000001");
    }

    #[test]
    fn bases_show_kind_and_alias_pin() {
        let body = r#"{"base_images":[
            {"name":"ubuntu-24.04","status":"declared","present":true,"default":true,"kind":"linux","target":null},
            {"name":"bun-microkernel","status":"declared","present":true,"default":false,"kind":"bun-microkernel","target":"bun-microkernel-1.4.5-20261208"},
            {"name":"bun-microkernel-1.4.5-20261208","status":"archived","present":true,"default":false,"kind":"bun-microkernel"},
            {"name":"old","status":"unmanaged","present":true,"default":false}
        ]}"#;
        let resp: super::BaseImagesResponse = serde_json::from_str(body).unwrap();
        let out = super::format_bases(&resp.base_images);
        let lines: Vec<&str> = out.lines().collect();
        assert!(lines[0].starts_with("NAME"));
        assert!(lines[0].contains("KIND"));
        assert!(lines[1].starts_with("ubuntu-24.04 "));
        assert!(lines[1].contains(" linux "));
        assert!(lines[1].trim_end().ends_with("yes"));
        assert!(lines[2].starts_with("bun-microkernel -> bun-microkernel-1.4.5-20261208 "));
        assert!(lines[2].contains(" bun-microkernel "));
        assert!(lines[3].contains("archived"));
        // An older server without kind is linux.
        assert!(lines[4].starts_with("old "));
        assert!(lines[4].contains(" linux "));
    }
}
