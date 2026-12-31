# CLAUDE.md

WorldTree Edge operations, client settings and public hostnames are documented in the [Iroh relay runbook](docs/runbooks/iroh-relay.md).

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Project Overview

Mjolnir is a distributed computational fabric for spawning checkpointable Linux microVMs. It uses Elixir/OTP for orchestration, BTRFS copy-on-write reflinks for instant filesystem cloning, and vsock for host-guest communication.

Copyright: World Tree Network Foundation. Host (Elixir, guest agent, gateway) is AGPL-3.0-or-later; `native/mjolnir_client` + `mjolnir_api` + `mjolnir_protocol` are MIT. Vendored `native/vendor/moq-webrtc` is MIT OR Apache-2.0; see `native/vendor/moq-webrtc/VENDOR.md`. See NOTICE and `docs/philosophy/licensing-and-components.md`. GitHub: `WorldTreeNetwork/mjolnir` (transferred; `Identikey/mjolnir` redirects).

**Default hypervisor: Cloud Hypervisor v54.0** with virtio-fs + BTRFS subvolumes. Firecracker was removed — it lacked virtio-fs support, which is required for the current storage architecture.

## Current Status

See `docs/plans/current-status.md` for detailed handoff notes.

VMs are fully functional: spawn, exec, kill lifecycle working end-to-end with Cloud Hypervisor v54 + virtio-fs.

### Deployment

- Server: `ssh root@45.76.77.97`
- Linux environment: the server above is the only one (the Framework laptop was sold, 2026-12). Run Linux-only compiles and tests there inside a Mjolnir VM (`mj spawn --base ci-ubuntu-24.04 --memory 4096`), not on the host itself, unless the check needs the host (systemd unit, KVM, gateway). This Mac can drive browsers for end-to-end checks.
  - Operator calls on a host: `bash /opt/mjolnir/scripts/operator-curl.sh`. A spawn needs an `x-owner-id` header holding a canonical base58 32-byte id.
  - A test VM with Erlang/OTP 27, Elixir, Rust, warm cargo and mix builds and gateway rehearsal fixtures is kept as snapshot `gateway-restructure-test-vm-2026-12-30` (25 GB): `mj spawn --snapshot gateway-restructure-test-vm-2026-12-30 --memory 8192`. In it, `. /srv/rehearsal/bin/env.sh` gives Erlang and Elixir (the mise shims fail in the project directory); the tree is `/srv/mj`. Kill it before a controller deploy: the activation's guest check allows 35 s per VM and a VM that large takes over 30 s (`mjolnir-08hs.20`).
  - `bin/mjolnir rpc '…'` typed plainly as root answers `:noconnection`. It needs the unit's `RELEASE_NODE`, `RELEASE_COOKIE` and `RELEASE_DISTRIBUTION`: `P=$(systemctl show mjolnir -p MainPID --value); env $(tr '\0' '\n' < /proc/$P/environ | grep -E '^RELEASE_(NODE|COOKIE|DISTRIBUTION)=') /opt/mjolnir/_build/prod/rel/mjolnir/bin/mjolnir rpc '…'`.
  - Certificate store (`add-one-certificate-store`) is live since 2026-12-30. Since 2026-12-31 16:47 UTC it holds its first name: `MJOLNIR_CERT_STORE_NAMES=store.ishadai.org`, state `active`, one claim, `/etc/mjolnir/cert-requests.json` present; the name serves the placeholder site `ishadai-store` (`sites/ishadai-store/`, park keypair) with a Let's Encrypt certificate to 2027-03-31, review date 2027-01-30. **With a claim, no saved gateway or controller release is installed before the name is withdrawn**, and `gateway.toml` is not edited by hand (the runbook, "Issue and withdraw a proof name"). Record: `openspec/changes/add-one-certificate-store/rollout.md`. Way back and procedures: [runbook](docs/runbooks/application-releases.md#the-certificate-store). A nightly renewal run (`mjolnir-cert-renew.service`) logs its lines, `cert renew: none due` among them, in the journal of `mjolnir.service`; its own journal shows only the exception of a failed run, and it fails when the certificate requests are unresolved. Rollout step A3 was done 2026-12-31; A4 (renewal, about sixty days later) and A5 (a withdrawal) are the owner's.
- **Production controller: `5c6b8b58`** since 2026-12-31 15:33 UTC. Record: `openspec/changes/archive/2026-12-31-add-registry-complete-load/rollout.md`. Rollback sets: `/var/lib/mjolnir/rollback/controller-{a39be848,4b91a66f,5c6b8b58}-2026-12-31/`. Runbook for the next three points: [Deploys, domain edits and the previous VM](docs/runbooks/application-releases.md#deploys-domain-edits-and-the-previous-vm).
  - A redeploy of an app with a domain ends with its previous VM `stopped`, `kept (<word>)` or `unknown (<word>)`, in the journal and in the deploy's answer. `route: "pending"` means the cutover is not complete, not that the route failed. Nothing stops a kept VM later. Before a controller restart, wait 31 s after the last app deploy.
  - `Deploy.Registry: load incomplete` in the journal: a registry file gave no row or the directory could not be listed, and redeploys of apps with a domain keep their previous VM (`registry`). Count such lines before every controller deploy; it must be 0. Do not touch the files; the repair procedure is bead `mjolnir-08hs.33`.
  - `mjolnir-gateway config check --json` gives each route its parsed endpoint (`tcp` or `unix`). `untyped` in the journal or as a kept word means the installed gateway is older than that, and every redeploy of an app with a domain keeps its previous VM. Tests tagged `:gateway_binary` need `cargo test --no-run` in `native/mjolnir_gateway`; `MJOLNIR_REQUIRE_GATEWAY_BINARY=1 mix test` fails without a usable binary. Fields and details: [runbook](docs/runbooks/application-releases.md#what-config-check---json-prints).
  - A domain edit that answers 500 with `row_identity` in the journal: the app's stored record is absent, unreadable or another app's.
  - Known failure of app redeploys (2026-12-31): `snapshot_exists` when the source tree is byte-identical to the live one (`mjolnir-xpz6`).
- **Call page is enabled on production** (since 2026-12-26, `https://call.worldtree.network/call`). While `MJOLNIR_CALL_*` is set in `/etc/mjolnir/env`, every controller deploy must carry the page artifact, or the new release refuses to start and the activation rolls back after up to 5 minutes without the API: `MJOLNIR_CALL_ARTIFACT=/var/lib/mjolnir/call-artifacts/<build_id> MJOLNIR_CALL_ARTIFACT_SHA256=<provenance sha256> MJOLNIR_REQUIRE_CALL_PAGE=1 ./scripts/deploy.sh root@45.76.77.97 --app-only`. `deploy.sh` checks these variables only when it builds the controller, which includes `--runner`; `--gateway` and `--relay` without `--full` ignore them. Current build and digest: `clients/call-crypto/logs/artifacts/`. Procedure, withdrawal and recovery: `docs/runbooks/call-page-rollout.md`. The release build (`scripts/build-release.sh`) runs `mix hex.audit` and refuses any advisory (mint 1.12.1, fixed by 1.12.2 on 2026-12-29). A deploy whose activation fails on a `TimeoutError` in its pre-switch guest check changed nothing; rerun `scripts/cutover-release.sh` on the staged tree.
- Deploy via Justfile (preferred): `just deploy`, `just deploy-boot`, `just deploy-rootfs`
- Deploy via script: `./scripts/deploy.sh root@45.76.77.97` (add `--agent` for guest agent rebuild, `--rootfs` for disk image)
- Guest agent cross-compile target: `x86_64-unknown-linux-musl`
- `cargo check` fails on macOS for guest agent (tokio-vsock is Linux-only) — this is expected
- Client API: `https://api.vm.worldtree.network` (`mj doctor` / `mj secrets ls <app>`). Deploy secrets live at `/var/lib/mjolnir/deploy/secrets/<slug>.json`, `0600 root:root`. Managed LUKS passphrases at `/var/lib/mjolnir/escrow/<vm_id>`, same mode. Elixir is root; gateway is `User=mjolnir` and cannot read those files.

## Local Control Plane (Justfile)

The Justfile is the primary interface for operating a Mjolnir server from your Mac. All commands are run locally; server recipes SSH to the host. VM operations are not in the Justfile — they are in the `mj` binary, which talks to the public API.

### Setup

```bash
# 1. Install just (if needed)
brew install just          # macOS
cargo install just         # or via cargo

# 2. Configure your server connection
cp .env.example .env
# Edit .env and set MJOLNIR_HOST=root@45.76.77.97

# 3. Verify (VM/health ops go through the `mj` binary, not just)
mj doctor                  # API reachable + host health (KVM, vsock, forwarding, BTRFS)
```

You can also pass the host inline to server recipes: `just host=root@1.2.3.4 status`

### Command Reference

Run `just --list` for the full list. Commands are grouped into four sections:

**Local Dev** — run directly on Mac, no SSH:

```bash
just compile          # mix compile
just test             # mix test
just format           # mix format
just iex              # iex -S mix
just deps             # mix deps.get
just build-client     # Build Rust `mj` client (macOS --install re-signs; a plain cp is SIGKILL)
just build-reflect    # Unikernel helpers into priv/ (reflect-quic-client, reflect-entity); Zig 0.16.0, Linux; deploy runs it before mix release
```

**Deploy** — rsync code to server, build release, restart service:

```bash
just deploy           # Code + rebuild guest agent
just deploy-boot      # Code + agent + initramfs
just deploy-rootfs    # Rebuild base rootfs (arch or ubuntu-24.04)
just deploy-runner    # Build + deploy Forgejo runner with VM backend
just deploy-gateway   # Gateway ONLY — never touches the Elixir service (see below)
just build-ci-image   # Build CI rootfs on server (@base/ci-ubuntu-24.04)
```

`--gateway` is **gateway-only**: it builds, installs, and restarts `mjolnir-gateway` but deliberately does *not* run `mix release` or cut over the `mjolnir` service. A controller deploy activates through `scripts/cutover-release.sh` → `release_control.py activate`, which runs `systemctl restart mjolnir`: the unit is down for about 4 seconds, the hypervisor processes keep running, and Reconcile re-attaches every VM (observed 2026-12-03: 24 of 24 attached, guest uptime unbroken). Guests keep the agent they booted with; a new guest agent reaches a VM only when that VM is recreated or rebooted.

Native builds on the host run with `CARGO_BUILD_JOBS=1` under a 200% CPU cap and keep their cargo cache in `/var/cache/mjolnir-cargo/<kind>` (`MJOLNIR_CARGO_CACHE`). A cold `--agent` deploy takes over an hour; with a warm cache it took 26 minutes. Run it in the background with a two-hour limit. Add `--full` when you genuinely want the gateway and the Elixir release:

```bash
./scripts/deploy.sh <host> --gateway          # gateway only, VMs untouched
./scripts/deploy.sh <host> --gateway --full   # gateway AND the Elixir release (hot cutover, no unit restart)
```

`--full` and any run without `--app-only` also install the blob door, AIE and Redis sidecars. The blob door's managed storage work has no owner cutover yet (`mjolnir-weew.8`), so to ship the controller and gateway without it run `--app-only`, then `--gateway`.

Every other invocation (no flags, `--agent`, `--rootfs`, `--runner`) still builds and restarts Elixir exactly as before.

**VM Operations** — use the **`mj` binary** (`native/mjolnir_client/`). It talks to the public API with token auth (`mj login` / `mj status`), so it works from anywhere — no SSH tunnel. There are no `just vm-*` recipes; `mj` is the whole VM/snapshot surface.

`mj --version` names the build: `mjolnir 0.1.0 (7bb8fb55 2026-12-26)` is the commit and its date, `7bb8fb55-dirty` means the client's own sources (`mjolnir_client`, `mjolnir_api`, `mjolnir_protocol`, workspace manifest and lock) differed from it. `native/mjolnir_client/build.rs` stamps it. A build without git uses `MJOLNIR_BUILD_COMMIT`, then `unknown`. A bare `mjolnir 0.1.0` is a binary from before 2026-12-26.

`mj login` on a Mac (and on Linux with `DISPLAY` or `WAYLAND_DISPLAY`, and not over SSH) is loopback authorization code + PKCE. `mj login --device`, SSH (`SSH_CONNECTION` or `SSH_TTY`), and a non-macOS session with no display print a device code and do not open a browser. The device request is `client_id` and `scope=openid` only. The OP registration for `mjolnir-cli` has to allow the device grant or that path returns `unauthorized_client`. Offline checks stay the last-known JWKS. A configured `:audience` requires `aud`. `mjolnir-term` stays the browser code flow. Two `mj` processes share the lock beside `token.json` when they refresh.

```bash
mj spawn                               # Spawn a VM (--snapshot <name> | --base <image>, --memory <mb>, --connect)
mj spawn --publish-udp 20001:4433      # Host UDP 20001 -> guest UDP 4433 (kernel DNAT; repeatable; HOST alone = same port)
mj list [--dormant]                    # List running VMs (--dormant also shows parked)
mj info <id>                           # Detailed status
mj exec <id> "uname -a"                # Run a command
mj kill <id> | mj kill --all           # Destroy one VM, or all of them
mj reboot <id> | mj restart <id>       # Restart a wedged VM (kill hypervisor → resume from rootfs)
mj url <id>                            # Web gateway URL
mj connect <id>                        # Interactive PTY (WebSocket); retries on drop (backoff + jitter). --session NAME reattaches tmux. --no-reconnect for one-shot.
mj message <id> '{"k":"v"}'            # Send a payload in; wakes a dormant VM
mj message --id turn-1 <id> '{"k":"v"}'  # Retry-safe producer id (second POST is 200 duplicate)
mj doctor [<id>] [--fix]               # Health probe (no id = API + host); --fix heals
mj ticket get <id> [--wait]            # Connection ticket (--wait blocks for PTY readiness)
mj snapshot create <id> <name>         # Checkpoint a VM
mj snapshot list                       # List snapshots
mj snapshot show <name>                # Snapshot metadata
mj snapshot rm <name>                  # Delete a snapshot
```

Add `--json` to any reporting command for the raw server response. Run `mj --help` for the full surface (`mj connect`/`mj proxy`, `mj config`, `mj forge`, `mj server`). The shell is `mj connect`. `mj proxy` is TCP over Iroh (OpenSSH ProxyCommand).

**Server Management** — SSH into the server:

```bash
just ssh              # Interactive SSH session
just status           # systemctl status mjolnir
just logs             # Follow journald logs (live)
just logs-recent      # Last 100 log lines (configurable: just logs-recent n=500)
just restart          # Restart mjolnir service
just remote-shell     # Attach to remote IEx shell
just debug-vm <id>    # Show TAP interface + routes for a VM
just cleanup-taps     # Remove orphaned TAP interfaces
just server-networking  # Show IP forwarding, NAT rules, TAP interfaces
just bootstrap        # Bootstrap a fresh server
```

### How It Works

The Justfile is for **server operations** — deploy, build, host management — plus the **IdentiKey Sites** recipes. Sites and Forge recipes SSH to the host and call `scripts/operator-curl.sh`. That uses `/run/mjolnir/operator.sock` when the release has created it, and plain `curl` to `127.0.0.1:4000` until then. TCP loopback is not a principal in the release that ignores `MJOLNIR_AUTH_BYPASS_LOCALHOST`. VM and snapshot operations are **not** in the Justfile — they live in the `mj` binary, which authenticates to the public API with a bearer token and needs no SSH tunnel.

## Build & Development Commands

These are the raw mix/cargo commands (the Justfile wraps most of these):

```bash
mix deps.get          # Fetch dependencies
mix compile           # Build the project
mix test              # Run unit tests (no infrastructure needed)
mix test --include integration   # Run with real VMs (needs KVM + root on server)
mix test test/mjolnir_test.exs           # Run a single test file
mix test test/mjolnir_test.exs:5         # Run a specific test by line number
mix format            # Format all Elixir code
mix format --check-formatted             # Check formatting without modifying
iex -S mix            # Start interactive console with the application loaded
```

### Guest Agent (Rust)

```bash
cd native/mjolnir_guest_agent && cargo build --release    # Build guest agent
```

The guest agent binary is `mjolnir-agent` and must be cross-compiled for the VM's target architecture (x86_64-unknown-linux-musl for static linking).

**Important: the guest agent does not build on macOS.** It depends on `tokio-vsock`, which is Linux-only — `cargo check` and `cargo build` both fail on macOS. (The `mj` client does build on a Mac: `just build-client`.) Compile and test it in a Mjolnir VM on the server (see Deployment). Production deploys go to the server (`ssh root@45.76.77.97`):

```bash
just deploy-boot                # Deploy, then cross-compile the boot agent, build the initramfs, copy it to /var/lib/mjolnir/boot/
just check-agent                # Type-check both guest-agent binaries on the server, each with its own features
```

The full guest agent is built as part of `just deploy` (which runs `scripts/deploy.sh --agent`).

### Host sidecars

Universal host services on `:host_api_ip` (`10.200.0.1`, `dummy-mjolnir` — not loopback). Guests find locators in `/etc/mjolnir/vm.json`. Catalog: [`docs/guide/host-sidecars.md`](docs/guide/host-sidecars.md).

- **Blob door** `:7222` — content-addressed blobs (ADR 0003, spec `blob-store`). `blob_door_url` → `PUT/GET /storage/blob/b3/{hash}`. Operator: `docs/runbooks/blob-door.md`. Rides `just deploy`. Sites Recrypt: `MJOLNIR_RECRYPT_STORAGE_URL=http://10.200.0.1:7222` (`mjolnir-u8v7.4`). Content hashes and IdentiKey fingerprints are real Blake3 (`mjolnir-b3`). Live sites inventory: `docs/guide/live-sites.md`. Every published site is also at `https://<site>-<fp8>.sites.worldtree.network` (live 2026-12-28; `Mjolnir.Sites.DefaultHost`). Unknown names there redirect to `park.worldtree.network`. Gateway certificates are one per name under `/var/lib/mjolnir-gateway/acme/names/` (ADR 0024). `[acme].domains` in `/etc/mjolnir/gateway.toml` stays (bead `mjolnir-xies`): without it the file orders 22 names, and eight apexes sit in zones the Cloudflare token cannot write. A new wildcard apex in a worldtree zone is a `[[domain]]` block, those names added to the pin, then `systemctl reload mjolnir-gateway`. No deploy. A failed issue keeps the current certificates. The controller takes apexes from `mjolnir-gateway config check`, not from `MJOLNIR_GATEWAY_APEXES`. Procedure: [`docs/runbooks/application-releases.md`](docs/runbooks/application-releases.md).
- **Gateway serving socket** `/run/mjolnir-gateway/serving.sock` (host only, not for guests; lock file `serving.lock` beside it) — the running gateway says what it serves, and the controller confirms route publications with it (ADR 0025, live 2026-12-29). Read it as root: `mjolnir-gateway serving [HOST]` (JSON on stdout, answering pid on stderr, which must equal `MainPID`). `MJOLNIR_GATEWAY_SERVING_QUERY` in `/etc/mjolnir/env`: `auto` (default; the `applied-config` marker only when no socket exists), `off` (marker, no question before a stop), `required` (never the marker; any unknown value acts as this). Fast rollback: set `off`, `systemctl restart mjolnir`. An answer is believed only from a process in the unit's `cgroup.procs`, so check the effective unit (P2 in the runbook) after every gateway deploy or rollback, and add no drop-in or second `Exec` line. Count confirmations: `journalctl -u mjolnir -o cat | grep -oE "confirmed by (socket|unchanged|inference)" | sort | uniq -c`; kept VMs: grep `veto kept the previous VM`. Rollback set beyond the socket (the newer set is under Certificate store): `/var/lib/mjolnir/rollback/gateway-serving-query-2026-12-29/` (not `gateway-2026-12-29`), five lines in a fixed order, with `scripts/gateway-runtime-dir-clean.sh` as line 2. Procedure: [`docs/runbooks/application-releases.md`](docs/runbooks/application-releases.md#the-serving-socket).
- **Certificate store** (ADR 0026, live 2026-12-30, a trial for at most 16 names) — the gateway obtains certificates by request. The allow-list `MJOLNIR_CERT_STORE_NAMES` in `/etc/mjolnir/env` holds exact hostnames, at most 16; today one, `store.ishadai.org`. `/etc/mjolnir/cert-requests.json` is written only by the controller; never edit, move or delete it while the controller runs. Under the two sticky reasons, `status/0` with `value: {:unresolved, :unreadable}` or `{:unresolved, :lost}`, never move the file and never restart or deploy the controller: the only way out is "Withdraw by hand" in the runbook. Zero claims (`CertRequests.status/0`: resolved or dormant, `claimed: []`) before any rollback of the gateway or the controller. Current gateway rollback set: `/var/lib/mjolnir/rollback/cert-store-2026-12-30/`. Procedures: [`docs/runbooks/application-releases.md`](docs/runbooks/application-releases.md#the-certificate-store).
- **Postgres** `:5432` — declared tenant DBs only (`DATABASE_URL` in deploy secrets). Runbook: `docs/runbooks/host-postgres-tenants.md`. Extra app keys: `mj secrets set <app> KEY` then redeploy. Guide: `docs/guide/deploying-an-app.md`.
- **Redis** `:6379` — AUTH, AOF everysec, systemd not OTP (`REDIS_URL` in deploy secrets). Runbook: `docs/runbooks/host-redis.md`. ADR 0007.
- **API** `:4000` — `api_url`. Guests do not get the localhost auth bypass.
- **Edge relay** — public UDP 443 for WebTransport. Guest boot and resume advertise `relay_url` and `relay_iroh_endpoint_id` in `/etc/mjolnir/vm.json` when the relay publishes its locator. Production does since the 2026-12-28 relay deploy; a guest booted before it gets the fields at its next boot or resume. Request a room token with `mj relay token <room> <participant>`. Off unless `MJOLNIR_RELAY_ENABLED=true` and `MJOLNIR_RELAY_HOST` is set. A cold relay build on the host takes about two hours (126 min on 2026-12-28), as long as the limit of a background command: run `build-native.sh <tree> relay` as a detached `systemd-run` unit, then `relay-deploy-remote.sh` from the same tree. Test changes to `native/mjolnir_relay/carry` with `native/.moq-carry` removed first; a cached copy skips applying the patches. Only `deploy.sh --relay` installs or removes `mjolnir-relay` and the firewall rule tagged `mjolnir-relay`. Runbook: `docs/runbooks/edge-relay.md`. Live on `45.76.77.97` as `media-relay.worldtree.network` since 2026-11-22 (Iroh endpoint `b7d78d99…eb3f`, certificate to 2027-02-20). A relay deploy that is refused with `key file holds a key with no kid` prints the `relay-mint-key.sh` command to run before deploying again. Test clients: `native/mjolnir_relay/examples/` (`wt-session`, `iroh-publish`, `iroh-subscribe`); build them with `cargo build --release --examples`. Room mint: `POST /api/relay/rooms/:room/participants/:participant/token` (user + `relay:join`). Body `kind` is `open` or `protected` (omitted means `protected`); the signed root is `t/<owner>/~open/<room>` or `t/<owner>/<room>`. No kind claim. Header and query `kind` are ignored. Open rooms get no TURN username until class `c2` lands. This mechanism is a controller deploy (`--app-only`), not a relay deploy. Private key `/var/lib/mjolnir/relay-mint/current.jwk` (`0600` root). Public set `/etc/mjolnir-relay/relay-keys.json`. The mint reads `/etc/mjolnir-relay/relay.env` on each call. Rotation: `scripts/relay-mint-key.sh`.

### Host Setup (Linux only, requires root)

```bash
sudo ./scripts/bootstrap-host-ubuntu.sh  # Ubuntu/Debian servers
sudo ./scripts/bootstrap-host-arch.sh    # Arch Linux (local dev)
```

Requires Linux with KVM (`/dev/kvm`), a BTRFS filesystem, Cloud Hypervisor v54, Elixir 1.20+, and Erlang/OTP 27+.

## Architecture

### Hypervisor Abstraction

`Mjolnir.Hypervisor` behaviour (8 callbacks: `start_vm`, `configure_vm`, `start_instance`, `pause_instance`, `resume_instance`, `stop_instance`, `cleanup`, `vsock_path`, `process_name`):

- **`Mjolnir.Hypervisor.CloudHypervisor`** — Single `vm.create` PUT with full JSON payload, then `vm.boot`. Uses Unix socket API. Needs PVH-capable kernel (`ch_kernel_path` config). Supports virtio-fs for direct BTRFS subvolume sharing.

Config key: `hypervisor: Mjolnir.Hypervisor.CloudHypervisor` in `config/config.exs`.

### Supervision Tree

```
Mjolnir.Supervisor (one_for_one)
├── Mjolnir.Cleanup          — Sweeps orphan hypervisor processes, stale TAPs, sockets on startup
├── Mjolnir.EventBus          — Pub/sub for VM lifecycle events (:vm_started, :vm_stopped, :vm_dormant)
├── Mjolnir.VMRegistry         — Registry mapping vm_id (22-char base58, `Mjolnir.VmId`) → GenServer PID
├── Mjolnir.DormantRegistry    — ETS table for dormant VM metadata (snapshot name, original config)
├── Mjolnir.VMSupervisor       — DynamicSupervisor spawning VM GenServers on demand
└── Bandit HTTP Server         — Serves Mjolnir.API.Router on port 4000
```

### Core Modules

- **`Mjolnir.VM`** — GenServer managing a single VM's lifecycle (spawn → boot → running → stop/dormant). Each VM is a `:transient` process under the DynamicSupervisor (exits `:normal` on boot failure to prevent restart loops). Public API: `spawn/1`, `exec/3`, `status/1`, `stop/1`, `list/0`, `snapshot/2`, `deliver_message/3`, `handle_done/1`. Boot sequence: clone rootfs → inject guest agent → create TAP → start hypervisor binary → configure via API → boot → wait for guest agent ping → configure guest network → configure identity/SSH/Iroh.

- **`Mjolnir.BTRFS`** — Filesystem operations. Uses `btrfs subvolume snapshot` for instant CoW cloning of base subvolumes (shared into the guest via virtio-fs; no ext4 image). Storage layout: `@base/` (template subvolumes), `@vms/<vm_id>/` (per-VM rootfs subvolume), `@snapshots/<name>/` (named snapshot subvolumes).

- **`Mjolnir.CloudHypervisor.Client`** — HTTP client for CH's REST API over Unix socket via `Req`. Endpoints: `vm.create`, `vm.boot`, `vm.pause`, `vm.resume`, `vm.shutdown`, `vm.delete`, `vm.info`.

- **`Mjolnir.CloudHypervisor.Config`** — TypedStruct that builds the CH `vm.create` payload. Key fields: `kernel_path`, `boot_args` (includes `root=myfs rootfstype=virtiofs rw`), `vsock_cid` (unique per VM from MD5 of the VM id), `mem_size_mib` (converted to bytes for CH API), `virtiofsd_socket` (vhost-user socket path).

- **`Mjolnir.Cleanup`** — Runs at startup. Finds orphan hypervisor processes via `ps`, kills them. Cleans stale sockets, TAP devices in DOWN state (`mj-*`), and VM directories without running GenServers.

- **`Mjolnir.DormantRegistry`** — ETS-backed registry for VMs that have called `handle_done/1`. Stores snapshot name and original config so dormant VMs can be restored on incoming message.

- **`Mjolnir.EventBus`** — GenServer-based pub/sub. Subscribe to specific VM events or `:all`. Used for lifecycle notifications.

- **`Mjolnir.Network`** — TAP device creation/deletion, IP allocation (hash-based, deterministic), MAC generation, route management. Subnet: 10.0.0.0/8 range.

- **`Mjolnir.Vsock.Connection`** — GenServer managing a persistent vsock connection to a guest VM. Connects via `CONNECT <port>\n` handshake over UDS.

- **`Mjolnir.Vsock.Protocol`** — Wire protocol with channel multiplexing: 1-byte channel ID + 4-byte big-endian length prefix + payload. Channel 0 = JSON control, channels 1-255 = binary PTY streams.

### Forge — Host Config Reconciler (`lib/mjolnir/forge/`)

Declarative host configuration with three-way diff (declared/owned/observed), ownership tracking that makes prune first-class, and a JSON-per-record + ETS store mirroring `Mjolnir.StateStore`. Design: `docs/plans/host-reconcile.md`. Resource kinds: `systemd_unit`, `file`, `sysctl`, `apt_package`, `user`, `ufw_nat`, `iptables`. `:local` transport only (SSH stubbed).

- **`Mjolnir.Forge.Supervisor`** — mounts Store, EventBus, AuditLog, Declarations, HostRegistry, HostSupervisor under `Mjolnir.Supervisor`.
- **`Mjolnir.Forge.Store`** — JSON+ETS records under `forge_state_dir/<host>/<safe_key>.json`. Identity is `{host, kind, resource_id}`. Atomic write+fsync+rename; bad files quarantined.
- **`Mjolnir.Forge.Resource`** — behaviour with `kind/0`, `canonical/1`, `observe_path/1`, `parse_observed/1`, `apply/3`, `delete/2`, `to_declaration/2` (content→DSL block, inverse of the macros), optional `enumerate/1` (host-wide discovery). `Resource.observe/4` and `enumerate/3` dispatch on transport. `enumerable_kinds/0`: systemd_unit/apt_package/user.
- **`Mjolnir.Forge.Canonical`** — sorted-key JSON + SHA-256. No CBOR, no blake3 NIF — hash is for equality only.
- **`Mjolnir.Forge.Diff.compute/3`** — pure 3-way matrix → status entries. Auto-adopts on exact match.
- **`Mjolnir.Forge.Declaration` + `Declarations`** — DSL macros (`systemd_unit/2`, `file/2`, …) accumulating into `@forge_resources`; loader scans `forge/declarations/*.exs` and exposes `for_host/1` / `declared_map/1` / `source_path/3` (which `.exs` a resource came from) / `reload/0`.
- **`Mjolnir.Forge.Authoring`** — writes one `<host>__<kind>__<id>.adopted.exs` per adopted resource (deterministic slug, atomic write, `forge_owned?/1`). Forge only ever edits files it authored; hand-written declarations are never touched.
- **`Mjolnir.Forge.Host`** — per-host worker; `plan/1` + `apply/2` + `diff_one/2` + `adopt/2` + `ignore/2` + `discover/1` are on-demand. `:conflict` and `:unmanaged` never auto-resolve. `auto_apply` defaults to false. Emits `:probe`/`:drift` on plan, `:apply`/`:adopt` on apply, `:ignore` on ignore. adopt refuses hand-managed resources (`:hand_managed`); ignore is sticky across re-plans. `discover/1` enumerates undeclared resources as `:unmanaged`.
- **`Mjolnir.Forge.EventBus`** — `:pg` pub/sub mirroring `Mjolnir.EventBus` (no Phoenix.PubSub). Subscribe `:all` or `{:host, h}`; receive `{:forge_event, event}`.
- **`Mjolnir.Forge.AuditLog`** — GenServer owning an append-only JSONL log at `<forge_state_dir>/_events/audit.jsonl`. Stamps a strictly-monotonic `id` (the SSE resume cursor); `since/1` + `recent/1` for replay. Best-effort durability (no per-line fsync). `_events` is a reserved dir name the Store skips.
- **`Mjolnir.Forge.Events`** — the `Event` struct + `emit/1` (audit-append-then-publish) + JSON/SSE serialization + `probe`/`drift`/`apply_outcome` builders. `:ignore` emitted by `Host.ignore/2`.
- **`Mjolnir.Forge.API`** — Plug forwarded from `Mjolnir.API.Router` at `/api/forge/*`. Endpoints: `GET /hosts`, `POST /hosts`, `GET /plan?host=H`, `POST /apply`, `GET /state`, `GET /discover?host=H`, `GET /diff?host=&kind=&id=`, `POST /adopt` `{host,kind,id}`, `POST /ignore` `{host,kind,id}`, `GET /decl-path?host=&kind=&id=`, `GET /events?since=&limit=`, `GET /events/stream?since=` (SSE, `text/event-stream`, 15s heartbeat).

Justfile shortcuts: `just forge-hosts`, `just forge-plan [host_id]`, `just forge-apply [host_id]`, `just forge-state`, `just forge-events [since] [limit]`, `just forge-events-tail [since]`, `just forge-host-add HOST [transport]`. CLI: `mjolnir forge events [--tail] [--since <id>] [--limit N]`; `mjolnir forge tui [--host self]` (ratatui+crossterm: filterable table, side-by-side diff view, apply/adopt/ignore, `e:edit` declaration in `$EDITOR`, live SSE refresh). No host-wide discovery enumeration for sysctl/iptables/file — those adopt by name.

Sandbox mode: when `:forge_systemd_units_dir` is set to anything other than `/etc/systemd/system`, SystemdUnit writes/removes files but skips all `systemctl` shell-outs. Used by `config/test.exs` and the integration test suite.

### Guest Agent (Rust, `native/mjolnir_guest_agent/`)

Runs inside the VM, listens on vsock port 5000 (VMADDR_CID_ANY). Handles: `exec`, `ping`, `configure_network`, `configure_identity`, `configure_iroh`, `get_iroh_status`. PTY support for interactive sessions via Iroh QUIC. Agent SDK on `127.0.0.1:5001` (`GET /messages`, `GET /recv`, `POST /ack`, `POST /done`). Default consume loop peeks the inbox, fsyncs the producer id to `/var/lib/mjolnir/mail-seen`, writes `/var/lib/mjolnir/mail/<id>.json`, optional `/var/lib/agent/on-mail`, then application-ACKs. Disable with `MJOLNIR_MAIL_CONSUME=0`. Needs `just deploy --agent`.

### Published UDP ports (`lib/mjolnir/published_ports.ex`)

`published_ports: [{host_port, guest_port}]` on spawn (`mj spawn --publish-udp HOST[:GUEST]`, MCP `spawn_vm`). A datagram on the public interface at UDP `host_port` is DNATed to `guest_ip:guest_port`; replies return through conntrack. iptables only, no proxy. Works for `linux` and `unikernel` guests (`HOST:quic` is the unikernel's QUIC port). Spec: `openspec/changes/add-published-udp-ports/`.

- **Off by default.** The operator sets `MJOLNIR_PUBLISHED_PORT_RANGE=20000-20099` (`:published_port_range`) in `/etc/mjolnir/env`. Then any caller with `vms:spawn` may publish inside the range, the same model as `extra_mounts` / `:allowed_mount_prefixes`. Keep the range below 32768 (ephemeral ports).
- **Refused before a process starts:** outside the range (403), in `:published_port_reserved` (403; DNS, DHCP, NTP, 443, IPsec, mDNS, WireGuard, and the sidecar numbers 4000/5432/6379/7222/7422), bound by a host UDP socket per `/proc/net/udp` (409), or held by another VM (409). A VM holds its ports while it has a StateStore record, a dormant entry, or a live process. At most `:published_ports_max_per_vm` (4).
- **Public side:** `:published_port_interface` (`MJOLNIR_PUBLISHED_PORT_INTERFACE`), else the interface of the IPv4 default route, and that interface's IPv4 address. The VM re-checks every `:published_ports_sync_ms` (15s) and rewrites the rules if the address moved.
- **Rules:** per port, one nat `PREROUTING` DNAT and two conntrack-scoped `FORWARD` accepts, built by the pure `Mjolnir.Network.published_port_rules/6`. Each has the comment `<tap_prefix>publish:<vm_id>`. Find them with `iptables -t nat -S PREROUTING | grep publish:`.
- **Lifetime:** written right after the TAP in `do_boot`, stored in `spawn_config["published_ports"]`, written again on resume, adopt, dormant restore and thaw. Removed by tag on stop, kill and failed boot. Kept across a detach (hot cutover). `Mjolnir.Cleanup` removes rules of ids with no `:running` record.
- **Not covered:** TCP, IPv6, hairpin from a guest or from the host itself, a cloud firewall in front of the host.
- `mj info <id>` lists them (`published_ports` in `--json`). Test from another machine: `echo hi | nc -u -w1 <host> 20001`.

### Configuration

Config cascades: `config/config.exs` → `config/{dev,test,prod}.exs` → `config/runtime.exs` (env vars).

Key settings: `hypervisor`, `btrfs_root`, `kernel_path`, `ch_kernel_path`, `cloud_hypervisor_bin`, `socket_dir`, `default_vcpus`, `default_memory_mb`, `default_base_image`, `guest_agent_bin`.

Runtime env overrides: `MJOLNIR_BTRFS_ROOT`, `MJOLNIR_SOCKET_DIR`, `MJOLNIR_AUTH_ISSUER`, `MJOLNIR_API_PORT`, `MJOLNIR_PUBLISHED_PORT_RANGE`, `MJOLNIR_PUBLISHED_PORT_INTERFACE`.

Server kernel path: `/var/lib/mjolnir/vmlinux-ch` (Cloud Hypervisor PVH).

### Data Flow

1. `VM.spawn/1` → VM id generated (16 random bytes as base58 text, `Mjolnir.VmId`) → CID generated (MD5 hash of the id, range [3, 0xFFFFFFFF)) → GenServer started under DynamicSupervisor
2. `handle_continue(:boot)` → BTRFS reflink clone → inject guest agent binary → create TAP → Port.open hypervisor binary → wait for API socket → configure VM → boot instance → poll vsock for guest agent → configure guest network/identity/Iroh
3. `VM.exec/3` → persistent `Vsock.Connection` → length-prefixed JSON over UDS → match response by UUID → return stdout or error
4. `VM.stop/1` → GenServer.stop → `terminate/2` → cleanup (kill hypervisor, delete TAP, remove sockets/rootfs)
5. `VM.handle_done/1` → snapshot VM → register in DormantRegistry → stop with `:normal`

### Key Patterns

- VMs looked up via `Registry` with `{:via, Registry, {Mjolnir.VMRegistry, vm_id}}`
- Hypervisor managed as a Port (OS process) — crash isolation is a feature
- Boot failure → `{:stop, :normal, state}` so `:transient` DynamicSupervisor does NOT restart
- Partial boot cleanup via Process dictionary tracking (`Process.put(:boot_partial, ...)`)
- Guest agent auto-injected into rootfs at boot (`inject_guest_agent/1`) when `guest_agent_bin` config is set
- `test/support/vm_case.ex` provides test case template that cleans up orphan VMs
- `elixirc_paths` includes `test/support` only in test env

### Postgres Sidecar

An OTP-managed Postgres instance is supervised under `Mjolnir.Postgres.Supervisor` (children: `Server` → `Bootstrap` → `Migrator` → `Repo`). The Postgres OS process runs as an Erlang Port — no systemd unit, no `pg_ctl` daemon — listening only on a Unix socket. Connections use peer authentication with `pg_ident.conf` mapping the BEAM's OS user to the `mjolnir_admin` (migrations) and `mjolnir_sites` (app reads/writes) DB roles. The bootstrap role owns each schema; service roles get CRUD on their schema only via `ALTER DEFAULT PRIVILEGES` — they cannot DDL.

**Design contract:** filesystem (SecretStore, Sites.Store) is the source of truth for signed envelopes and content-addressed blobs. Postgres holds **derived indexes** (`sites.head_index`, `sites.manifest_index`) that can be rebuilt from disk. Writes go to FS first, then best-effort upsert to PG.

**Controlled by `:pg_enabled`** — false by default (so `mix test` and Macs-without-pg stay green), true in `config/dev.exs` and `config/prod.exs`. Override with `MJOLNIR_PG_ENABLED=true|false`. In prod, postgres drops privileges via `setpriv` to user `mjolnir_pg` (created by the host bootstrap script) because the postgres binary refuses to run as root.

Modules: `lib/mjolnir/postgres/{server,bootstrap,migrator,supervisor,config}.ex`, `lib/mjolnir/repo.ex` (`Mjolnir.Repo` for app, `Mjolnir.Repo.Admin` for migrations only — not supervised). Migrations under `priv/repo/migrations/`. Index modules: `Mjolnir.Sites.HeadIndex`, `Mjolnir.Sites.ManifestIndex`.

### Forgejo Runner — VM-Sandboxed CI (`lib/mjolnir/runner/`)

Forgejo Actions workflows execute inside Mjolnir microVMs instead of Docker containers. Architecture: a patched fork of the Go `forgejo-runner` binary (managed as an Erlang Port by `Runner.Server`) calls the Mjolnir HTTP API to spawn/exec/stop VMs per job.

- **Go executor**: ⚠️ the runner source is **not in this repo**. It lives in `identikey/forgejo-runner` on Forgejo, branch `mjolnir`, cloned to `/opt/forgejo-runner-build` on the server; the executor is `act/container/mjolnir/vm.go`. (A stale mirror under `native/forgejo-runner/` was deleted in mjolnir-6vm — it had diverged and was never built, and diagnosing a bug against it produced a wrong root cause.) To change executor behaviour: edit `/opt/forgejo-runner-build`, `go build -o /usr/local/bin/forgejo-runner-mjolnir .`, `systemctl stop forgejo-runner` (the binary is busy while running) → copy → start, then **commit and push to `identikey/forgejo-runner`** — `deploy-runner` does `git reset --hard origin/mjolnir` and will silently discard anything uncommitted.
- **Elixir supervisor**: `lib/mjolnir/runner/{server,config,supervisor}.ex` — Port lifecycle, feature-flagged via `:runner_enabled`
- **Deploy**: `just deploy-runner` (clones upstream, patches, builds, installs systemd service)
- **Env into the VM**: `POST /api/vms/:id/exec` accepts only `command` and **drops `env` entirely**. The executor works around this by writing `export` lines to `/.forgejo/.env.sh` on the host-side rootfs (visible to the guest through virtio-fs) and sourcing it from each step script, so env persists across exec calls for post-steps. Names bash cannot export — every hyphenated action input, e.g. `INPUT_FETCH-DEPTH` — are passed as an `env 'K=V' …` prefix on the command instead.
- **Labels**: `ubuntu-24.04:mjolnir:ci-ubuntu-24.04` and `docker:mjolnir:ci-ubuntu-24.04` — both `runs-on:` values route to the VM backend on the `@base/ci-ubuntu-24.04` image. Authoritative copy is `/var/lib/mjolnir/runner/.runner`.
- **Server paths**: binary at `/usr/local/bin/forgejo-runner-mjolnir`, state at `/var/lib/mjolnir/runner/`
- **Logs**: `journalctl -u forgejo-runner`; per-job logs are zstd at `/var/lib/forgejo/data/actions_log/<owner>/<repo>/<n>/<task>.log.zst` (`zstd -dc … | grep -vE '::debug::|\[command\]'` — the raw log is mostly checkout noise)

Multi-VirtioFS support (`lib/mjolnir/virtiofs.ex`) allows mounting additional host directories (e.g., repo) read-only into CI VMs via `extra_mounts` API parameter. Paths validated against `allowed_mount_prefixes` config.

#### Mjolnir's own CI

`.forgejo/workflows/build-client.yml` builds the `mj` client inside a Mjolnir VM. GitHub is canonical. A host timer (`github-forgejo-mirror.timer`, every 5 min) fetches GitHub (`scripts/mirror-github-to-forgejo.sh`; its default remote is still the pre-transfer `identikey/mjolnir` path, which GitHub redirects) and pushes into Forgejo so Actions run — you do **not** need a second `git push forgejo`.

```bash
git push origin main    # github.com/WorldTreeNetwork/mjolnir — timer mirrors to mimir; CI runs there
# git push forgejo main  # only if you cannot wait ~5 min: just mirror-github
```

Native Forgejo pull-mirror cannot convert an existing repo (v15 docs). The timer is a fetch + `git push --mirror` over localhost HTTP so receive-pack (and Actions) fire. Secrets: `/etc/mjolnir/github-forgejo-mirror.env` (Forgejo token) and `/etc/mjolnir/github-mjolnir-mirror` (GitHub deploy key).

It publishes the binary as artifact `mj-x86_64-unknown-linux-gnu` (Forgejo stores these under `data/actions_artifacts/`; the run page links them).

Things that will cost you a run:

1. **Forgejo silently skips an unparseable workflow.** No run, no red X — just `[W] ignore invalid workflow` in `/var/lib/forgejo/log/gitea.log`. An empty dashboard is ambiguous between "nothing changed" and "your YAML is broken". Validate before pushing: `ruby -ryaml -e 'YAML.safe_load(File.read(".forgejo/workflows/build-client.yml"))'`. (The specific break was `": "` inside a plain scalar — `run: echo "x: $(pwd)"`.)
2. **Use `forgejo/upload-artifact`, never `actions/upload-artifact`.** Upstream v4 bundles `@actions/artifact` v2, which refuses any host that isn't github.com and fails with `GHESNotSupportedError` before making a request. It's a client-side check, so nothing on our side can fix it.
3. **Iterate on a cheap workflow, not this one.** Nothing caches between VMs (mjolnir-5xn), so every `build-client` run is a ~10-minute cold cargo build. When debugging CI mechanics rather than the build, use a throwaway workflow that skips cargo — roughly one minute per iteration.

To spawn a CI VM by hand, note that `@base/` and `@snapshots/` are separate namespaces, so `mj spawn --snapshot ci-ubuntu-24.04` fails with `:snapshot_not_found`. `mj spawn --base ci-ubuntu-24.04 --memory 4096` sends `base_image` instead. The same request on the host:

```bash
ssh root@45.76.77.97 "curl -s -X POST localhost:4000/api/vms \
  -H 'Content-Type: application/json' \
  -d '{\"base_image\":\"ci-ubuntu-24.04\",\"memory_mb\":4096}'"
```

### Syslog Infrastructure (`lib/mjolnir/syslog/`)

Universal syslog-over-vsock transport for VM log output. The guest agent (`src/syslog.rs`) binds `/dev/log` inside the VM and forwards messages as framed binary on vsock channel 2.

- **`Syslog.Listener`** — receives channel 2 data from VMs, buffers partial lines, dispatches to Router
- **`Syslog.Parser`** — RFC 3164 parsing (priority, facility, severity, tag, message)
- **`Syslog.Router`** — routes parsed messages to sinks (`:eventbus`, `:logger`)
- **`Syslog.Supervisor`** — conditional on `config :mjolnir, :syslog, enabled: true`
- Tests: `test/mjolnir/syslog/parser_test.exs` (18 tests)

### Test Harness

See `docs/plans/test-harness-spec.md` for the full specification.

- **Unit tests** (`mix test`): async, no infrastructure needed, run on macOS
- **Integration tests** (`mix test --include integration`): Need KVM + root on server
- **Postgres tests** (`mix test --include postgres`): Need `postgres` + `initdb` + `pg_isready` on PATH. Each test brings up its own ephemeral instance under `/tmp`.
- **E2E tests** (`mix test --include e2e`): Future — full API lifecycle
- Tags: `:integration`, `:postgres`, `:cloud_hypervisor`, `:snapshot`, `:network`, `:slow`


<!-- BEGIN BEADS INTEGRATION v:1 profile:minimal hash:ca08a54f -->
## Beads Issue Tracker

This project uses **bd (beads)** for issue tracking. Run `bd prime` to see full workflow context and commands.

### Quick Reference

```bash
bd ready              # Find available work
bd show <id>          # View issue details
bd update <id> --claim  # Claim work
bd close <id>         # Complete work
```

### Rules

- Use `bd` for ALL task tracking — do NOT use TodoWrite, TaskCreate, or markdown TODO lists
- Run `bd prime` for detailed command reference and session close protocol
- Use `bd remember` for persistent knowledge — do NOT use MEMORY.md files

## Session Completion

**When ending a work session**, you MUST complete ALL steps below. Work is NOT complete until `git push` succeeds.

**MANDATORY WORKFLOW:**

1. **File issues for remaining work** - Create issues for anything that needs follow-up
2. **Run quality gates** (if code changed) - Tests, linters, builds
3. **Update issue status** - Close finished work, update in-progress items
4. **PUSH TO REMOTE** - This is MANDATORY:
   ```bash
   git pull --rebase
   bd dolt push
   git push
   git status  # MUST show "up to date with origin"
   ```
5. **Clean up** - Clear stashes, prune remote branches
6. **Verify** - All changes committed AND pushed
7. **Hand off** - Provide context for next session

**CRITICAL RULES:**
- Work is NOT complete until `git push` succeeds
- NEVER stop before pushing - that leaves work stranded locally
- NEVER say "ready to push when you are" - YOU must push
- If push fails, resolve and retry until it succeeds
<!-- END BEADS INTEGRATION -->
