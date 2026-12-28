defmodule Mjolnir.Gateway.Publisher do
  @moduledoc false

  require Logger

  alias Mjolnir.Deploy.Registry
  alias Mjolnir.Gateway.Config
  alias Mjolnir.Gateway.Routes

  @confirm_timeout 10_000
  @confirm_poll 100

  @spec render(keyword()) ::
          {:ok, [Routes.Route.t()], :confirmed | :pending} | {:error, term()}
  def render(opts \\ []) do
    path = Keyword.get(opts, :path, Application.get_env(:mjolnir, :gateway_routes_path, "/etc/mjolnir/gateway.d/apps.toml"))
    running = Keyword.get(opts, :running_vm_ids, [])

    if running == :unknown do
      Logger.warning(
        "Gateway.Routes: running-VM set is unknown; keeping existing #{path} rather than rendering a possible wipe"
      )

      {:error, :running_vms_unknown}
    else
      publish(path, running, opts)
    end
  end

  @doc "Stop retiring VMs that the confirmed hosts do not point at. Never the current VM."
  @spec retire([map()], [map()], keyword()) :: :ok
  def retire(entries, hosts, opts \\ []) do
    ip_resolver = Keyword.get(opts, :ip_resolver, &Mjolnir.Network.allocate_ip/1)
    stop = Keyword.get(opts, :stop, &Mjolnir.VM.stop/1)
    complete = Keyword.get(opts, :complete, &Registry.complete_retirement/2)
    pointed = pointed_ips(hosts)

    Enum.each(entries, fn entry ->
      current = Map.get(entry, :service_vm_id)
      done =
        entry
        |> Map.get(:retiring, [])
        |> Enum.filter(&is_binary/1)
        |> Enum.filter(&(&1 != current))
        |> Enum.filter(fn id ->
          ip = ip_resolver.(id)
          ip not in pointed and stopped?(stop.(id))
        end)

      if done != [] do
        complete.(Map.get(entry, :app_name), done)
      end
    end)
  end

  defp publish(path, running, opts) do
    with {:ok, checked} <- gateway(opts, %{}),
         {:ok, apexes} <- suffixes(checked),
         routes <- build(opts, running, apexes, checked),
         id <- publication_id(),
         toml <- Routes.render_toml(routes, id),
         :ok <- write_candidate(path, id, toml),
         candidate = candidate_path(path, id),
         {:ok, replaced} <- gateway(opts, %{replace: {Path.basename(path), candidate}}),
         :ok <- intended(routes, replaced),
         :ok <- File.rename(candidate, path),
         :ok <- reload(opts) do
      case confirm(path, id, opts) do
        {:ok, fresh} ->
          entries = Keyword.get_lazy(opts, :registry_entries, fn -> registry_entries() end)
          retire(entries, Config.hosts_of(fresh), opts)
          {:ok, routes, :confirmed}

        {:error, :unconfirmed} ->
          Logger.warning("Gateway.Routes: publication #{id} was not confirmed; leaving both generations running")
          {:ok, routes, :pending}
      end
    else
      {:error, reason} = err ->
        cleanup_candidates(path)
        Logger.warning("Gateway.Routes: publication refused (#{inspect(reason)}); apps.toml unchanged")
        err

      other ->
        cleanup_candidates(path)
        {:error, other}
    end
  end

  defp build(opts, running, apexes, checked) do
    entries = Keyword.get_lazy(opts, :registry_entries, fn -> registry_entries() end)
    extra = Keyword.get(opts, :extra_domains, Application.get_env(:mjolnir, :gateway_extra_domains, []))
    ip = Keyword.get(opts, :ip_resolver, &Mjolnir.Network.allocate_ip/1)
    reserved = Config.reserved_set(checked, Config.generated_source(opts))

    Routes.build_routes(entries, extra, running, apexes, ip, reserved: reserved)
  end

  defp intended(routes, checked) do
    hosts = Config.hosts_of(checked)

    missing =
      Enum.reject(routes, fn route ->
        fqdn = Routes.route_fqdn(route)

        Enum.any?(hosts, fn host ->
          Config.host_field(host, "fqdn") == fqdn and
            Config.host_field(host, "backend") == route.backend
        end)
      end)

    if missing == [] do
      :ok
    else
      {:error, :route_not_in_check}
    end
  end

  defp confirm(path, id, opts) do
    deadline = System.monotonic_time(:millisecond) + Keyword.get(opts, :confirm_timeout, @confirm_timeout)
    poll = Keyword.get(opts, :confirm_poll, @confirm_poll)
    await(path, id, opts, deadline, poll)
  end

  defp await(path, id, opts, deadline, poll) do
    with {:ok, body} <- File.read(path),
         true <- Routes.publication_current?(body, id),
         {:ok, fresh} <- gateway(opts, %{}),
         {:ok, applied} <- read_applied(opts),
         true <- String.trim(applied) == fresh["digest"] do
      {:ok, fresh}
    else
      _ ->
        if System.monotonic_time(:millisecond) >= deadline do
          {:error, :unconfirmed}
        else
          Process.sleep(poll)
          await(path, id, opts, deadline, poll)
        end
    end
  end

  defp gateway(opts, call) do
    case Keyword.get(opts, :check) do
      fun when is_function(fun, 1) ->
        case fun.(call) do
          {:ok, body} = ok when is_map(body) ->
            if is_list(body["apexes"] || body[:apexes]) and is_list(Config.hosts_of(body)) do
              ok
            else
              {:error, :gateway_config_unreadable}
            end

          {:error, :gateway_config_unreadable} ->
            {:error, :gateway_config_unreadable}

          _ ->
            {:error, :gateway_config_unreadable}
        end

      _ ->
        Config.check(check_opts(opts, call))
    end
  end

  defp check_opts(opts, %{replace: {file, candidate}}) do
    [routes_enabled: true, replace: {file, candidate}] ++ Keyword.take(opts, [:runner, :bin, :config, :timeout])
  end

  defp check_opts(opts, _) do
    [routes_enabled: true] ++ Keyword.take(opts, [:runner, :bin, :config, :timeout])
  end

  defp suffixes(body) do
    apexes = body["apexes"] || body[:apexes] || []

    suffixes =
      Enum.map(apexes, fn
        %{"suffix" => suffix} when is_binary(suffix) -> suffix
        %{suffix: suffix} when is_binary(suffix) -> suffix
        _ -> nil
      end)

    if suffixes != [] and Enum.all?(suffixes, &is_binary/1) do
      {:ok, suffixes}
    else
      {:error, :gateway_config_unreadable}
    end
  end

  defp write_candidate(path, id, toml) do
    candidate = candidate_path(path, id)

    with :ok <- File.mkdir_p(Path.dirname(path)),
         :ok <- File.write(candidate, toml) do
      :ok
    else
      {:error, reason} -> {:error, reason}
    end
  end

  defp candidate_path(path, id) do
    Path.join(Path.dirname(path), Path.basename(path) <> "." <> id <> ".candidate")
  end

  defp cleanup_candidates(path) do
    dir = Path.dirname(path)
    base = Path.basename(path)

    case File.ls(dir) do
      {:ok, names} ->
        Enum.each(names, fn name ->
          if String.starts_with?(name, base <> ".") and String.ends_with?(name, ".candidate") do
            _ = File.rm(Path.join(dir, name))
          end
        end)

      _ ->
        :ok
    end
  end

  defp reload(opts) do
    fun = Keyword.get(opts, :reload, &default_reload/0)
    fun.()
    :ok
  end

  defp default_reload do
    case System.cmd("systemctl", ["reload", "mjolnir-gateway"], stderr_to_stdout: true) do
      {_, 0} -> :ok
      {out, code} -> Logger.warning("Gateway.Routes: reload exited #{code}: #{out}")
    end
  rescue
    e -> Logger.warning("Gateway.Routes: reload failed: #{Exception.message(e)}")
  end

  defp read_applied(opts) do
    case Keyword.get(opts, :read_applied) do
      fun when is_function(fun, 0) -> fun.()
      _ -> File.read(Config.applied_config_path(opts))
    end
  end

  defp publication_id do
    n = System.system_time(:nanosecond) * 1000 + rem(System.unique_integer([:positive]), 1000)
    n |> Integer.to_string() |> String.pad_leading(20, "0")
  end

  defp pointed_ips(hosts) do
    hosts
    |> Enum.map(&Config.backend_ip(Config.host_field(&1, "backend")))
    |> Enum.filter(&is_binary/1)
    |> MapSet.new()
  end

  defp stopped?(:ok), do: true
  defp stopped?({:error, :not_found}), do: true
  defp stopped?({:error, :enoent}), do: true
  defp stopped?(_), do: false

  defp registry_entries do
    Mjolnir.Deploy.Registry.list()
  rescue
    _ -> []
  catch
    :exit, _ -> []
  end
end
