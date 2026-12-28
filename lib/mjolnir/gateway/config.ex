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

  @spec backend_ip(term()) :: String.t() | nil
  def backend_ip(backend) when is_binary(backend) do
    case String.split(backend, ":", parts: 2) do
      [ip, port] ->
        if ip =~ ~r/^\d{1,3}(\.\d{1,3}){3}$/ and port =~ ~r/^\d+$/, do: ip, else: nil

      _ ->
        nil
    end
  end

  def backend_ip(_), do: nil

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
        if digest =~ ~r/^[0-9a-f]{64}$/ do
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

  # mjolnir.service sets ProtectSystem=strict. /tmp is not writable; /tmp/mjolnir
  # is. Stderr is discarded on /dev/null so a check needs no temp file, and a
  # gateway log line cannot be parsed as the JSON document. Setup stays inside
  # the rescue so a bad path returns an error instead of raising.
  defp port_exec(args, opts) do
    try do
      timeout = Keyword.get(opts, :timeout, @check_timeout)
      env = child_env(opts)

      port =
        Port.open({:spawn_executable, "/bin/sh"}, [
          :binary,
          :exit_status,
          :hide,
          {:args, ["-c", ~s(exec "$BIN" "$@" 2>/dev/null), "sh" | args]},
          {:env, env}
        ])

      collect(port, timeout, "")
    rescue
      _ -> {:error, :gateway_config_unreadable}
    catch
      _, _ -> {:error, :gateway_config_unreadable}
    end
  end

  defp collect(port, timeout, acc) do
    receive do
      {^port, {:data, chunk}} ->
        collect(port, timeout, acc <> chunk)

      {^port, {:exit_status, code}} ->
        {:ok, acc, "", code}
    after
      timeout ->
        kill_port(port)
        {:error, :gateway_config_unreadable}
    end
  end

  defp kill_port(port) do
    case Port.info(port, :os_pid) do
      {:os_pid, pid} when is_integer(pid) ->
        System.cmd("kill", ["-TERM", Integer.to_string(pid)], stderr_to_stdout: true)
        Process.sleep(50)
        System.cmd("kill", ["-KILL", Integer.to_string(pid)], stderr_to_stdout: true)

      _ ->
        :ok
    end

    Port.close(port)
  rescue
    _ -> :ok
  catch
    _, _ -> :ok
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
