defmodule Mjolnir.BunMicrokernel.Boot do
  @moduledoc """
  Guest kind `bun_microkernel`: spawn options, the kernel command line, the
  per-VM private directory and serial-log reading for `Mjolnir.VM`.

  ## Spawn options (`Mjolnir.VM.spawn/1`)

  `kind: :bun_microkernel` (also `"bun-microkernel"`) with:

  - `:image_path` — the packed release image (absolute, must exist)
  - `:guest_pin` — the pin it was packed from
  - `:boot_cmdline` — the pin's `cmdline` from guest.json
  - `:entry` — the entry file relative to `/app`
  - `:port` — the app's TCP port, used for readiness
  - `:memory_mb` — default #{128}, floor #{64}
  - `:env_source` — `{:deploy, owner_id, app_slug, target_env}` or
    `{:static, owner_id, env}`

  The caller's map is checked here and stored in owner-scoped escrow before
  any process starts. From then on only the value-free stored source goes
  further.
  """

  import Bitwise

  alias Mjolnir.BunMicrokernel.{Catalog, EnvEscrow, EnvFrame}

  @consumed ~w(kind image_path guest_pin kernel_sha256 boot_cmdline entry port env_source memory_mb vcpus
               base_image snapshot secrets secrets_mode entity_key allow space env)a

  @default_memory_mb 128
  @memory_floor_mb 64
  @default_deadline_ms 30_000
  @exit_re ~r/bun-microkernel: exit (-?\d+)/
  @tail_bytes 4_096

  def default_memory_mb, do: @default_memory_mb
  def memory_floor_mb, do: @memory_floor_mb

  @doc "Is this a spawn request of kind bun_microkernel?"
  def kind?(opts) when is_map(opts),
    do: normalize_kind(Map.get(opts, :kind) || Map.get(opts, "kind")) == :bun_microkernel

  def kind?(opts) when is_list(opts), do: kind?(Map.new(opts))
  def kind?(_), do: false

  def normalize_kind(k) when k in [:bun_microkernel, "bun-microkernel", "bun_microkernel"],
    do: :bun_microkernel

  def normalize_kind(_), do: :other

  @doc "Boot deadline (ms) for agent pong plus app port. `:bun_microkernel_boot_deadline_ms`."
  def deadline_ms,
    do: Application.get_env(:mjolnir, :bun_microkernel_boot_deadline_ms, @default_deadline_ms)

  @doc """
  Validate spawn options and store the env source. Returns options with
  `:kind`, defaults and `:env_source` replaced by the stored source map.
  Errors happen before any process starts.
  """
  @spec prepare_spawn(map() | keyword()) :: {:ok, map()} | {:error, term()}
  def prepare_spawn(opts) when is_list(opts), do: prepare_spawn(Map.new(opts))

  def prepare_spawn(opts) when is_map(opts) do
    get = fn key -> Map.get(opts, key, Map.get(opts, Atom.to_string(key))) end
    memory = parse_int(get.(:memory_mb))
    port = parse_int(get.(:port))
    vcpus = parse_int(get.(:vcpus))

    cond do
      get.(:snapshot) not in [nil, ""] ->
        {:error, :unsupported_guest_kind}

      get.(:extra_mounts) not in [nil, []] ->
        {:error, :unsupported_guest_kind}

      get.(:secrets_mode) not in [nil, :none, "none"] ->
        {:error, :unsupported_guest_kind}

      memory == :error ->
        {:error, :invalid_memory}

      is_integer(memory) and memory < @memory_floor_mb ->
        {:error, {:memory_below_floor, memory}}

      vcpus == :error or (is_integer(vcpus) and vcpus < 1) ->
        {:error, :invalid_vcpus}

      not is_integer(port) or port < 1 or port > 65_535 ->
        {:error, {:invalid_guest_options, :port}}

      (reason = check_image(get.(:image_path))) != :ok ->
        reason

      not is_binary(get.(:guest_pin)) or
          not Regex.match?(~r/\A[A-Za-z0-9][A-Za-z0-9._-]*\z/, get.(:guest_pin)) ->
        {:error, {:invalid_guest_options, :guest_pin}}

      not valid_boot_cmdline?(get.(:boot_cmdline)) ->
        {:error, {:invalid_guest_options, :boot_cmdline}}

      check_entry(get.(:entry)) != :ok ->
        check_entry(get.(:entry))

      true ->
        with {:ok, digest} <- kernel_digest(get.(:guest_pin), get.(:kernel_sha256)),
             {:ok, source} <- check_source(get.(:env_source), get.(:owner_id)),
             {:ok, stored} <- EnvEscrow.store_source(source) do
          owner = elem(source, 1)

          {:ok,
           opts
           |> Map.drop(@consumed ++ Enum.map(@consumed, &Atom.to_string/1))
           |> Map.merge(%{
             kind: :bun_microkernel,
             image_path: Path.expand(get.(:image_path)),
             guest_pin: get.(:guest_pin),
             kernel_sha256: digest,
             base_image: get.(:guest_pin),
             boot_cmdline: get.(:boot_cmdline),
             entry: get.(:entry),
             port: port,
             memory_mb: memory || @default_memory_mb,
             vcpus: vcpus || 1,
             env_source: stored,
             owner_id: owner,
             enable_iroh: false,
             secrets_mode: :none
           })}
        end
    end
  end

  # Direct VM.spawn callers may supply only the immutable pin name. Older
  # callers can also boot a standalone release image without a catalog entry.
  defp kernel_digest(pin, expected) do
    case Catalog.resolve(pin, nil) do
      {:ok, %{pin: ^pin, kernel_sha256: digest}} when expected in [nil, digest] ->
        {:ok, digest}

      {:error, {:base_not_in_catalog, ^pin}} when is_nil(expected) ->
        {:ok, nil}

      {:error, _} = error ->
        error

      _ ->
        {:error, :kernel_pin_mismatch}
    end
  end

  defp parse_int(nil), do: nil
  defp parse_int(n) when is_integer(n), do: n

  defp parse_int(s) when is_binary(s) do
    case Integer.parse(s) do
      {n, ""} -> n
      _ -> :error
    end
  end

  defp parse_int(_), do: :error

  defp check_image(path) when is_binary(path) and path != "" do
    if Path.type(path) == :absolute and File.regular?(path),
      do: :ok,
      else: {:error, :image_missing}
  end

  defp check_image(_), do: {:error, {:invalid_guest_options, :image_path}}

  # The pin's command line is host data, but it is spliced into a kernel
  # command line, so it may not carry what the host appends.
  defp valid_boot_cmdline?(c) when is_binary(c) and byte_size(c) in 1..2048 do
    String.printable?(c) and not String.contains?(c, ["\n", "\r", "\""]) and
      not Regex.match?(~r/(^|\s)(ip|MJ_ENV|BUN_APP)=/, c)
  end

  defp valid_boot_cmdline?(_), do: false

  @doc "Entry relative to /app: no absolute path, `..`, NUL, whitespace or quote."
  def check_entry(entry) when is_binary(entry) and entry != "" do
    parts = Path.split(entry)

    cond do
      Path.type(entry) != :relative ->
        {:error, {:path_not_relative, entry}}

      ".." in parts or "." in parts ->
        {:error, {:path_not_relative, entry}}

      String.contains?(entry, [<<0>>, " ", "\t", "\n", "\r", "\"", "'", "\\"]) ->
        {:error, {:invalid_guest_options, :entry}}

      byte_size(entry) > 512 ->
        {:error, {:invalid_guest_options, :entry}}

      true ->
        :ok
    end
  end

  def check_entry(_), do: {:error, {:invalid_guest_options, :entry}}

  defp check_source({:deploy, owner, app, target}, spawn_owner)
       when is_binary(app) and (is_map(target) or is_nil(target)) do
    with :ok <- same_owner(owner, spawn_owner),
         :ok <- validate_env(target || %{}) do
      {:ok, {:deploy, owner, app, target || %{}}}
    end
  end

  defp check_source({:static, owner, env}, spawn_owner) when is_map(env) or is_nil(env) do
    with :ok <- same_owner(owner, spawn_owner),
         :ok <- validate_env(env || %{}) do
      {:ok, {:static, owner, env || %{}}}
    end
  end

  # No source is an explicitly empty static map for the spawn's owner.
  defp check_source(nil, spawn_owner), do: {:ok, {:static, spawn_owner, %{}}}
  defp check_source(_, _), do: {:error, {:invalid_guest_options, :env_source}}

  defp same_owner(_owner, nil), do: :ok
  defp same_owner(owner, owner), do: :ok
  defp same_owner(_, _), do: {:error, {:invalid_guest_options, :env_owner}}

  defp validate_env(env) do
    case EnvFrame.validate(env) do
      :ok -> :ok
      {:error, reason} -> {:error, {:env_invalid, reason}}
    end
  end

  # ── command line ───────────────────────────────────────────────────

  @doc """
  DNS servers for the guest's network class: `:guest_dns_servers`
  (default 8.8.8.8 and 1.1.1.1, as an ordinary Linux guest). `[]` passes
  none. At most two go on the command line.
  """
  def dns_servers do
    Application.get_env(:mjolnir, :guest_dns_servers, ["8.8.8.8", "1.1.1.1"])
  end

  @doc """
  The full kernel command line:
  `<boot_cmdline> ip=<guest>::<gw>:<mask>::eth0:off[:dns0[:dns1]] MJ_ENV=vsock BUN_APP=/app/<entry>`.

  The gateway is the host sidecar address (`:host_api_ip`) and the mask is
  the VM network's, so the gateway is on-link. The host TAP answers ARP for
  it by proxy, as it does for Linux guests' default route.
  """
  @spec cmdline(String.t(), map(), String.t(), [String.t()]) :: String.t()
  def cmdline(boot_cmdline, %{guest_ip: guest_ip}, entry, dns \\ dns_servers()) do
    dns = dns |> Enum.filter(&ipv4?/1) |> Enum.take(2)

    ip =
      Enum.join(
        [guest_ip, "", gateway(), netmask(), "", "eth0", "off" | dns],
        ":"
      )

    "#{String.trim(boot_cmdline)} ip=#{ip} MJ_ENV=vsock BUN_APP=/app/#{entry}"
  end

  def gateway, do: Application.get_env(:mjolnir, :host_api_ip, "10.200.0.1")

  def netmask(range \\ Mjolnir.Network.network_range()) do
    [_, bits] = String.split(range, "/")
    bits = String.to_integer(bits)
    <<a, b, c, d>> = <<-1 <<< (32 - bits)::32>>
    "#{a}.#{b}.#{c}.#{d}"
  end

  defp ipv4?(s) when is_binary(s),
    do: match?({:ok, _}, :inet.parse_ipv4strict_address(String.to_charlist(s)))

  defp ipv4?(_), do: false

  # ── paths ──────────────────────────────────────────────────────────

  @doc """
  Per-VM directory, mode 0700, holding Cloud Hypervisor's vsock socket
  (`vsock`) and the handoff listener (`vsock_5100`). The socket directory
  itself is shared, so the listener does not live there.
  """
  def private_dir(socket_dir, vm_id), do: Path.join(socket_dir, "#{vm_id}.bunmk")
  def vsock_path(socket_dir, vm_id), do: Path.join(private_dir(socket_dir, vm_id), "vsock")
  def listen_path(vsock_path), do: vsock_path <> "_5100"
  def serial_path(socket_dir, vm_id), do: Path.join(socket_dir, "#{vm_id}_serial.log")

  @doc "Remove and recreate the private directory. Call only once the old VMM is dead."
  def reset_private_dir(dir) do
    _ = File.rm_rf(dir)

    with :ok <- File.mkdir_p(Path.dirname(dir)),
         :ok <- File.mkdir(dir),
         :ok <- File.chmod(dir, 0o700) do
      :ok
    end
  end

  # ── serial ─────────────────────────────────────────────────────────

  @doc "The last exit code `/init` printed, or nil."
  def exit_code(log) when is_binary(log) do
    case Regex.scan(@exit_re, log, capture: :all_but_first) do
      [] -> nil
      matches -> matches |> List.last() |> hd() |> String.to_integer()
    end
  end

  def exit_code(_), do: nil

  @doc "The last #{@tail_bytes} bytes of the serial log, as valid UTF-8."
  def serial_tail(path, bytes \\ @tail_bytes) do
    case File.read(path) do
      {:ok, log} ->
        size = byte_size(log)
        tail = if size > bytes, do: binary_part(log, size - bytes, bytes), else: log
        tail |> String.chunk(:valid) |> Enum.filter(&String.valid?/1) |> Enum.join()

      _ ->
        ""
    end
  end
end
