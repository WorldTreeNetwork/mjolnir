// SPDX-License-Identifier: MIT
// Copyright (C) 2026 World Tree Network Foundation and the Mjolnir contributors

//! Mjolnir CLI — VM control plane.
//!
//! Usage:
//!   mjolnir login --api https://mjolnir.example.com   # authenticate + save API
//!   mjolnir spawn                                      # spawn a VM, print ticket
//!   mjolnir list                                       # list your VMs
//!   mjolnir connect <id|ticket>                        # shell (id→gateway, ticket→P2P)
//!   mjolnir exec <id> <cmd>                            # run a command in a VM
//!   mjolnir server status                              # show server status
//!   mjolnir config                                     # show config

mod api;
mod auth;
mod blob;
mod cert;
mod compute;
mod config;
mod connect;
mod deploy;
mod dev_manifest;
mod domain;
mod entity;
mod forge;
mod forge_tui;
mod mcp;
mod microkernel;
mod relay;
mod secrets;
mod server;
mod sites;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "mjolnir",
    about = "Mjolnir — VM control plane",
    version = env!("MJOLNIR_VERSION")
)]
struct Cli {
    /// Profile to use (from ~/.config/mjolnir/profiles.toml)
    #[arg(long, global = true, env = "MJOLNIR_PROFILE")]
    profile: Option<String>,

    /// Emit raw JSON instead of formatted output (where supported)
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Hash, verify and retrieve pinned blobs
    Blob {
        #[command(subcommand)]
        command: blob::BlobCommand,
    },
    /// Plan and manage signed publications
    Publish {
        #[command(subcommand)]
        command: blob::PublishCommand,
    },
    /// Share VM-being NPU offers and run host-catalog jobs
    Compute {
        #[command(subcommand)]
        command: compute::Command,
    },
    // --- VM Operations ---
    /// Spawn a new VM
    #[command(next_help_heading = "VM Operations")]
    Spawn {
        #[command(flatten)]
        volumes: VolumeMount,
        /// Mjolnir API base URL
        #[arg(long)]
        api: Option<String>,
        /// Connect to the shell immediately after spawn
        #[arg(long)]
        connect: bool,
        /// Bearer token for API auth
        #[arg(long, env = "MJOLNIR_TOKEN")]
        token: Option<String>,
        /// Owner stamped on an operator-socket spawn (X-Owner-Id). Canonical
        /// base58 XID. The server ignores this header unless the request is
        /// the operator principal, and rejects anything that is not that spelling.
        /// Required when `MJOLNIR_OPERATOR_SOCKET` is set.
        #[arg(long)]
        owner: Option<String>,
        /// Memory allocation in MB (default: 512; 128 for bun-microkernel, at least 64)
        #[arg(long)]
        memory: Option<u32>,
        /// Spawn from a snapshot instead of base image (mutually exclusive with --base)
        #[arg(long, conflicts_with = "base")]
        snapshot: Option<String>,
        /// Spawn from a named base image under @base/ (mutually exclusive with --snapshot)
        #[arg(long, conflicts_with = "snapshot")]
        base: Option<String>,
        /// Read `[targets.NAME]` from mjolnir.toml and spawn that VM
        #[arg(long, value_name = "NAME")]
        target: Option<String>,
        /// Directory holding mjolnir.toml (--target) and, for bun-microkernel,
        /// the files to pack (default: .)
        #[arg(long, default_value = ".")]
        path: String,
        /// With --target, print the start script and do not spawn. For
        /// bun-microkernel, print the image's file list and kernel command line.
        #[arg(long)]
        dry_run: bool,
        /// Guest kind. `unikernel` boots an ELF with no rootfs and no agent.
        /// `bun-microkernel` needs a base of that kind (the default base then).
        #[arg(long)]
        kind: Option<String>,
        /// bun-microkernel: exact Bun version, bun@X.Y.Z (newest pin with it)
        #[arg(long)]
        runtime: Option<String>,
        /// bun-microkernel: entry command, `bun <file>` or `bun run <file>`
        #[arg(long)]
        command: Option<String>,
        /// bun-microkernel: extra files to pack, a glob relative to --path (repeatable)
        #[arg(long = "files", value_name = "GLOB")]
        files: Vec<String>,
        /// bun-microkernel: the port the app listens on (default 3000)
        #[arg(long)]
        port: Option<u16>,
        /// bun-microkernel: app environment, KEY=VALUE (repeatable). Values are never printed.
        #[arg(long = "env", value_name = "KEY=VALUE")]
        env: Vec<String>,
        /// Host path of the unikernel ELF. Required with --kind unikernel.
        #[arg(long)]
        kernel: Option<String>,
        /// File holding the entity's key: exactly 32 bytes, an Ed25519 seed.
        /// Required with --kind unikernel. It is sent as base58 and never
        /// printed. You make and keep this file; the host does not keep it.
        #[arg(long, value_name = "PATH")]
        entity_key_file: Option<String>,
        /// An entity name (base58) that may also call the unikernel guest,
        /// for example through a published port. Repeatable, at most 7.
        #[arg(long = "allow", value_name = "NAME")]
        allow: Vec<String>,
        /// Unikernel only: the cells each run on the guest may make. Default
        /// 4000000 (the host's limit). A run past it answers `81 07`.
        #[arg(long, value_name = "CELLS")]
        space: Option<u64>,
        /// Publish a host UDP port to the guest (kernel DNAT), repeatable:
        /// HOST, HOST:GUEST, or HOST:quic for a unikernel's QUIC port. The
        /// host must allow the port (`published_port_range`).
        #[arg(long = "publish-udp", value_name = "HOST[:GUEST]")]
        publish_udp: Vec<mjolnir_api::api::PublishUdp>,
    },
    /// List running VMs
    List {
        /// Also list dormant (parked) VMs
        #[arg(long)]
        dormant: bool,
        /// Filter by metadata, repeatable: --filter key=value. All must match.
        #[arg(long = "filter", value_name = "KEY=VALUE")]
        filter: Vec<String>,
        /// Mjolnir API base URL
        #[arg(long)]
        api: Option<String>,
        /// Bearer token for API auth
        #[arg(long, env = "MJOLNIR_TOKEN")]
        token: Option<String>,
    },
    /// Get detailed info about a VM
    Info {
        /// VM ID or ticket
        id: String,
        /// Mjolnir API base URL
        #[arg(long)]
        api: Option<String>,
        /// Bearer token for API auth
        #[arg(long, env = "MJOLNIR_TOKEN")]
        token: Option<String>,
    },
    /// Execute a command in a VM
    Exec {
        /// VM ID or ticket
        id: String,
        /// Command to execute
        cmd: String,
        /// Mjolnir API base URL
        #[arg(long)]
        api: Option<String>,
        /// Bearer token for API auth
        #[arg(long, env = "MJOLNIR_TOKEN")]
        token: Option<String>,
    },
    /// Stop and destroy a VM (or all with --all)
    Kill {
        /// VM ID or ticket
        id: Option<String>,
        /// Stop every running VM
        #[arg(long)]
        all: bool,
        /// Mjolnir API base URL
        #[arg(long)]
        api: Option<String>,
        /// Bearer token for API auth
        #[arg(long, env = "MJOLNIR_TOKEN")]
        token: Option<String>,
        /// Owner for an operator-socket kill. Canonical base58 XID.
        #[arg(long)]
        owner: Option<String>,
    },
    /// Retire a stranded VM to state=failed so it stops auto-resuming
    Retire {
        /// VM ID or ticket
        id: String,
        /// Mjolnir API base URL
        #[arg(long)]
        api: Option<String>,
        /// Bearer token for API auth
        #[arg(long, env = "MJOLNIR_TOKEN")]
        token: Option<String>,
    },
    /// Revive a failed VM back to running so Reconcile resumes it
    Revive {
        /// VM ID or ticket
        id: String,
        /// Mjolnir API base URL
        #[arg(long)]
        api: Option<String>,
        /// Bearer token for API auth
        #[arg(long, env = "MJOLNIR_TOKEN")]
        token: Option<String>,
    },
    /// Reboot a running VM's guest in place and re-attach (recovers a wedged guest)
    #[command(visible_alias = "restart")]
    Reboot {
        /// VM ID or ticket
        id: String,
        /// Mjolnir API base URL
        #[arg(long)]
        api: Option<String>,
        /// Bearer token for API auth
        #[arg(long, env = "MJOLNIR_TOKEN")]
        token: Option<String>,
    },
    /// Permanently dispose of a failed VM (soft-delete rootfs to @trash)
    Forget {
        /// VM ID or ticket
        id: String,
        /// Mjolnir API base URL
        #[arg(long)]
        api: Option<String>,
        /// Bearer token for API auth
        #[arg(long, env = "MJOLNIR_TOKEN")]
        token: Option<String>,
    },
    /// Park a running VM to a named memory snapshot. The VM STOPS — this is
    /// not a checkpoint of a VM that keeps serving. Use `snapshot create` for
    /// a filesystem snapshot that leaves the VM running.
    Freeze {
        /// VM ID or ticket
        id: String,
        /// Snapshot name
        name: String,
        /// Mjolnir API base URL
        #[arg(long)]
        api: Option<String>,
        /// Bearer token for API auth
        #[arg(long, env = "MJOLNIR_TOKEN")]
        token: Option<String>,
    },
    /// Restore a parked VM from a memory snapshot (same VM id)
    Thaw {
        /// Memory snapshot name
        name: String,
        /// Mjolnir API base URL
        #[arg(long)]
        api: Option<String>,
        /// Bearer token for API auth
        #[arg(long, env = "MJOLNIR_TOKEN")]
        token: Option<String>,
    },
    /// Send a JSON payload into a VM (wakes a dormant VM)
    Message {
        /// VM ID or ticket
        id: String,
        /// JSON payload, or a program file when --budget is set.
        payload: String,
        /// Step budget. Selects the unikernel program-file form of this command.
        #[arg(long)]
        budget: Option<u64>,
        /// Producer message id. Same id retried is a host duplicate, not a second turn.
        #[arg(long = "id")]
        message_id: Option<String>,
        /// Mjolnir API base URL
        #[arg(long)]
        api: Option<String>,
        /// Bearer token for API auth
        #[arg(long, env = "MJOLNIR_TOKEN")]
        token: Option<String>,
        /// Owner for an operator-socket message. Canonical base58 XID.
        #[arg(long)]
        owner: Option<String>,
    },
    /// Diagnose VM/host health; --fix to repair
    Doctor {
        /// VM ID or ticket (omit to check API + host)
        id: Option<String>,
        /// Repair degraded/dead checks (heal)
        #[arg(long)]
        fix: bool,
        /// Cap the heal level (VM only; default 2)
        #[arg(long)]
        max_level: Option<u32>,
        /// Mjolnir API base URL
        #[arg(long)]
        api: Option<String>,
        /// Bearer token for API auth
        #[arg(long, env = "MJOLNIR_TOKEN")]
        token: Option<String>,
    },
    // --- Connections ---
    /// Open an interactive shell (VM id → gateway WebSocket, ticket → P2P)
    #[command(next_help_heading = "Connections")]
    Connect {
        /// VM ID or ticket
        target: String,
        /// Force a direct peer-to-peer (Iroh) connection even for a VM id
        #[arg(long)]
        p2p: bool,
        /// Attach to a named tmux session inside the VM
        #[arg(long)]
        session: Option<String>,
        /// Exit on WebSocket drop instead of retrying with backoff
        #[arg(long)]
        no_reconnect: bool,
        /// Relay URL hint (P2P only)
        #[arg(long)]
        relay: Option<String>,
        /// Direct IP hint(s) for hole-punching (P2P only; ip:port, repeatable)
        #[arg(long)]
        ip: Vec<String>,
        /// Mjolnir API base URL
        #[arg(long)]
        api: Option<String>,
        /// Bearer token for API auth
        #[arg(long, env = "MJOLNIR_TOKEN")]
        token: Option<String>,
    },
    /// Hidden: exec system ssh with `mj proxy` as ProxyCommand.
    /// Prefer `mj connect`. For scp/sftp/VS Code, use `mj proxy` as ProxyCommand.
    #[command(hide = true)]
    Ssh {
        /// VM ID or ticket
        target: String,
        /// SSH user (default: root)
        #[arg(long, default_value = "root")]
        user: String,
        /// Relay URL hint
        #[arg(long)]
        relay: Option<String>,
        /// Direct IP hint(s)
        #[arg(long)]
        ip: Vec<String>,
        /// Mjolnir API base URL
        #[arg(long)]
        api: Option<String>,
        /// Bearer token for API auth
        #[arg(long, env = "MJOLNIR_TOKEN")]
        token: Option<String>,
        /// Extra args passed to ssh
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        ssh_args: Vec<String>,
    },
    /// TCP proxy to a VM over the Iroh tunnel (for ssh ProxyCommand)
    Proxy {
        /// VM ID or ticket
        target: String,
        /// Target port on the guest (default: 22)
        #[arg(long, default_value = "22")]
        port: u16,
        /// Relay URL hint
        #[arg(long)]
        relay: Option<String>,
        /// Direct IP hint(s)
        #[arg(long)]
        ip: Vec<String>,
        /// Mjolnir API base URL
        #[arg(long)]
        api: Option<String>,
        /// Bearer token for API auth
        #[arg(long, env = "MJOLNIR_TOKEN")]
        token: Option<String>,
    },
    /// Get the web gateway URL for a VM
    Url {
        /// VM ID or ticket
        id: String,
        /// Mjolnir API base URL
        #[arg(long)]
        api: Option<String>,
        /// Bearer token for API auth
        #[arg(long, env = "MJOLNIR_TOKEN")]
        token: Option<String>,
        /// Show URL for a specific port
        #[arg(long)]
        port: Option<u16>,
    },
    /// Fetch or convert connection tickets
    Ticket {
        #[command(subcommand)]
        action: TicketAction,
    },
    /// Request room credentials for the edge relay
    Relay {
        #[command(subcommand)]
        action: RelayAction,
    },
    /// Unikernel entity keys (`mj entity name <key-file>`)
    Entity {
        #[command(subcommand)]
        action: EntityAction,
    },

    // --- Snapshots ---
    /// Manage snapshots (create / list / show / rm)
    #[command(next_help_heading = "Snapshots")]
    Snapshot {
        #[command(subcommand)]
        action: SnapshotAction,
    },

    /// Manage persistent Linux workspace and data volumes
    #[command(next_help_heading = "Storage")]
    Volume {
        #[arg(long, global = true)]
        api: Option<String>,
        #[arg(long, global = true, env = "MJOLNIR_TOKEN")]
        token: Option<String>,
        /// Canonical account ID for the operator socket
        #[arg(long, global = true)]
        owner: Option<String>,
        #[command(subcommand)]
        action: VolumeAction,
    },

    // --- Storage ---
    /// List @base catalog names and unmanaged subvolumes
    #[command(next_help_heading = "Storage")]
    Bases {
        /// Mjolnir API base URL
        #[arg(long)]
        api: Option<String>,
        /// Bearer token for API auth
        #[arg(long, env = "MJOLNIR_TOKEN")]
        token: Option<String>,
    },
    /// Show disk usage: whole-disk + per-area (base/vms/snapshots/trash)
    #[command(next_help_heading = "Storage")]
    Storage {
        /// Mjolnir API base URL
        #[arg(long)]
        api: Option<String>,
        /// Bearer token for API auth
        #[arg(long, env = "MJOLNIR_TOKEN")]
        token: Option<String>,
    },
    /// Soft-deleted VMs: list and restore within the GC window
    #[command(next_help_heading = "Storage")]
    Trash {
        #[command(subcommand)]
        action: TrashAction,
    },

    // --- Apps ---
    /// Deploy an app source tree (tar + gzip → POST /api/deploy)
    #[command(next_help_heading = "Apps")]
    Deploy {
        /// Path to the app directory (default: current directory)
        path: Option<String>,
        /// App name. Overrides mjolnir.toml `name`. Defaults to the directory basename.
        #[arg(long)]
        name: Option<String>,
        /// Service VM memory in MB. Overrides mjolnir.toml `memory_mb`.
        /// When both are omitted, 256.
        #[arg(long)]
        memory: Option<u32>,
        /// Bind a custom domain during deploy
        #[arg(long)]
        domain: Option<String>,
        /// Base image for the build VM (overrides mjolnir.toml `base_image`)
        #[arg(long)]
        base: Option<String>,
        /// Mjolnir API base URL
        #[arg(long)]
        api: Option<String>,
        /// Bearer token for API auth
        #[arg(long, env = "MJOLNIR_TOKEN")]
        token: Option<String>,
        /// Owner stamped on an operator-socket deploy (X-Owner-Id). Canonical
        /// base58 XID. The server ignores this header unless the request is
        /// the operator principal, and rejects anything that is not that spelling.
        #[arg(long)]
        owner: Option<String>,
        /// Forgejo `owner/repo`. The API resolves the IdentiKey from the
        /// forgejo-owners map. The client does not choose the XID.
        #[arg(long)]
        forgejo_repo: Option<String>,
    },
    /// Manage custom domains for deployed apps (set / rm / ls)
    #[command(next_help_heading = "Apps")]
    Domain {
        #[command(subcommand)]
        action: DomainAction,
    },
    /// Issue and list custom-domain TLS certificates (HTTP-01)
    #[command(next_help_heading = "Apps")]
    Cert {
        #[command(subcommand)]
        action: CertAction,
    },
    /// Host-escrowed deploy secrets (set / ls / unset). Values never printed back.
    #[command(next_help_heading = "Apps")]
    Secrets {
        #[command(subcommand)]
        action: SecretsAction,
    },
    /// Publish static sites owned by an IdentiKey (publish / keygen)
    #[command(next_help_heading = "Apps")]
    Sites {
        #[command(subcommand)]
        action: SitesAction,
    },

    // --- Auth ---
    /// Authenticate with the Mjolnir identity provider
    #[command(next_help_heading = "Auth")]
    Login {
        /// OIDC issuer URL (default: identikey)
        #[arg(long)]
        issuer: Option<String>,
        /// Mjolnir API base URL (saved to config)
        #[arg(long)]
        api: Option<String>,
        /// Print a code and approve it in a browser on another machine.
        /// SSH and a Linux session with no display do this without the flag.
        /// A Mac still opens a local browser unless this is set.
        #[arg(long)]
        device: bool,
    },
    /// Remove stored credentials
    Logout,
    /// Show current auth and config status
    Status,

    // --- Config ---
    /// View or update configuration
    #[command(next_help_heading = "Config")]
    Config {
        #[command(subcommand)]
        action: Option<ConfigAction>,
    },

    // --- Integrations ---
    /// Run MCP server over stdio (for Claude Code integration)
    #[command(name = "mcp-serve", next_help_heading = "Integrations")]
    McpServe {
        /// Mjolnir API base URL
        #[arg(long)]
        api: Option<String>,
    },

    // --- Forge (host config reconciler) ---
    /// Host configuration reconciler
    #[command(next_help_heading = "Forge (host config)")]
    Forge {
        #[command(subcommand)]
        cmd: ForgeCmd,
    },

    // --- Server admin ---
    /// Server administration (SSH)
    #[command(next_help_heading = "Server")]
    Server {
        #[command(subcommand)]
        action: server::ServerCommand,
    },
}

#[derive(clap::Args, Default, serde::Serialize)]
struct VolumeMount {
    /// Mount this named volume on /workspace
    #[arg(long)]
    workspace: Option<String>,
    #[arg(long="workspace-mode", requires="workspace", value_parser=["ro","rw"])]
    #[serde(skip_serializing_if = "Option::is_none")]
    mode: Option<String>,
    /// Read-only volume on /data
    #[arg(long, requires = "workspace")]
    #[serde(skip_serializing_if = "Option::is_none")]
    data: Option<String>,
    #[arg(long, requires = "data")]
    #[serde(skip_serializing_if = "Option::is_none")]
    data_owner: Option<String>,
    #[arg(long, requires = "workspace")]
    #[serde(skip_serializing_if = "Option::is_none")]
    scratch_gib: Option<u32>,
}

#[derive(Subcommand, serde::Serialize)]
#[serde(tag = "action", rename_all = "lowercase")]
enum VolumeAction {
    List,
    Create {
        name: String,
        #[arg(long, default_value_t = 16)]
        quota_gib: u32,
        /// Account allowed to attach this as read-only data (repeatable)
        #[arg(long = "reader")]
        readers: Vec<String>,
    },
    Snapshot {
        source: String,
        name: String,
    },
    Fork {
        source: String,
        name: String,
    },
}

#[derive(Subcommand)]
enum SnapshotAction {
    /// Filesystem snapshot of a running VM (the VM keeps serving)
    Create {
        /// VM ID or ticket
        id: String,
        /// Snapshot name
        name: String,
        /// Compact the snapshot (reclaim freed blocks)
        #[arg(long)]
        compact: bool,
        /// Mjolnir API base URL
        #[arg(long)]
        api: Option<String>,
        /// Bearer token for API auth
        #[arg(long, env = "MJOLNIR_TOKEN")]
        token: Option<String>,
    },
    /// List available snapshots
    List {
        /// Mjolnir API base URL
        #[arg(long)]
        api: Option<String>,
        /// Bearer token for API auth
        #[arg(long, env = "MJOLNIR_TOKEN")]
        token: Option<String>,
    },
    /// Show metadata for a snapshot
    Show {
        /// Snapshot name
        name: String,
        /// Mjolnir API base URL
        #[arg(long)]
        api: Option<String>,
        /// Bearer token for API auth
        #[arg(long, env = "MJOLNIR_TOKEN")]
        token: Option<String>,
    },
    /// Delete a snapshot
    Rm {
        /// Snapshot name
        name: String,
        /// Mjolnir API base URL
        #[arg(long)]
        api: Option<String>,
        /// Bearer token for API auth
        #[arg(long, env = "MJOLNIR_TOKEN")]
        token: Option<String>,
    },
}

#[derive(Subcommand)]
enum TrashAction {
    /// List soft-deleted VMs and their reap countdown
    List {
        /// Mjolnir API base URL
        #[arg(long)]
        api: Option<String>,
        /// Bearer token for API auth
        #[arg(long, env = "MJOLNIR_TOKEN")]
        token: Option<String>,
    },
    /// Restore a soft-deleted VM (undo a kill within the GC window)
    Restore {
        /// VM ID to restore
        id: String,
        /// Mjolnir API base URL
        #[arg(long)]
        api: Option<String>,
        /// Bearer token for API auth
        #[arg(long, env = "MJOLNIR_TOKEN")]
        token: Option<String>,
    },
}

#[derive(Subcommand)]
enum ConfigAction {
    /// Set a config value
    Set {
        /// Config key (e.g. "api", "host", "ssh_key")
        key: String,
        /// Value to set
        value: String,
    },
    /// List all profiles
    Profiles,
}

#[derive(Subcommand)]
enum DomainAction {
    /// Bind a custom domain to an app, or (with --keypair-file) to an
    /// IdentiKey site via a signed alias record
    Set {
        /// App name (or site name when --keypair-file is given)
        app: String,
        /// Fully-qualified domain name (e.g. app.example.com)
        fqdn: String,
        /// Sites target: sign the alias with this IdentiKey keypair JSON;
        /// <app> is then the site name
        #[arg(long)]
        keypair_file: Option<String>,
        /// Expected IdentiKey fingerprint, cross-checked against the keypair
        /// (Sites target only)
        #[arg(long, requires = "keypair_file")]
        identikey_fp: Option<String>,
        /// Alias sequence; must exceed the server's current one
        /// (Sites target only; default: unix-time ms)
        #[arg(long, requires = "keypair_file")]
        sequence: Option<u64>,
        /// Mjolnir API base URL
        #[arg(long)]
        api: Option<String>,
        /// Bearer token for API auth
        #[arg(long, env = "MJOLNIR_TOKEN")]
        token: Option<String>,
    },
    /// Remove an app's custom domain, or (with --keypair-file) tombstone an
    /// IdentiKey site's alias
    Rm {
        /// App name (or site name when --keypair-file is given)
        app: String,
        /// Domain to remove (required for the Sites target, unused for apps)
        fqdn: Option<String>,
        /// Sites target: sign the tombstone with this IdentiKey keypair JSON;
        /// <app> is then the site name
        #[arg(long)]
        keypair_file: Option<String>,
        /// Expected IdentiKey fingerprint, cross-checked against the keypair
        /// (Sites target only)
        #[arg(long, requires = "keypair_file")]
        identikey_fp: Option<String>,
        /// Tombstone sequence; must exceed the server's current one
        /// (Sites target only; default: unix-time ms)
        #[arg(long, requires = "keypair_file")]
        sequence: Option<u64>,
        /// Mjolnir API base URL
        #[arg(long)]
        api: Option<String>,
        /// Bearer token for API auth
        #[arg(long, env = "MJOLNIR_TOKEN")]
        token: Option<String>,
    },
    /// List apps with their URLs, custom domains, and backends
    Ls {
        /// Mjolnir API base URL
        #[arg(long)]
        api: Option<String>,
        /// Bearer token for API auth
        #[arg(long, env = "MJOLNIR_TOKEN")]
        token: Option<String>,
    },
}

#[derive(Subcommand)]
enum SecretsAction {
    /// Merge secrets into the app's host-escrowed file (one write)
    Set {
        /// Deployed app name (e.g. hypersigil-api)
        app: String,
        /// KEY (prompt), KEY=VALUE, or several KEY=VALUE
        #[arg(
            required = true,
            num_args = 1..,
            value_name = "SPEC",
            value_parser = secrets::parse_secret_spec
        )]
        specs: Vec<String>,
        /// Read the value from stdin (one KEY, no echo, no argv)
        #[arg(long)]
        stdin: bool,
        /// Mjolnir API base URL
        #[arg(long)]
        api: Option<String>,
        /// Bearer token for API auth
        #[arg(long, env = "MJOLNIR_TOKEN")]
        token: Option<String>,
    },
    /// List secret *names* for an app (never values)
    Ls {
        /// Deployed app name
        app: String,
        /// Mjolnir API base URL
        #[arg(long)]
        api: Option<String>,
        /// Bearer token for API auth
        #[arg(long, env = "MJOLNIR_TOKEN")]
        token: Option<String>,
    },
    /// Remove one key from the app's secrets file
    Unset {
        /// Deployed app name
        app: String,
        /// Env key to delete
        key: String,
        /// Mjolnir API base URL
        #[arg(long)]
        api: Option<String>,
        /// Bearer token for API auth
        #[arg(long, env = "MJOLNIR_TOKEN")]
        token: Option<String>,
    },
}

fn parse_exact_fqdn(s: &str) -> Result<String, String> {
    if s.starts_with("*.") {
        Err("wildcards are not supported; HTTP-01 issues exact names only".into())
    } else if s.trim().is_empty() {
        Err("fqdn is required".into())
    } else {
        Ok(s.to_string())
    }
}

#[derive(Subcommand)]
enum CertAction {
    /// Issue a public HTTP-01 cert for an exact name (must already reach the gateway)
    Issue {
        /// Fully-qualified domain name (e.g. taskmaster.dev). Wildcards refused.
        #[arg(value_parser = parse_exact_fqdn)]
        fqdn: String,
        /// Mjolnir API base URL
        #[arg(long)]
        api: Option<String>,
        /// Bearer token for API auth
        #[arg(long, env = "MJOLNIR_TOKEN")]
        token: Option<String>,
    },
    /// List installed custom-domain certificates
    Ls {
        /// Mjolnir API base URL
        #[arg(long)]
        api: Option<String>,
        /// Bearer token for API auth
        #[arg(long, env = "MJOLNIR_TOKEN")]
        token: Option<String>,
    },
}

#[derive(Subcommand)]
enum SitesAction {
    /// Publish a local directory as a public-mode IdentiKey site
    Publish {
        /// Directory to publish (e.g. ./build)
        directory: String,
        /// Base58 fingerprint of the publishing IdentiKey
        #[arg(long)]
        identikey_fp: String,
        /// Site name, e.g. "blog"
        #[arg(long)]
        site: String,
        /// Mjolnir host API base URL (default: the profile's API)
        #[arg(long)]
        base_url: Option<String>,
        /// Path to a JSON keypair file; required by hosts that verify signatures
        #[arg(long)]
        keypair_file: Option<String>,
        /// HEAD sequence number; must exceed the server's current sequence.
        /// Omitted: unix time in milliseconds, so a second publish is not a 409.
        #[arg(long)]
        sequence: Option<u64>,
        /// Mjolnir API base URL
        #[arg(long)]
        api: Option<String>,
        /// Bearer token for API auth
        #[arg(long, env = "MJOLNIR_TOKEN")]
        token: Option<String>,
    },
    /// Generate an IdentiKey keypair file and print its fingerprint
    Keygen {
        /// Where to write the keypair JSON (mode 0600)
        #[arg(long, default_value = "identikey.json")]
        out: String,
        /// Overwrite an existing keypair file
        #[arg(long)]
        force: bool,
    },
}

#[derive(Subcommand)]
enum EntityAction {
    /// Print the entity name of a 32-byte key file. Computed here, offline.
    Name {
        /// The key file: exactly 32 bytes, an Ed25519 seed
        key_file: String,
    },
}

#[derive(Subcommand)]
enum RelayAction {
    /// Mint a room token using the saved user session
    Token {
        /// Room name
        room: String,
        /// Participant label
        participant: String,
        /// Mjolnir API base URL
        #[arg(long)]
        api: Option<String>,
    },
}

#[derive(Subcommand)]
enum TicketAction {
    /// Fetch a VM's connection ticket (--wait blocks for PTY readiness)
    Get {
        /// VM ID or ticket
        id: String,
        /// Block until the PTY is ready before returning
        #[arg(long)]
        wait: bool,
        /// Timeout in ms when waiting (default: 30000)
        #[arg(long)]
        timeout: Option<u64>,
        /// Mjolnir API base URL
        #[arg(long)]
        api: Option<String>,
        /// Bearer token for API auth
        #[arg(long, env = "MJOLNIR_TOKEN")]
        token: Option<String>,
    },
    /// Decode iroh JSON to compact ticket (z32)
    Decode {
        /// Iroh JSON EndpointAddr string
        json: String,
    },
    /// Encode compact ticket to iroh JSON
    Encode {
        /// z32 node ID ticket
        ticket: String,
        /// Relay URL
        #[arg(long)]
        relay: Option<String>,
        /// Direct IP hint(s) (ip:port, repeatable)
        #[arg(long)]
        ip: Vec<String>,
    },
}

#[derive(Subcommand)]
enum ForgeCmd {
    /// Show the reconciliation plan for a host (observe + diff)
    Plan {
        /// Forge host name
        #[arg(long)]
        host: String,
        /// Mjolnir API base URL
        #[arg(long)]
        api: Option<String>,
        /// Bearer token for API auth
        #[arg(long, env = "MJOLNIR_TOKEN")]
        token: Option<String>,
    },
    /// Apply pending changes for a host
    Apply {
        /// Forge host name
        #[arg(long)]
        host: String,
        /// Skip confirmation prompt
        #[arg(long)]
        yes: bool,
        /// Apply all safe (non-destructive) changes
        #[arg(long)]
        all_safe: bool,
        /// Apply a specific resource (KIND/ID, e.g. tap/mj-abc123)
        #[arg(long)]
        resource: Option<String>,
        /// Mjolnir API base URL
        #[arg(long)]
        api: Option<String>,
        /// Bearer token for API auth
        #[arg(long, env = "MJOLNIR_TOKEN")]
        token: Option<String>,
    },
    /// Show stored reconciliation state
    State {
        /// Filter by host
        #[arg(long)]
        host: Option<String>,
        /// Filter by resource kind
        #[arg(long)]
        kind: Option<String>,
        /// Filter by status
        #[arg(long)]
        status: Option<String>,
        /// Mjolnir API base URL
        #[arg(long)]
        api: Option<String>,
        /// Bearer token for API auth
        #[arg(long, env = "MJOLNIR_TOKEN")]
        token: Option<String>,
    },
    /// Show or follow the reconciliation event/audit feed
    Events {
        /// Follow live events (SSE stream) instead of printing a snapshot
        #[arg(long)]
        tail: bool,
        /// Resume cursor — only events after this id
        #[arg(long)]
        since: Option<String>,
        /// Max events to show in snapshot mode (ignored with --tail)
        #[arg(long)]
        limit: Option<u32>,
        /// Mjolnir API base URL
        #[arg(long)]
        api: Option<String>,
        /// Bearer token for API auth
        #[arg(long, env = "MJOLNIR_TOKEN")]
        token: Option<String>,
    },
    /// Manage forge hosts
    Hosts {
        #[command(subcommand)]
        cmd: HostsCmd,
    },
    /// Launch the interactive forge TUI
    Tui {
        /// Forge host name
        #[arg(long, default_value = "self")]
        host: String,
        /// Mjolnir API base URL
        #[arg(long)]
        api: Option<String>,
        /// Bearer token for API auth
        #[arg(long, env = "MJOLNIR_TOKEN")]
        token: Option<String>,
    },
}

#[derive(Subcommand)]
enum HostsCmd {
    /// List all forge hosts
    List {
        /// Mjolnir API base URL
        #[arg(long)]
        api: Option<String>,
        /// Bearer token for API auth
        #[arg(long, env = "MJOLNIR_TOKEN")]
        token: Option<String>,
    },
    /// Register a new forge host
    Add {
        /// Host name (e.g. "self" or "root@1.2.3.4")
        host: String,
        /// Transport type: local or ssh
        #[arg(long, default_value = "local")]
        transport: String,
        /// Mjolnir API base URL
        #[arg(long)]
        api: Option<String>,
        /// Bearer token for API auth
        #[arg(long, env = "MJOLNIR_TOKEN")]
        token: Option<String>,
    },
}

// --- Main ---

#[tokio::main]
async fn main() {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(err) => exit_cli_parse(err),
    };
    let json = cli.json;
    let result = match cli.command {
        Command::Blob { command } => blob::run_blob(command, json),
        Command::Publish { command } => blob::run_publish(command, json),
        Command::Server {
            action: server::ServerCommand::Blob { command },
        } => blob::run_server(command, json).await,
        command => run_control_plane(command, cli.profile, json).await,
    };
    if let Err(e) = result {
        eprintln!("Error: {e:?}");
        std::process::exit(1);
    }
}

async fn run_control_plane(
    command: Command,
    selected_profile: Option<String>,
    json: bool,
) -> anyhow::Result<()> {
    let profile = config::resolve_profile(&selected_profile);
    match command {
        Command::Blob { .. } | Command::Publish { .. } => {
            unreachable!("dispatched before profile resolution")
        }
        Command::Compute { command } => compute::run(command, &profile).await,
        // --- VM Operations ---
        Command::Spawn {
            volumes,
            api,
            connect,
            token,
            owner,
            memory,
            snapshot,
            base,
            target,
            path,
            dry_run,
            kind,
            kernel,
            entity_key_file,
            allow,
            space,
            publish_udp,
            runtime,
            command,
            files,
            port,
            env,
        } => {
            let mk = microkernel::MkFlags {
                base: None,
                kind: kind.as_deref(),
                runtime: runtime.as_deref(),
                command: command.as_deref(),
                files: &files,
                port,
                memory_mb: None,
                env: &env,
                path: &path,
            };
            api::cmd_spawn(
                &profile,
                &api,
                &token,
                &owner,
                connect,
                &memory,
                &snapshot,
                &base,
                target.as_deref(),
                &path,
                dry_run,
                kind.as_deref(),
                kernel.as_deref(),
                entity_key_file.as_deref(),
                &allow,
                space,
                &publish_udp,
                &volumes,
                &mk,
            )
            .await
        }
        Command::List {
            dormant,
            filter,
            api,
            token,
        } => api::cmd_list(&profile, &api, &token, dormant, &filter, json).await,
        Command::Info { id, api, token } => api::cmd_info(&profile, &api, &token, &id, json).await,
        Command::Exec {
            id,
            cmd,
            api,
            token,
        } => api::cmd_exec(&profile, &api, &token, &id, &cmd).await,
        Command::Kill {
            id,
            all,
            api,
            token,
            owner,
        } => {
            if all {
                api::cmd_kill_all(&profile, &api, &token).await
            } else {
                match id {
                    Some(id) => api::cmd_kill(&profile, &api, &token, &owner, &id).await,
                    None => Err(anyhow::anyhow!("provide a VM id or --all")),
                }
            }
        }
        Command::Retire { id, api, token } => api::cmd_retire(&profile, &api, &token, &id).await,
        Command::Revive { id, api, token } => api::cmd_revive(&profile, &api, &token, &id).await,
        Command::Reboot { id, api, token } => api::cmd_reboot(&profile, &api, &token, &id).await,
        Command::Forget { id, api, token } => api::cmd_forget(&profile, &api, &token, &id).await,
        Command::Freeze {
            id,
            name,
            api,
            token,
        } => api::cmd_freeze(&profile, &api, &token, &id, &name, json).await,
        Command::Thaw { name, api, token } => {
            api::cmd_thaw(&profile, &api, &token, &name, json).await
        }
        Command::Message {
            id,
            payload,
            budget,
            message_id,
            api,
            token,
            owner,
        } => {
            api::cmd_message(
                &profile,
                &api,
                &token,
                &owner,
                &id,
                &payload,
                message_id.as_deref(),
                budget,
                json,
            )
            .await
        }
        Command::Doctor {
            id,
            fix,
            max_level,
            api,
            token,
        } => match id {
            Some(id) => api::cmd_doctor(&profile, &api, &token, &id, fix, max_level, json).await,
            None => api::cmd_doctor_host(&profile, &api, &token, fix, json).await,
        },
        Command::Url {
            id,
            api,
            token,
            port,
        } => api::cmd_url(&profile, &api, &token, &id, port).await,

        // --- Connections ---
        Command::Connect {
            target,
            p2p,
            session,
            no_reconnect,
            relay,
            ip,
            api,
            token,
        } => {
            connect::cmd_shell(
                &profile,
                &api,
                &token,
                &target,
                p2p,
                session,
                no_reconnect,
                relay,
                &ip,
            )
            .await
        }
        Command::Ssh {
            target,
            user,
            relay,
            ip,
            api,
            token,
            ssh_args,
        } => {
            connect::cmd_ssh_target(
                &profile, &api, &token, &target, &user, relay, &ip, &ssh_args,
            )
            .await
        }
        Command::Proxy {
            target,
            port,
            relay,
            ip,
            api,
            token,
        } => connect::cmd_proxy_target(&profile, &api, &token, &target, port, relay, &ip).await,

        // --- Snapshots ---
        Command::Volume {
            api,
            token,
            owner,
            action,
        } => api::cmd_volume(&profile, &api, &token, owner, action).await,
        Command::Snapshot { action } => match action {
            SnapshotAction::Create {
                id,
                name,
                compact,
                api,
                token,
            } => api::cmd_snapshot_create(&profile, &api, &token, &id, &name, compact, json).await,
            SnapshotAction::List { api, token } => {
                api::cmd_snapshots(&profile, &api, &token, json).await
            }
            SnapshotAction::Show { name, api, token } => {
                api::cmd_snapshot_show(&profile, &api, &token, &name, json).await
            }
            SnapshotAction::Rm { name, api, token } => {
                api::cmd_snapshot_rm(&profile, &api, &token, &name, json).await
            }
        },

        // --- Storage ---
        Command::Bases { api, token } => api::cmd_bases(&profile, &api, &token, json).await,
        Command::Storage { api, token } => api::cmd_storage(&profile, &api, &token, json).await,
        Command::Trash { action } => match action {
            TrashAction::List { api, token } => {
                api::cmd_trash_list(&profile, &api, &token, json).await
            }
            TrashAction::Restore { id, api, token } => {
                api::cmd_trash_restore(&profile, &api, &token, &id, json).await
            }
        },

        // --- Apps ---
        Command::Deploy {
            path,
            name,
            memory,
            domain,
            base,
            api,
            token,
            owner,
            forgejo_repo,
        } => {
            deploy::cmd_deploy(
                &profile,
                &api,
                &token,
                path,
                name,
                memory,
                domain,
                base,
                owner,
                forgejo_repo,
            )
            .await
        }
        Command::Domain { action } => match action {
            DomainAction::Set {
                app,
                fqdn,
                keypair_file,
                identikey_fp,
                sequence,
                api,
                token,
            } => match keypair_file {
                Some(kp) => {
                    sites::cmd_alias_set(
                        &profile,
                        &api,
                        &token,
                        &app,
                        &fqdn,
                        &kp,
                        &identikey_fp,
                        sequence,
                        json,
                    )
                    .await
                }
                None => domain::cmd_domain_set(&profile, &api, &token, &app, &fqdn, json).await,
            },
            DomainAction::Rm {
                app,
                fqdn,
                keypair_file,
                identikey_fp,
                sequence,
                api,
                token,
            } => match (keypair_file, fqdn) {
                (Some(kp), Some(fqdn)) => {
                    sites::cmd_alias_rm(
                        &profile,
                        &api,
                        &token,
                        &app,
                        &fqdn,
                        &kp,
                        &identikey_fp,
                        sequence,
                        json,
                    )
                    .await
                }
                (Some(_), None) => Err(anyhow::anyhow!(
                    "the Sites target needs the domain to remove: \
                     mj domain rm <site> <fqdn> --keypair-file ..."
                )),
                (None, Some(_)) => Err(anyhow::anyhow!(
                    "removing an app's domain takes no <fqdn>; \
                     to remove a site alias pass --keypair-file"
                )),
                (None, None) => domain::cmd_domain_rm(&profile, &api, &token, &app, json).await,
            },
            DomainAction::Ls { api, token } => {
                domain::cmd_domain_ls(&profile, &api, &token, json).await
            }
        },
        Command::Secrets { action } => match action {
            SecretsAction::Set {
                app,
                specs,
                stdin,
                api,
                token,
            } => secrets::cmd_secrets_set(&profile, &api, &token, &app, &specs, stdin, json).await,
            SecretsAction::Ls { app, api, token } => {
                secrets::cmd_secrets_ls(&profile, &api, &token, &app, json).await
            }
            SecretsAction::Unset {
                app,
                key,
                api,
                token,
            } => secrets::cmd_secrets_unset(&profile, &api, &token, &app, &key, json).await,
        },
        Command::Cert { action } => match action {
            CertAction::Issue { fqdn, api, token } => {
                cert::cmd_cert_issue(&profile, &api, &token, &fqdn, json).await
            }
            CertAction::Ls { api, token } => cert::cmd_cert_ls(&profile, &api, &token, json).await,
        },
        Command::Sites { action } => match action {
            SitesAction::Publish {
                directory,
                identikey_fp,
                site,
                base_url,
                keypair_file,
                sequence,
                api,
                token,
            } => {
                sites::cmd_publish(
                    &profile,
                    &api,
                    &token,
                    &directory,
                    &identikey_fp,
                    &site,
                    &base_url,
                    &keypair_file,
                    sequence,
                )
                .await
            }
            SitesAction::Keygen { out, force } => sites::cmd_keygen(&out, force),
        },

        // --- Auth ---
        Command::Login {
            issuer,
            api,
            device,
        } => {
            if let Some(ref url) = api {
                if let Err(e) = config::set("api", url) {
                    eprintln!("Warning: failed to save API config: {}", e);
                }
            }
            match auth::login(issuer, device).await {
                Ok(()) => {
                    eprintln!();
                    config::show();
                    auth::status()
                }
                Err(e) => Err(e),
            }
        }
        Command::Logout => auth::logout(),
        Command::Status => {
            config::show();
            auth::status()
        }

        // --- Config ---
        Command::Config { action } => match action {
            Some(ConfigAction::Set { key, value }) => {
                let profile_name = selected_profile.as_deref().unwrap_or("default");
                config::set_in(profile_name, &key, &value)
            }
            Some(ConfigAction::Profiles) => {
                config::show_profiles();
                Ok(())
            }
            None => {
                config::show();
                Ok(())
            }
        },

        Command::Relay { action } => match action {
            RelayAction::Token {
                room,
                participant,
                api,
            } => relay::mint_token(&profile, &api, &room, &participant, json).await,
        },

        // --- Ticket ---
        Command::Entity { action } => match action {
            EntityAction::Name { key_file } => entity::read_key_file(&key_file).map(|seed| {
                println!("{}", entity::name_of(&seed));
            }),
        },
        Command::Ticket { action } => match action {
            TicketAction::Get {
                id,
                wait,
                timeout,
                api,
                token,
            } => api::cmd_ticket_get(&profile, &api, &token, &id, wait, timeout, json).await,
            TicketAction::Decode { json } => {
                match serde_json::from_str::<iroh::EndpointAddr>(&json) {
                    Ok(addr) => {
                        println!("{}", connect::format_addr_info(&addr));
                        Ok(())
                    }
                    Err(e) => {
                        eprintln!("Failed to parse iroh JSON: {}", e);
                        std::process::exit(1);
                    }
                }
            }
            TicketAction::Encode { ticket, relay, ip } => {
                match connect::resolve_addr(&ticket, relay, &ip) {
                    Ok(addr) => {
                        println!("{}", serde_json::to_string(&addr).unwrap());
                        Ok(())
                    }
                    Err(e) => Err(e),
                }
            }
        },

        // --- MCP server ---
        Command::McpServe { api } => {
            let profile_name = selected_profile.as_deref().unwrap_or("default");
            mcp::run_mcp_server(profile_name, &profile, &api).await
        }

        // --- Forge ---
        Command::Forge { cmd } => match cmd {
            ForgeCmd::Plan { host, api, token } => {
                match forge::plan(api, token, host, &profile).await {
                    Ok(all_converged) => {
                        if all_converged {
                            Ok(())
                        } else {
                            std::process::exit(1);
                        }
                    }
                    Err(e) => Err(e),
                }
            }
            ForgeCmd::Apply {
                host,
                yes,
                all_safe,
                resource,
                api,
                token,
            } => match forge::apply(api, token, host, yes, all_safe, resource, &profile).await {
                Ok(all_ok) => {
                    if all_ok {
                        Ok(())
                    } else {
                        std::process::exit(2);
                    }
                }
                Err(e) => Err(e),
            },
            ForgeCmd::State {
                host,
                kind,
                status,
                api,
                token,
            } => forge::state(api, token, host, kind, status, &profile).await,
            ForgeCmd::Events {
                tail,
                since,
                limit,
                api,
                token,
            } => {
                if tail {
                    forge::events_tail(api, token, since, &profile).await
                } else {
                    forge::events(api, token, since, limit, &profile).await
                }
            }
            ForgeCmd::Hosts { cmd } => match cmd {
                HostsCmd::List { api, token } => forge::hosts_list(api, token, &profile).await,
                HostsCmd::Add {
                    host,
                    transport,
                    api,
                    token,
                } => forge::hosts_add(api, token, host, transport, &profile).await,
            },
            ForgeCmd::Tui { host, api, token } => forge_tui::run(api, token, host, &profile).await,
        },

        // --- Server admin (sync — blocks tokio runtime, which is fine for CLI) ---
        Command::Server { action } => server::run(action, &profile),
    }
}

/// Print a clap error and exit. Secrets usage errors are scrubbed first so a
/// `KEY=VALUE` spec never reaches the terminal.
fn exit_cli_parse(err: clap::Error) -> ! {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if argv.iter().any(|arg| arg == "secrets") {
        let mut rendered = secrets::redact_secret_values(&err.to_string(), &argv);
        if !rendered.ends_with('\n') {
            rendered.push('\n');
        }
        eprint!("{rendered}");
        std::process::exit(err.exit_code());
    }
    err.exit();
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[test]
    fn message_producer_id_flag_parses() {
        let cli = Cli::try_parse_from([
            "mjolnir",
            "message",
            "--id",
            "turn-1",
            "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee",
            r#"{"type":"turn"}"#,
        ])
        .unwrap();
        match cli.command {
            Command::Message {
                id,
                payload,
                message_id,
                ..
            } => {
                assert_eq!(message_id.as_deref(), Some("turn-1"));
                assert_eq!(id, "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee");
                assert_eq!(payload, r#"{"type":"turn"}"#);
            }
            _ => panic!("expected Message"),
        }
    }

    #[test]
    fn secrets_set_accepts_several_specs() {
        let cli = Cli::try_parse_from(["mjolnir", "secrets", "set", "app", "A=1", "B=2", "--json"])
            .unwrap();
        match cli.command {
            Command::Secrets {
                action:
                    SecretsAction::Set {
                        app, specs, stdin, ..
                    },
            } => {
                assert_eq!(app, "app");
                assert_eq!(specs, ["A=1", "B=2"]);
                assert!(!stdin);
                assert!(cli.json);
            }
            _ => panic!("expected secrets set"),
        }
    }

    #[test]
    fn secrets_set_keeps_stdin_on_one_key() {
        let cli =
            Cli::try_parse_from(["mjolnir", "secrets", "set", "app", "TOKEN", "--stdin"]).unwrap();
        match cli.command {
            Command::Secrets {
                action: SecretsAction::Set { specs, stdin, .. },
            } => {
                assert_eq!(specs, ["TOKEN"]);
                assert!(stdin);
            }
            _ => panic!("expected secrets set"),
        }
    }

    #[test]
    fn secrets_invalid_spec_error_contains_the_value_before_redaction() {
        let sentinel = "sentinel-value-9f3a";
        let spec = format!("={sentinel}");
        let argv = ["mjolnir", "secrets", "set", "app", spec.as_str()];
        let err = match Cli::try_parse_from(argv) {
            Ok(_) => panic!("empty key should fail to parse"),
            Err(err) => err,
        };
        let rendered = err.to_string();
        assert!(
            rendered.contains(sentinel),
            "fixture must leak before redaction: {rendered}"
        );
        let redacted = secrets::redact_secret_values(&rendered, &argv[1..]);
        assert!(!redacted.contains(sentinel), "{redacted}");
    }

    #[test]
    fn message_without_producer_id_parses() {
        let cli = Cli::try_parse_from([
            "mjolnir",
            "message",
            "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee",
            r#"{"type":"turn"}"#,
        ])
        .unwrap();
        match cli.command {
            Command::Message { message_id, .. } => {
                assert_eq!(message_id, None);
            }
            _ => panic!("expected Message"),
        }
    }
}

#[test]
fn volume_cli_payloads() {
    let cli = Cli::try_parse_from(["mj", "spawn", "--workspace", "lab", "--data", "raw"]).unwrap();
    let Command::Spawn { volumes, .. } = cli.command else {
        panic!()
    };
    assert_eq!(
        serde_json::json!(volumes),
        serde_json::json!({"workspace":"lab","data":"raw"})
    );
    let cli = Cli::try_parse_from(["mj", "volume", "fork", "base", "next"]).unwrap();
    let Command::Volume { action, .. } = cli.command else {
        panic!()
    };
    assert_eq!(
        serde_json::json!(action),
        serde_json::json!({"action":"fork","source":"base","name":"next"})
    );
    assert!(Cli::try_parse_from(["mj", "spawn", "--data", "raw"]).is_err());
}
