defmodule Mjolnir.Gateway.Config do
  @moduledoc """
  Asks the gateway binary what it would load.

  When `:gateway_routes_enabled` is false the binary is not run. Callers use
  the configured apex list, and a reservation check sees no hosts. When it is
  true, any failure — including a missing binary, a timeout, a non-zero exit,
  or a payload whose `version` is not 1 — is `:gateway_config_unreadable`.
  An empty stdout is a failure. A successful payload is returned whole; a
  partial object never becomes an apex list.
  """

  require Logger

  alias Mjolnir.Gateway.Hosts

  @default_toml "/etc/mjolnir/gateway.toml"
  @default_bin "/usr/local/bin/mjolnir-gateway"
  @default_state "/var/lib/mjolnir-gateway"
  @check_timeout 10_000
  @kinds ~w(local iroh parked reject)

  @spec routes_enabled?(keyword()) :: boolean()
  def routes_enabled?(opts \\ []) do
    Keyword.get(
      opts,
      :routes_enabled,
      Application.get_env(:mjolnir, :gateway_routes_enabled, false)
    )
  end

  @spec base_path(keyword()) :: String.t()
  def base_path(opts \\ []) do
    Keyword.get(opts, :config) ||
      Process.get(:mjolnir_gateway_toml_path) ||
      nonempty(System.get_env("GATEWAY_CONFIG")) ||
      Application.get_env(:mjolnir, :gateway_toml_path, @default_toml)
  end

  @spec dropin_dir(keyword()) :: String.t()
  def dropin_dir(opts \\ []) do
    Keyword.get(opts, :dropin_dir) ||
      Process.get(:mjolnir_gateway_config_d) ||
      nonempty(System.get_env("GATEWAY_CONFIG_D")) ||
      Path.join(Path.dirname(base_path(opts)), "gateway.d")
  end

  @spec state_dir(keyword()) :: String.t()
  def state_dir(opts \\ []) do
    Keyword.get(opts, :state_dir) ||
      Process.get(:mjolnir_gateway_state_dir) ||
      nonempty(System.get_env("MJOLNIR_GATEWAY_STATE_DIR")) ||
      Application.get_env(:mjolnir, :gateway_state_dir, @default_state)
  end

  @spec applied_config_path(keyword()) :: String.t()
  def applied_config_path(opts \\ []), do: Path.join(state_dir(opts), "applied-config")

  @doc """
  `config check --json`. With routes disabled this does not run a program and
  returns the configured apex list with no hosts.
  """
  @spec check(keyword()) :: {:ok, map()} | {:error, :gateway_config_unreadable}
  def check(opts \\ []) do
    if routes_enabled?(opts) do
      run_check(opts)
    else
      {:ok, configured_snapshot()}
    end
  end

  @spec apex_suffixes(keyword()) :: {:ok, [String.t()]} | {:error, :gateway_config_unreadable}
  def apex_suffixes(opts \\ []) do
    case check(opts) do
      {:ok, body} ->
        case suffixes_of(body) do
          {:ok, suffixes} ->
            {:ok, suffixes}

          :error ->
            {:error, :gateway_config_unreadable}
        end

      _ ->
        {:error, :gateway_config_unreadable}
    end
  end

  @spec reserved_hosts(keyword()) ::
          {:ok, MapSet.t()} | {:error, :gateway_config_unreadable}
  def reserved_hosts(opts \\ []) do
    generated = generated_source(opts)

    case check(opts) do
      {:ok, body} -> {:ok, reserved_set(body, generated)}
      _ -> {:error, :gateway_config_unreadable}
    end
  end

  @spec reserved_set(map(), String.t()) :: MapSet.t()
  def reserved_set(body, generated_source) do
    body
    |> hosts_of()
    |> Enum.filter(fn host ->
      host_field(host, "kind") == "route" and host_field(host, "source") != generated_source
    end)
    |> Enum.map(&host_field(&1, "fqdn"))
    |> Enum.filter(&is_binary/1)
    |> MapSet.new()
  end

  @spec generated_source(keyword()) :: String.t()
  def generated_source(opts \\ []) do
    path =
      Keyword.get(opts, :path) ||
        Application.get_env(:mjolnir, :gateway_routes_path, "/etc/mjolnir/gateway.d/apps.toml")

    "gateway.d/" <> Path.basename(path)
  end

  @spec hosts_of(map()) :: [map()]
  def hosts_of(body) do
    case Map.get(body, "hosts") || Map.get(body, :hosts) do
      list when is_list(list) -> list
      _ -> []
    end
  end

  @spec host_field(map(), String.t()) :: term()
  def host_field(host, key) when is_map(host) do
    Map.get(host, key) || Map.get(host, String.to_atom(key))
  end

  def host_field(_, _), do: nil

  @doc "`config classify HOST`. Exit 0 and one of the four words, or an error."
  @spec classify_host(String.t(), keyword()) ::
          {:ok, :local | :iroh | :parked | :reject} | {:error, :gateway_config_unreadable}
  def classify_host(host, opts \\ []) when is_binary(host) do
    args = ["config", "classify", host, "--config", base_path(opts)]

    cond do
      not routes_enabled?(opts) and not is_function(Keyword.get(opts, :runner), 1) ->
        {:error, :gateway_config_unreadable}

      true ->
        case exec(args, opts) do
          {:ok, stdout, _stderr, 0} ->
            case String.trim(stdout) do
              word when word in @kinds -> {:ok, String.to_existing_atom(word)}
              _ -> {:error, :gateway_config_unreadable}
            end

          _ ->
            {:error, :gateway_config_unreadable}
        end
    end
  end

  @doc """
  `config classify --json HOST`: the class of a host, whether this gateway
  orders requested names, and the declared issuer of the name, from one run of
  the tolerant loader. `:unsupported` is a binary without `--json`, which its
  argument parser refuses with exit 2.
  """
  @spec classify_declared(String.t(), keyword()) ::
          {:ok, %{class: String.t(), http01: boolean(), declared: map() | nil}}
          | {:error, :unsupported | :gateway_config_unreadable}
  def classify_declared(host, opts \\ []) when is_binary(host) do
    if routes_enabled?(opts) or is_function(Keyword.get(opts, :runner), 1) do
      case exec(["config", "classify", "--json", host, "--config", base_path(opts)], opts) do
        {:ok, stdout, _stderr, 0} -> decode_declared(stdout, host)
        {:ok, _stdout, _stderr, 2} -> {:error, :unsupported}
        _ -> {:error, :gateway_config_unreadable}
      end
    else
      {:error, :unsupported}
    end
  end

  defp decode_declared(stdout, host) do
    with {:ok, %{"version" => 1, "host" => ^host, "class" => class, "http01" => http01} = body}
         when class in @kinds and is_boolean(http01) <- Jason.decode(String.trim(stdout)),
         {:ok, declared} <- declared(Map.fetch(body, "declared")) do
      {:ok, %{class: class, http01: http01, declared: declared}}
    else
      _ -> {:error, :gateway_config_unreadable}
    end
  end

  defp declared({:ok, nil}), do: {:ok, nil}

  defp declared({:ok, %{"issuer" => issuer, "declared_by" => by} = declared})
       when issuer in [nil, "dns-01", "http-01", "manual"] and
              by in ["pin", "cert", "domain", "request"] do
    reason = declared["reason"]

    if reason in [nil, "not_in_pin", "certificates_none", "wildcard_needs_dns01"],
      do: {:ok, %{issuer: issuer, declared_by: by, reason: reason}},
      else: :error
  end

  defp declared(_), do: :error

  @doc "Write `content` beside the base file and `config check` it. Removes the temp file."
  @spec validate_document(String.t(), keyword()) :: :ok | {:error, :gateway_config_unreadable}
  def validate_document(content, opts \\ []) when is_binary(content) do
    base = base_path(opts)
    dir = Path.dirname(base)
    name = Path.basename(base) <> "." <> unique() <> ".candidate"
    path = Path.join(dir, name)

    with :ok <- File.mkdir_p(dir),
         :ok <- File.write(path, content),
         {:ok, _} <- check(Keyword.put(opts, :config, path)) do
      _ = File.rm(path)
      :ok
    else
      _ ->
        _ = File.rm(path)
        {:error, :gateway_config_unreadable}
    end
  end

  @doc """
  A TCP backend is `{dotted_or_canonical_address, port}`.

  IPv4-mapped IPv6, in any spelling `:inet` accepts, becomes dotted IPv4.
  `unix:` is `{:unix, path}` and is not a VM address. `:error` is an
  unparseable TCP backend.
  """
  @spec parse_backend(term()) ::
          {:ok, {String.t(), 1..65535}} | {:ok, {:unix, String.t()}} | :error
  def parse_backend(backend) when is_binary(backend) do
    trimmed = String.trim(backend)

    cond do
      String.starts_with?(trimmed, "unix:") ->
        {:ok, {:unix, String.replace_prefix(trimmed, "unix:", "")}}

      true ->
        parse_tcp(trimmed)
    end
  end

  def parse_backend(_), do: :error

  @doc "Canonical address text. IPv4-mapped forms become dotted IPv4."
  @spec normalize_addr(String.t()) :: String.t() | nil
  def normalize_addr(addr) when is_binary(addr) do
    case :inet.parse_address(String.to_charlist(String.trim(addr))) do
      {:ok, tuple} -> format_addr(tuple)
      _ -> nil
    end
  end

  def normalize_addr(_), do: nil

  @doc "One checked document: reserved route names and declared apexes."
  @spec admission_snapshot(keyword()) ::
          {:ok, %{reserved: MapSet.t(), apexes: [String.t()]}}
          | {:error, :gateway_config_unreadable}
  def admission_snapshot(opts \\ []) do
    case check(opts) do
      {:ok, body} ->
        case suffixes_of(body) do
          {:ok, apexes} ->
            {:ok, %{reserved: reserved_set(body, generated_source(opts)), apexes: apexes}}

          :error ->
            {:error, :gateway_config_unreadable}
        end

      _ ->
        {:error, :gateway_config_unreadable}
    end
  end

  @doc false
  @spec host_complete?(term()) :: boolean()
  def host_complete?(host) when is_map(host) do
    fqdn = host_field(host, "fqdn")
    backend = host_field(host, "backend")
    kind = host_field(host, "kind")

    is_binary(fqdn) and fqdn != "" and is_binary(backend) and backend != "" and
      kind in ["route", "alias"]
  end

  def host_complete?(_), do: false

  @doc """
  The fresh check lists a route for `fqdn`, and every route for that name is
  `ip`:`port`. Another TCP address, a unix socket, or an unparseable backend
  means the name is not confirmed. Aliases are not routes. Exact duplicates are.
  """
  @spec serves_unambiguous?(map(), String.t(), String.t(), integer()) :: boolean()
  def serves_unambiguous?(body, fqdn, ip, port)
      when is_map(body) and is_binary(fqdn) and is_binary(ip) and is_integer(port) do
    case route_declarations(body, fqdn) do
      [] ->
        false

      routes ->
        wanted = {normalize_addr(ip), port}

        Enum.all?(routes, fn host ->
          parse_backend(host_field(host, "backend")) == {:ok, wanted}
        end)
    end
  end

  def serves_unambiguous?(_, _, _, _), do: false

  @doc "Every route declaration by name: `%{fqdn => [{parsed_backend, source}]}`."
  @spec route_index(map()) :: %{String.t() => [{term(), term()}]}
  def route_index(body) do
    for host <- hosts_of(body),
        host_field(host, "kind") == "route",
        name = normal_fqdn(host_field(host, "fqdn")),
        reduce: %{} do
      index ->
        entry = {parse_backend(host_field(host, "backend")), host_field(host, "source")}
        Map.update(index, name, [entry], &(&1 ++ [entry]))
    end
  end

  @doc "Source of a route for `fqdn` that is not `ip`:`port`, when the body names one."
  @spec conflicting_source(map(), String.t(), String.t(), integer()) :: String.t() | nil
  def conflicting_source(body, fqdn, ip, port)
      when is_map(body) and is_binary(fqdn) and is_binary(ip) and is_integer(port) do
    wanted = {normalize_addr(ip), port}

    Enum.find_value(route_declarations(body, fqdn), fn host ->
      if parse_backend(host_field(host, "backend")) == {:ok, wanted} do
        nil
      else
        case host_field(host, "source") do
          source when is_binary(source) and source != "" -> source
          _ -> nil
        end
      end
    end)
  end

  def conflicting_source(_, _, _, _), do: nil

  defp route_declarations(body, fqdn) do
    name = normal_fqdn(fqdn)

    Enum.filter(hosts_of(body), fn host ->
      host_field(host, "kind") == "route" and normal_fqdn(host_field(host, "fqdn")) == name
    end)
  end

  defp normal_fqdn(name) when is_binary(name) do
    name |> String.trim() |> String.trim_trailing(".") |> String.downcase()
  end

  defp normal_fqdn(_), do: nil

  defp parse_tcp(backend) do
    # `:inet` drops an IPv6 scope, which would make two interfaces compare equal.
    with {:ok, {host, port}} <- split_host_port(backend),
         false <- String.contains?(host, "%"),
         {:ok, tuple} <- :inet.parse_address(String.to_charlist(host)) do
      {:ok, {format_addr(tuple), port}}
    else
      _ -> :error
    end
  end

  defp split_host_port(backend) do
    case Regex.run(~r/\A\[([^\]]+)\]:(\d+)\z/, backend) ||
           Regex.run(~r/\A([^:]+):(\d+)\z/, backend) do
      [_, host, port] ->
        case Integer.parse(port) do
          {n, ""} when n > 0 and n < 65_536 -> {:ok, {host, n}}
          _ -> :error
        end

      _ ->
        :error
    end
  end

  defp format_addr({a, b, c, d}), do: "#{a}.#{b}.#{c}.#{d}"

  # IPv4-mapped IPv6: ::ffff:0:0/96. The last 32 bits are the IPv4 address.
  defp format_addr({0, 0, 0, 0, 0, 0xFFFF, hi, lo}) do
    "#{div(hi, 256)}.#{rem(hi, 256)}.#{div(lo, 256)}.#{rem(lo, 256)}"
  end

  defp format_addr(tuple) when is_tuple(tuple) do
    tuple |> :inet.ntoa() |> List.to_string()
  end

  @spec backend_ip(term()) :: String.t() | nil
  def backend_ip(backend) do
    case parse_backend(backend) do
      {:ok, {ip, _port}} when is_binary(ip) -> ip
      _ -> nil
    end
  end

  defp run_check(opts) do
    args = ["config", "check", "--json", "--config", base_path(opts)]
    args = replace_args(args, Keyword.get(opts, :replace))

    case exec(args, opts) do
      {:ok, stdout, _stderr, 0} ->
        case decode_check(stdout) do
          {:ok, body} = ok ->
            log_undeclared_once(body)
            ok

          other ->
            other
        end

      _ ->
        {:error, :gateway_config_unreadable}
    end
  end

  defp replace_args(args, {file, candidate}) when is_binary(file) and is_binary(candidate) do
    args ++ ["--replace", file <> "=" <> candidate]
  end

  defp replace_args(args, _), do: args

  defp decode_check(stdout) do
    case Jason.decode(String.trim(stdout)) do
      {:ok, %{"version" => 1, "apexes" => apexes, "hosts" => hosts, "digest" => digest} = body}
      when is_list(apexes) and is_list(hosts) and is_binary(digest) ->
        if digest =~ ~r/^[0-9a-f]{64}$/ and match?({:ok, _}, Hosts.from_check(body)) do
          {:ok, body}
        else
          {:error, :gateway_config_unreadable}
        end

      _ ->
        {:error, :gateway_config_unreadable}
    end
  end

  defp exec(args, opts) do
    case Keyword.get(opts, :runner) do
      fun when is_function(fun, 1) ->
        fun.(args)

      _ ->
        port_exec(args, opts)
    end
  end

  @doc "Run argv under GNU timeout. The limit owns the process group."
  @spec exec_group([String.t()], keyword()) ::
          {:ok, String.t(), String.t(), integer()} | {:error, :gateway_config_unreadable}
  def exec_group([bin | args], opts) when is_binary(bin) do
    open_session(bin, args, opts)
  end

  def exec_group(_, _), do: {:error, :gateway_config_unreadable}

  # GNU timeout puts the command in its own group and KILLs that group when
  # the limit elapses, including a child that ignores TERM. Its clock keeps
  # running if this process dies. A remaining time of zero is not started:
  # GNU timeout treats 0 as no limit. Stderr is sent to /dev/null and is not
  # part of the JSON on stdout.
  @port_grace 500

  defp port_exec(args, opts) do
    bin = Keyword.get(opts, :bin, Application.get_env(:mjolnir, :gateway_bin, @default_bin))
    open_session(bin, args, opts)
  end

  defp open_session(bin, args, opts) do
    try do
      timeout = Keyword.get(opts, :timeout, @check_timeout)
      deadline = Keyword.get(opts, :deadline, System.monotonic_time(:millisecond) + timeout)
      remaining = deadline - System.monotonic_time(:millisecond)

      if remaining <= 0 do
        {:error, :gateway_config_unreadable}
      else
        case System.find_executable("timeout") do
          timeout_bin when is_binary(timeout_bin) ->
            seconds = :erlang.float_to_binary(remaining / 1000, decimals: 3)

            sh = System.find_executable("sh") || "/bin/sh"

            port =
              Port.open({:spawn_executable, sh}, [
                :binary,
                :exit_status,
                :hide,
                {:args,
                 [
                   "-c",
                   ~s(exec "$0" "$@" 2>/dev/null),
                   timeout_bin,
                   "-s",
                   "KILL",
                   seconds,
                   bin | args
                 ]},
                {:env, child_env(opts)}
              ])

            collect(port, deadline + @port_grace, "")

          _ ->
            {:error, :gateway_config_unreadable}
        end
      end
    rescue
      _ -> {:error, :gateway_config_unreadable}
    catch
      _, _ -> {:error, :gateway_config_unreadable}
    end
  end

  defp collect(port, deadline, acc) do
    remaining = deadline - System.monotonic_time(:millisecond)

    if remaining <= 0 do
      close_port(port)
      {:error, :gateway_config_unreadable}
    else
      receive do
        {^port, {:data, chunk}} ->
          collect(port, deadline, acc <> chunk)

        {^port, {:exit_status, code}} ->
          {:ok, acc, "", code}
      after
        remaining ->
          close_port(port)
          {:error, :gateway_config_unreadable}
      end
    end
  end

  defp close_port(port) do
    if is_list(Port.info(port)), do: Port.close(port)
    :ok
  rescue
    _ -> :ok
  end

  defp child_env(opts) do
    base = base_path(opts)
    dropin = dropin_dir(opts)

    System.get_env()
    |> Map.put("GATEWAY_CONFIG", base)
    |> Map.put("GATEWAY_CONFIG_D", dropin)
    |> Map.put(
      "BIN",
      Keyword.get(opts, :bin, Application.get_env(:mjolnir, :gateway_bin, @default_bin))
    )
    |> Enum.map(fn {k, v} -> {String.to_charlist(k), String.to_charlist(v)} end)
  end

  defp configured_snapshot do
    apexes =
      Application.get_env(:mjolnir, :gateway_apexes, [
        "vm.worldtree.network",
        "worldtree.network",
        "identikey.io"
      ])

    %{
      "version" => 1,
      "digest" => String.duplicate("0", 64),
      "apexes" =>
        Enum.map(apexes, &%{"suffix" => &1, "fallthrough" => "none", "wildcard" => false}),
      "names" => [],
      "hosts" => [],
      "source" => "configured"
    }
  end

  defp suffixes_of(body) do
    apexes = Map.get(body, "apexes") || Map.get(body, :apexes)

    if is_list(apexes) do
      suffixes = Enum.map(apexes, &apex_suffix/1)
      if Enum.all?(suffixes, &is_binary/1), do: {:ok, suffixes}, else: :error
    else
      :error
    end
  end

  defp apex_suffix(%{"suffix" => suffix}) when is_binary(suffix), do: suffix
  defp apex_suffix(%{suffix: suffix}) when is_binary(suffix), do: suffix
  defp apex_suffix(_), do: nil

  defp log_undeclared_once(body) do
    case suffixes_of(body) do
      {:ok, suffixes} -> log_undeclared(suffixes)
      _ -> :ok
    end
  end

  defp log_undeclared(declared) do
    case System.get_env("MJOLNIR_GATEWAY_APEXES") do
      nil ->
        :ok

      raw ->
        raw
        |> String.split(",")
        |> Enum.map(&String.trim/1)
        |> Enum.reject(&(&1 == ""))
        |> Enum.reject(&(&1 in declared))
        |> Enum.each(&log_one_undeclared/1)
    end
  end

  defp log_one_undeclared(name) do
    key = {__MODULE__, :undeclared, name}

    unless :persistent_term.get(key, false) do
      :persistent_term.put(key, true)

      Logger.warning(
        "MJOLNIR_GATEWAY_APEXES names #{name}, which the gateway has not declared. " <>
          "Add a [[domain]] and reload the gateway."
      )
    end
  end

  defp nonempty(value) when is_binary(value) and value != "", do: value
  defp nonempty(_), do: nil

  defp unique, do: Integer.to_string(System.unique_integer([:positive]))
end
