import Config

# Allow runtime overrides via environment
if btrfs_root = System.get_env("MJOLNIR_BTRFS_ROOT") do
  config :mjolnir, btrfs_root: btrfs_root
end

if prefixes = System.get_env("MJOLNIR_UNIKERNEL_KERNEL_PREFIXES") do
  list =
    prefixes
    |> String.split(",", trim: true)
    |> Enum.map(&String.trim/1)
    |> Enum.reject(&(&1 == ""))

  config :mjolnir, unikernel_kernel_prefixes: list
end

# Host directories a spawn may share into a guest (`extra_mounts`), comma
# separated. Unset leaves config.exs in force (empty = extra_mounts disabled).
# Name each volume exactly, e.g.
# "/var/lib/mjolnir/btrfs/@volumes/catalog-data,/var/lib/mjolnir/volumes/catalog-state".
if prefixes = System.get_env("MJOLNIR_ALLOWED_MOUNT_PREFIXES") do
  list =
    prefixes
    |> String.split(",", trim: true)
    |> Enum.map(&String.trim/1)
    |> Enum.filter(&String.starts_with?(&1, "/"))

  config :mjolnir, allowed_mount_prefixes: list
end

# Published UDP ports. "20000-20099" or one port. A value that does not
# parse leaves the feature disabled; it never widens the range.
if range = System.get_env("MJOLNIR_PUBLISHED_PORT_RANGE") do
  parsed =
    case range |> String.split("-", trim: true) |> Enum.map(&Integer.parse(String.trim(&1))) do
      [{port, ""}] when port in 1..65535 ->
        {port, port}

      [{first, ""}, {last, ""}] when first in 1..65535 and last >= first and last <= 65535 ->
        {first, last}

      _ ->
        nil
    end

  config :mjolnir, published_port_range: parsed
end

if interface = System.get_env("MJOLNIR_PUBLISHED_PORT_INTERFACE") do
  if interface != "", do: config(:mjolnir, published_port_interface: interface)
end

if System.get_env("MJOLNIR_RELAY_ENABLED") == "true" do
  config :mjolnir, relay_enabled: true
end

if host = System.get_env("MJOLNIR_RELAY_HOST") do
  if host != "", do: config(:mjolnir, relay_host: host)
end

# Protected call page (add-call-e2ee §2/§3). Unset origin: no call route on any host.
if origin = System.get_env("MJOLNIR_CALL_ORIGIN") do
  if origin != "", do: config(:mjolnir, call_origin: origin)
end

if relays = System.get_env("MJOLNIR_CALL_RELAYS") do
  if relays != "", do: config(:mjolnir, call_relays: relays)
end

# Trusted-proxy mode is UNSUPPORTED (review 7751cdb2 R1b): requests from these peers are denied
# on the call host; X-Forwarded-Proto is never trusted. docs/runbooks/call-page-ingress.md.
# TLS-only call ingress listener (C3 P1). Unset socket = no listener. Set = origin, owner and
# group must all be valid or startup fails (Mjolnir.CallIngress.Config).
for {env, key} <- [
      {"MJOLNIR_CALL_TLS_INGRESS_SOCKET", :call_tls_ingress_socket},
      {"MJOLNIR_CALL_TLS_INGRESS_OWNER", :call_tls_ingress_owner},
      {"MJOLNIR_CALL_TLS_INGRESS_GROUP", :call_tls_ingress_group}
    ] do
  case System.get_env(env) do
    v when v in [nil, ""] -> :ok
    v -> config(:mjolnir, [{key, v}])
  end
end

if peers = System.get_env("MJOLNIR_CALL_INGRESS_PEERS") do
  if peers != "", do: config(:mjolnir, call_ingress_peers: peers)
end

if bin = System.get_env("MJOLNIR_CLOUD_HYPERVISOR_BIN") do
  config :mjolnir, cloud_hypervisor_bin: bin
end

if socket_dir = System.get_env("MJOLNIR_SOCKET_DIR") do
  config :mjolnir, socket_dir: socket_dir
end

if state_dir = System.get_env("MJOLNIR_STATE_DIR") do
  config :mjolnir, state_dir: state_dir
end

if escrow_dir = System.get_env("MJOLNIR_SECRET_ESCROW_DIR") do
  config :mjolnir, secret_escrow_dir: escrow_dir
end

# MJOLNIR_AUTH_BYPASS_LOCALHOST is ignored. A TCP peer on 127.0.0.1 is
# not the operator: the public gateway dials loopback for site fallback,
# and that splice used to inherit full control-plane scope. Break-glass
# is the Unix socket below. Dev and test opt in separately.
if System.get_env("MJOLNIR_AUTH_BYPASS_LOCALHOST") == "true" do
  IO.warn("MJOLNIR_AUTH_BYPASS_LOCALHOST is set and has no effect")
end

if config_env() == :prod do
  size = String.to_integer(System.get_env("MJOLNIR_TAP_POOL_SIZE", "4"))
  unless size in 0..64, do: raise("MJOLNIR_TAP_POOL_SIZE must be in 0..64")
  config :mjolnir, :tap_pool_size, size

  config :mjolnir,
    operator_socket: System.get_env("MJOLNIR_OPERATOR_SOCKET", "/run/mjolnir/operator.sock"),
    aie_admit_socket: System.get_env("MJOLNIR_AIE_ADMIT_SOCKET", "/run/mjolnir/aie-admit.sock")

  config :mjolnir, isolate_guests: true
end

if port = System.get_env("MJOLNIR_AIE_COMPUTE_PORT") do
  config :mjolnir, aie_compute_port: String.to_integer(port)
end

if ip = System.get_env("MJOLNIR_HOST_API_IP") do
  config :mjolnir, host_api_ip: ip
end

if pub = System.get_env("MJOLNIR_BISCUIT_PUBLIC_HEX") do
  config :mjolnir, biscuit_public_hex: pub
end

if hosts = System.get_env("MJOLNIR_EGRESS_ALLOW_HOSTS") do
  config :mjolnir,
    egress_allow_hosts:
      hosts
      |> String.split(",", trim: true)
      |> Enum.map(&String.trim/1)
end

if issuer = System.get_env("MJOLNIR_AUTH_ISSUER") do
  # IdentiKey sets `aud` to the OAuth client id. `mj` is mjolnir-cli and
  # the browser login is mjolnir-term. A comma-separated
  # MJOLNIR_AUTH_AUDIENCE replaces this list.
  audience =
    case System.get_env("MJOLNIR_AUTH_AUDIENCE") do
      value when is_binary(value) and value != "" ->
        value |> String.split(",", trim: true) |> Enum.map(&String.trim/1)

      _ ->
        ["mjolnir-cli", "mjolnir-term", "mjolnir"]
    end

  config :mjolnir, :auth,
    issuer: issuer,
    audience: audience
end

if client_id = System.get_env("MJOLNIR_AUTH_CLIENT_ID") do
  config :mjolnir, :auth, client_id: client_id
end

if redirect_uri = System.get_env("MJOLNIR_AUTH_REDIRECT_URI") do
  config :mjolnir, :auth, redirect_uri: redirect_uri
end

# Compiled default is already https://auth.identikey.me, client mjolnir-term,
# redirect https://api.vm.worldtree.network/auth/callback. These env vars
# override that. Do not point MJOLNIR_AUTH_ISSUER back at Keycloak.

if api_port = System.get_env("MJOLNIR_API_PORT") do
  config :mjolnir, api_port: String.to_integer(api_port)
end

# Default 4. Raise only after a single reconcile pass stays inside the
# agent budget. Two overlapping passes are what overloaded the host.
if conc = System.get_env("MJOLNIR_RECONCILE_MAX_CONCURRENCY") do
  config :mjolnir, reconcile_max_concurrency: String.to_integer(conc)
end

case System.get_env("MJOLNIR_GATEWAY_ROUTES_ENABLED") do
  "true" -> config :mjolnir, gateway_routes_enabled: true
  "false" -> config :mjolnir, gateway_routes_enabled: false
  _ -> :ok
end

# auto, off or required. Any other text is kept as it is: Serving.query_mode/1
# reads it as required, and the route reconciler warns about it when it starts.
if mode = System.get_env("MJOLNIR_GATEWAY_SERVING_QUERY") do
  config :mjolnir, gateway_serving_query: mode
end

if socket = System.get_env("MJOLNIR_GATEWAY_SERVING_SOCKET") do
  if socket != "", do: config(:mjolnir, gateway_serving_socket: socket)
end

if procs = System.get_env("MJOLNIR_GATEWAY_SERVING_UNIT_PROCS") do
  if procs != "", do: config(:mjolnir, gateway_serving_unit_procs: procs)
end

if names = System.get_env("MJOLNIR_CERT_STORE_NAMES") do
  config :mjolnir, cert_store_names: names
end

# :gateway_apexes is runtime-configurable so an operator can add a custom-domain
# apex DURABLY (e.g. in /etc/mjolnir/env) WITHOUT recompiling/redeploying the
# orchestrator — the value is re-read on every boot, so it survives restarts.
# Dev/test only. Production ignores this list except to log a name the
# gateway has not declared. Add an apex with a [[domain]] block and reload.
# MJOLNIR_GATEWAY_APEXES is a comma-separated apex list; each entry is MERGED
# into (added to) the compile-time default list from config.exs (dedup,
# compile-time defaults first). When the env var is unset (or contributes no
# non-empty entries), the resulting apex list is IDENTICAL to config.exs's.
# Mjolnir.Gateway.Routes.configured_apexes/0 reads this value unchanged.
case System.get_env("MJOLNIR_GATEWAY_APEXES") do
  nil ->
    :ok

  raw ->
    default_apexes =
      Application.get_env(:mjolnir, :gateway_apexes, [
        "vm.worldtree.network",
        "worldtree.network",
        "identikey.io"
      ])

    extra =
      raw
      |> String.split(",")
      |> Enum.map(&String.trim/1)
      |> Enum.reject(&(&1 == ""))

    config :mjolnir, gateway_apexes: Enum.uniq(default_apexes ++ extra)
end

if base_image = System.get_env("MJOLNIR_BASE_IMAGE") do
  config :mjolnir, default_base_image: base_image
end

if guest_agent_bin = System.get_env("MJOLNIR_GUEST_AGENT_BIN") do
  config :mjolnir, guest_agent_bin: guest_agent_bin
end

if initramfs_path = System.get_env("MJOLNIR_INITRAMFS_PATH") do
  config :mjolnir, initramfs_path: initramfs_path
end

if flush_delay = System.get_env("MJOLNIR_DORMANT_FLUSH_DELAY_MS") do
  config :mjolnir, dormant_flush_delay_ms: String.to_integer(flush_delay)
end

if materialized_root = System.get_env("MJOLNIR_SITES_MATERIALIZED_ROOT") do
  config :mjolnir, sites_materialized_root: materialized_root
end

if retention = System.get_env("MJOLNIR_SITES_SNAPSHOT_RETENTION") do
  config :mjolnir, sites_snapshot_retention: String.to_integer(retention)
end

if recrypt_storage_url = System.get_env("MJOLNIR_RECRYPT_STORAGE_URL") do
  config :mjolnir,
    sites_storage_backend: Mjolnir.Sites.Storage.Recrypt,
    recrypt_storage_url: recrypt_storage_url
end

if blake3_bin = System.get_env("MJOLNIR_BLAKE3_BIN") do
  config :mjolnir, blake3_bin: blake3_bin
end

if biscuit_bin = System.get_env("MJOLNIR_BISCUIT_BIN") do
  config :mjolnir, biscuit_bin: biscuit_bin
end

case System.get_env("MJOLNIR_PG_ENABLED") do
  "true" -> config :mjolnir, pg_enabled: true
  "false" -> config :mjolnir, pg_enabled: false
  _ -> :ok
end

if pg_data_dir = System.get_env("MJOLNIR_PG_DATA_DIR") do
  config :mjolnir, pg_data_dir: pg_data_dir
end

if pg_socket_dir = System.get_env("MJOLNIR_PG_SOCKET_DIR") do
  config :mjolnir, pg_socket_dir: pg_socket_dir
end

if pg_bin_dir = System.get_env("MJOLNIR_PG_BIN_DIR") do
  config :mjolnir, pg_bin_dir: pg_bin_dir
end

if pg_run_as = System.get_env("MJOLNIR_PG_RUN_AS") do
  config :mjolnir, pg_run_as: pg_run_as
end

if pg_tenant_listen_ip = System.get_env("MJOLNIR_PG_TENANT_LISTEN_IP") do
  config :mjolnir, pg_tenant_listen_ip: pg_tenant_listen_ip
end

if pg_tenants_file = System.get_env("MJOLNIR_PG_TENANTS_FILE") do
  config :mjolnir, pg_tenants_file: pg_tenants_file
end

if deploy_secrets_dir = System.get_env("MJOLNIR_DEPLOY_SECRETS_DIR") do
  config :mjolnir, deploy_secrets_dir: deploy_secrets_dir
end

if pg_tenant_listen = System.get_env("MJOLNIR_PG_TENANT_LISTEN_IP") do
  config :mjolnir, pg_tenant_listen_ip: pg_tenant_listen
end

if syslog_udp_port = System.get_env("MJOLNIR_SYSLOG_UDP_PORT") do
  config :mjolnir, :syslog,
    udp_host: System.get_env("MJOLNIR_SYSLOG_UDP_HOST", "127.0.0.1"),
    udp_port: String.to_integer(syslog_udp_port)
end

# Host Forgejo token for repo deploy keys (add-honor-git-remote). Never log it.
# Skip in test so a developer shell token cannot hit live Forgejo from mix test.
if config_env() != :test do
  if token = System.get_env("MJOLNIR_FORGEJO_TOKEN") do
    config :mjolnir, forgejo_token: token
  end
end

if url = System.get_env("MJOLNIR_FORGEJO_URL") do
  config :mjolnir, forgejo_url: url
end

# Each instance must use a sibling slice and a disjoint scope prefix.
if slice = System.get_env("MJOLNIR_VMM_SLICE") do
  config :mjolnir, vmm_slice: slice
end

if prefix = System.get_env("MJOLNIR_VMM_SCOPE_PREFIX") do
  config :mjolnir, vmm_scope_prefix: prefix
end

# Share guest. runtime.exs cannot import_config, so the parser stays here.
# Defaults stay nil unless both env vars are set. Neither port may be 7222.
parse_lan_files_port = fn value ->
  case Integer.parse(value) do
    {port, ""} when port in 1..65535 and port != 7222 -> {:ok, port}
    _ -> :error
  end
end

lan_files =
  case String.split(System.get_env("MJOLNIR_LAN_FILES") || "", ",") do
    [vm_id, interface, publish, http] when vm_id != "" and interface != "" ->
      with {:ok, publish_port} <- parse_lan_files_port.(publish),
           {:ok, http_port} <- parse_lan_files_port.(http) do
        %{vm_id: vm_id, interface: interface, publish_port: publish_port, http_port: http_port}
      else
        _ -> nil
      end

    _ ->
      nil
  end

config :mjolnir,
  lan_files: lan_files,
  lan_files_bin: System.get_env("MJOLNIR_LAN_FILES_BIN")
