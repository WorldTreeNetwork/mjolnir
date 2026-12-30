import Config

config :mjolnir,
  vmm_slice: "mjolnir-vms.slice",
  vmm_scope_prefix: "mjolnir-",
  # Hypervisor
  hypervisor: Mjolnir.Hypervisor.CloudHypervisor,

  # Paths
  btrfs_root: "/var/lib/mjolnir/btrfs",
  ch_kernel_path: "/var/lib/mjolnir/vmlinux-ch",
  cloud_hypervisor_bin: "/usr/local/bin/cloud-hypervisor",
  # /usr/local/bin, not the distro's /usr/libexec: Ubuntu noble ships virtiofsd
  # 1.10, which cannot serialize its inode table and so cannot survive a
  # snapshot/restore. Needs >= 1.11 for :virtiofsd_migration_mode below.
  virtiofsd_bin: "/usr/local/bin/virtiofsd",
  virtiofsd_migration_mode: "find-paths",
  vm_storage_subdir: "@vms",

  # Defaults
  default_vcpus: 2,
  default_memory_mb: 512,
  # Build VMs compile full dependency graphs and are sized independently from
  # service VMs. Keep :default_vcpus for service VMs unchanged.
  deploy_build_vcpus: 4,
  deploy_build_memory_mb: 4096,
  deploy_build_max_vcpus: 6,
  deploy_build_max_memory_mb: 16_384,
  default_base_image: "ubuntu-24.04",

  # Sockets
  socket_dir: "/tmp/mjolnir",

  # Durability: per-VM intent state (one JSON file per VM)
  state_dir: "/var/lib/mjolnir/state",

  # Mailbox spool (ADR 0006). Tombstones retained 7 days so producer retries
  # stay duplicates. Give-up TTL runs from accept, including Admit don't-thaw.
  mailbox_max_attempts: 10,
  mailbox_ttl_ms: 86_400_000,
  mailbox_tombstone_seconds: 7 * 24 * 60 * 60,

  # secrets_mode: :managed — per-VM LUKS passphrase escrow. Lives OUTSIDE
  # btrfs_root (the data volume), so it is never captured by a VM snapshot.
  # The host re-injects the escrowed passphrase over vsock on boot + wake.
  # Override at runtime via MJOLNIR_SECRET_ESCROW_DIR.
  secret_escrow_dir: "/var/lib/mjolnir/escrow",
  # Operator-provisioned mode 0600 Ed25519 seed; never created by the host.
  biscuit_root_path: "/var/lib/mjolnir/biscuit-root",

  # Durability: soft-deleted VM subvolumes are moved to @trash and reaped after
  # this window (default 7 days), so a deletion is recoverable in the interim.
  trash_retention_seconds: 7 * 24 * 60 * 60,

  # CI VM lease (mjolnir-urp): a VM tagged metadata["purpose"]="ci" must have
  # its server-side lease renewed by API activity or Health.Monitor reclaims
  # it via the normal Mjolnir.VM.stop teardown path. 1h matches the forgejo-
  # runner's own `timeout: 1h` and exceeds the longest single exec observed
  # (a cold cargo build — one ~6m14s exec with no API traffic in between).
  ci_lease_seconds: 60 * 60,

  # CI trash is reaped sooner than user trash (default 7d): a reclaimed CI VM
  # is disposable job output, not a workspace someone will want to restore
  # days later. Read from the trash sidecar's metadata.purpose — no new
  # plumbing needed (see Mjolnir.BTRFS.reap_trash/1).
  ci_trash_retention_seconds: 24 * 60 * 60,

  # Durability: Reconcile retirement policy (mjolnir-5fu). A :running record
  # that fails to resume this many consecutive times, OR whose failure streak
  # is older than the TTL, is retired to intent=:failed so it stops being
  # resumed on every tick/restart. Rootfs is preserved; revive via mj/API.
  reconcile_max_failures: 10,
  reconcile_failure_ttl_seconds: 24 * 60 * 60,

  # Forge (host config reconciler) — see docs/plans/host-reconcile.md
  forge_state_dir: "/var/lib/mjolnir/forge/state",
  forge_declarations_path: "forge/declarations",

  # HTTP API
  api_port: 4000,
  # Overlay address guests ARP (dummy-mjolnir). Sidecars bind here, never 0.0.0.0.
  host_api_ip: "10.200.0.1",
  aie_compute_port: 7422,
  # Prod runtime sets /run/mjolnir/aie-admit.sock. Tests leave this unset.
  aie_admit_socket: nil,
  aie_max_queue_age_ms: 60_000,
  aie_admit_deadline_ms: 5_000,
  aie_catalog_ids: ["vector-add", "validate", "npu2-vector-add"],

  # Dormant registry persist interval (ms). 0 = instant (flush every change).
  dormant_flush_delay_ms: 250,

  # Guest agent binary to inject into rootfs on boot (nil = skip injection)
  guest_agent_bin: nil,

  # Optional share guest installation and LAN publication (disabled by default).
  lan_files: nil,
  lan_files_bin: nil,

  # Initramfs image for two-phase boot (nil = legacy direct virtiofs boot)
  # Set to /var/lib/mjolnir/boot/initramfs.img to enable initramfs mode.
  # Override at runtime via MJOLNIR_INITRAMFS_PATH env var.
  initramfs_path: nil,

  # SSH (nil = no default key injection; can be a path or inline key string)
  default_ssh_public_key: nil,

  # Web gateway domain for Iroh-enabled VMs
  gateway_domain: "vm.worldtree.network",

  # One-label names for static sites. Automatic: <site>-<fp8>.<apex>.
  # Vanity: <name>.<apex>, a one-year lease. DNS is an A on the apex and a
  # wildcard CNAME back to that apex. The gateway cert is the matching wildcard.
  sites_apex: "sites.worldtree.network",

  # Gateway local-route generation (Mjolnir.Gateway.Routes). When enabled, the
  # RouteReconciler renders /etc/mjolnir/gateway.d/apps.toml from live VM +
  # Deploy.Registry state so co-located VMs are served over direct host→guest
  # TCP (no ~7s Iroh cold-start). OFF by default so `mix test` and Macs never
  # write /etc; prod.exs flips it on. See docs/plans/gateway-local-routing.md.
  gateway_routes_enabled: false,
  # Read-only gateway socket. auto confirms a publication from the socket when
  # it answers and from applied-config when the path is absent. off is the
  # deployed confirmation. required never reads the marker.
  gateway_serving_query: :auto,
  gateway_serving_socket: "/run/mjolnir-gateway/serving.sock",
  gateway_serving_unit_procs:
    "/sys/fs/cgroup/system.slice/mjolnir-gateway.service/cgroup.procs",
  # Exact hostnames, at most 16, whose certificates the gateway's own issuer
  # obtains (Mjolnir.Gateway.CertRequests). Read when the controller starts.
  cert_store_names: "",
  # Drop-in file the gateway SIGHUP-merges (must contain only [[route]] blocks).
  gateway_routes_path: "/etc/mjolnir/gateway.d/apps.toml",
  # Apexes the gateway declares as [[domain]] entries. A custom-domain fqdn is
  # split into (subdomain, apex) by the LONGEST matching apex suffix.
  #
  # Used when :gateway_routes_enabled is false (dev and tests). Production
  # reads apexes from the gateway binary. An apex is a [[domain]] in
  # gateway.toml, then `systemctl reload mjolnir-gateway`.
  # RouteReconciler to emit a [[route]] for it. A Deploy.Registry custom_domain
  # whose apex is missing produces no route at all, and the gateway answers the
  # bare apex with 400 "Empty subdomain" — an outage with no error anywhere in
  # the pipeline that created it.
  #
  # startupcentral.build was added at runtime via put_env on 2026-07-20 and never
  # persisted, so it survived only in the running BEAM. The next restart
  # (2026-08-07) regenerated apps.toml without it and took the site down for ~10
  # minutes. Runtime put_env is not a durable config mechanism; this list is.
  gateway_apexes: [
    "vm.worldtree.network",
    "worldtree.network",
    "identikey.io",
    "identikey.me",
    "startupcentral.build",
    "sites.worldtree.network"
  ],
  # Static routes for manually-provisioned apps not in Deploy.Registry. Each is
  # %{fqdn: "zine.identikey.io", vm_id: "<uuid>", port: 3000} (or app_name:).
  gateway_extra_domains: [],

  # IdentiKey sites — content-addressed chunk store + signed-record secret store.
  # See docs/plans/initiatives/identikey-sites.md.
  sites_root: "/var/lib/mjolnir/btrfs/@sites",
  secret_store_root: "/var/lib/mjolnir/btrfs/@sites/keyspace",
  # Plaintext snapshot trees written at publish time by Mjolnir.Sites.Materializer
  # and served directly by the gateway's static file handler. Layout:
  #   <root>/<identikey_fp>/<site_name>/snapshots/<snapshot_hash>/…
  #   <root>/<identikey_fp>/<site_name>/current  → snapshots/<snapshot_hash>
  # A derived cache — safe to delete, rebuildable with mix mjolnir.sites.materialize.
  # Scoped service credentials for unattended Sites publishing (CI). One JSON
  # file per token; only a SHA-256 of the secret is stored. Deliberately on the
  # filesystem rather than Postgres — auth must not depend on an optional
  # sidecar. See Mjolnir.Sites.TokenStore.
  sites_token_dir: "/var/lib/mjolnir/state/sites-tokens",
  sites_materialized_root: "/var/lib/mjolnir/btrfs/@sites/materialized",
  # Snapshot directories kept per site. Older ones are pruned after each
  # publish; the one `current` points at is never pruned. Rollback is a symlink
  # flip as long as the target is still retained.
  sites_snapshot_retention: 5,
  sites_ots_upgrade_interval_ms: 30 * 60 * 1_000,
  # Chunk-store backend behind Mjolnir.Sites.Store. Default keeps blobs on local
  # BTRFS (recrypt LocalFileStorage layout). Switch to
  # Mjolnir.Sites.Storage.Recrypt to HTTP the blob door (mjolnir-blob-door)
  # at recrypt_storage_url. See docs/runbooks/blob-door.md.
  sites_storage_backend: Mjolnir.Sites.Storage.Local,
  # Origin of mjolnir-blob-door (only read by the Recrypt backend).
  # Overridable via MJOLNIR_RECRYPT_STORAGE_URL (e.g. http://10.200.0.1:7222).
  recrypt_storage_url: nil,
  # Real Blake3 (`mjolnir-b3`). Content hashes and IdentiKey fingerprints.
  blake3_bin: "/opt/mjolnir/bin/mjolnir-b3",
  biscuit_bin: "/opt/mjolnir/bin/mjolnir-biscuit",
  # Stable edge identity and delegated operational signing keys. This host
  # path must remain outside btrfs_root so VM/named snapshots never capture it.
  auth_dir: "/var/lib/mjolnir/auth",

  # Forgejo runner — managed as an Erlang Port. Disabled by default so unit
  # tests and dev machines without the binary stay green. Operator enables in
  # prod via runner_enabled: true or MJOLNIR_RUNNER_ENABLED=true.
  runner_enabled: false,
  runner_binary_path: "/usr/local/bin/forgejo-runner-mjolnir",
  runner_config_path: "/etc/mjolnir/runner.yml",
  runner_state_dir: "/var/lib/mjolnir/runner",
  runner_forgejo_url: "http://127.0.0.1:3000",
  # Host Forgejo API for hosted-being write deploy keys. URL falls back to
  # runner_forgejo_url when nil. Token from MJOLNIR_FORGEJO_TOKEN at runtime —
  # never log it, never inject into the guest.
  forgejo_url: nil,
  forgejo_token: nil,
  forgejo_deploy_owner: "VirtueInnova",
  forgejo_deploy_repo: "hypersigil-store-frontend",
  runner_labels: ["ubuntu-24.04:host"],
  runner_max_concurrent_jobs: 1,
  runner_log_level: "info",

  # OTP-managed Postgres sidecar. See lib/mjolnir/postgres/. Disabled by
  # default so unit tests and CI without local Postgres stay green; dev.exs
  # and prod.exs flip it on. Override via MJOLNIR_PG_ENABLED at runtime.
  pg_enabled: false,
  pg_managed: true,
  pg_data_dir: "/var/lib/mjolnir/pg",
  pg_socket_dir: "/var/run/mjolnir",
  pg_log_dir: "/var/log/mjolnir/pg",
  pg_bin_dir: "/usr/bin",
  pg_run_as: nil,
  pg_bootstrap_role: "mjolnir_admin",
  pg_roles: ["mjolnir_admin", "mjolnir_sites"],
  pg_database: "mjolnir",
  pg_pool_size: 10,
  pg_tenant_listen_ip: nil,
  pg_tenants_file: "/var/lib/mjolnir/pg-tenants.json",
  deploy_secrets_dir: "/var/lib/mjolnir/deploy/secrets",
  ecto_repos: [Mjolnir.Repo]

# Allowed host paths for extra_mounts in VM spawn API. Empty = disabled.
# In prod, set to e.g. ["/var/lib/forgejo/data/repositories"], or at runtime
# with MJOLNIR_ALLOWED_MOUNT_PREFIXES (comma separated, see runtime.exs).
config :mjolnir,
  allowed_mount_prefixes: []

# Published UDP ports (`published_ports` on spawn). Kernel DNAT from the
# public interface to a guest. nil range = disabled, like extra_mounts.
# Keep a range below the ephemeral ports (32768+). MJOLNIR_PUBLISHED_PORT_RANGE
# ("20000-20099") and MJOLNIR_PUBLISHED_PORT_INTERFACE override at runtime.
config :mjolnir,
  published_port_range: nil,
  # nil = the interface of the IPv4 default route.
  published_port_interface: nil,
  # Refused inside any range: DNS, DHCP, NTP, HTTPS/QUIC on the gateway,
  # IPsec, mDNS, WireGuard, and the sidecar numbers (API, Postgres, Redis,
  # blob door, AIE). A port a host socket has bound for UDP is refused as well.
  published_port_reserved: [
    53,
    67,
    68,
    123,
    443,
    500,
    4000,
    4500,
    5353,
    5432,
    6379,
    7222,
    7422,
    51820
  ],
  published_ports_max_per_vm: 4,
  published_ports_sync_ms: 15_000

# Edge relay (`mjolnir-relay`). Off until MJOLNIR_RELAY_ENABLED=true and
# MJOLNIR_RELAY_HOST is a certificate name. deploy.sh --relay is the only
# operation that installs or removes the unit and its UDP 443 rule.
config :mjolnir,
  relay_enabled: false,
  relay_host: nil,
  relay_drain_seconds: 30,
  relay_token_max_ttl: 3600

# Syslog ingest. Guests stream RFC 3164 on vsock channel 2. Host apps
# (mjolnir-log) send UDP when udp_port is set; unset = no bind.
# Loopback for host processes; bind 10.200.0.1 so guests can send to
# the hotel IP. :app_log sinks are EventBus-only (no journald double).
# See lib/mjolnir/syslog/.
config :mjolnir, :syslog,
  enabled: true,
  vsock_channel: 2,
  sinks: [:eventbus, :logger],
  app_log_sinks: [:eventbus]

# udp_host: {127, 0, 0, 1},
# udp_port: 3164

# Auth defaults. Issuer is the hosted IdentiKey OP. Keycloak
# (connect.identikey.io) is deprecated; set MJOLNIR_AUTH_ISSUER only to
# point somewhere else. That old host still uses the realm certs URL.
# A set audience requires `aud`. A token that omits it fails at the API.
config :mjolnir, :auth,
  bypass_localhost: false,
  issuer: "https://auth.identikey.me",
  audience: ["mjolnir-cli", "mjolnir-term", "mjolnir"],
  client_id: "mjolnir-term",
  redirect_uri: "https://api.vm.worldtree.network/auth/callback"

import_config "#{config_env()}.exs"
