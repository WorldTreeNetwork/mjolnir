defmodule Mjolnir.Gateway.Publisher do
  @moduledoc false

  require Logger

  alias Mjolnir.Deploy.Registry
  alias Mjolnir.Gateway.Config
  alias Mjolnir.Gateway.Routes

  @publication_budget 10_000
  @confirm_poll 100

  @spec render(keyword()) ::
          {:ok, [Routes.Route.t()], :confirmed | :pending} | {:error, term()}
  def render(opts \\ []) do
    path =
      Keyword.get(
        opts,
        :path,
        Application.get_env(:mjolnir, :gateway_routes_path, "/etc/mjolnir/gateway.d/apps.toml")
      )

    running = Keyword.get(opts, :running_vm_ids, [])

    if running == :unknown do
      Logger.warning(
        "Gateway.Routes: running-VM set is unknown; keeping existing #{path} rather than rendering a possible wipe"
      )

      {:error, :running_vms_unknown}
    else
      opts =
        if Keyword.has_key?(opts, :deadline) do
          opts
        else
          Keyword.put(
            opts,
            :deadline,
            System.monotonic_time(:millisecond) + Keyword.get(opts, :budget, @publication_budget)
          )
        end

      publish(path, running, opts)
    end
  end

  defp publish(path, running, opts) do
    id = publication_id()

    with :ok <- time_left(opts),
         {:ok, entries} <- load_entries(opts),
         {:ok, checked} <- gateway(opts, %{}),
         {:ok, apexes} <- suffixes(checked),
         routes <- build(opts, running, apexes, checked, entries),
         toml <- Routes.render_toml(routes, id),
         :ok <- write_candidate(path, id, toml),
         candidate = candidate_path(path, id),
         {:ok, routes, replaced} <- settle(path, id, routes, opts),
         omitted = omitted_names(entries, routes),
         :ok <- intended(routes, replaced),
         :ok <- time_left(opts),
         :ok <- File.rename(candidate, path),
         :ok <- reload(opts) do
      case confirm(path, id, opts) do
        {:ok, fresh} ->
          if System.monotonic_time(:millisecond) >= Keyword.fetch!(opts, :deadline) do
            Logger.warning(
              "Gateway.Routes: publication #{id} confirmed after the deadline; leaving both generations running"
            )

            {:ok, routes, :pending}
          else
            confirmed(routes, fresh, omitted)
          end

        {:error, :unconfirmed} ->
          Logger.warning(
            "Gateway.Routes: publication #{id} was not confirmed; leaving both generations running"
          )

          {:ok, routes, :pending}
      end
    else
      {:error, reason} = err ->
        cleanup_candidate(path, id)

        Logger.warning(
          "Gateway.Routes: publication refused (#{inspect(reason)}); apps.toml unchanged"
        )

        err

      other ->
        cleanup_candidate(path, id)
        {:error, other}
    end
  end

  defp build(opts, running, apexes, checked, entries) do
    extra =
      Keyword.get(opts, :extra_domains, Application.get_env(:mjolnir, :gateway_extra_domains, []))

    ip = Keyword.get(opts, :ip_resolver, &Mjolnir.Network.allocate_ip/1)
    reserved = Config.reserved_set(checked, Config.generated_source(opts))

    Routes.build_routes(entries, extra, running, apexes, ip, reserved: reserved)
  end

  # A conflict seen on the candidate check is left out of this publication.
  # One more check covers a declaration that appears in that window. The
  # other routes still activate.
  defp settle(path, id, routes, opts) do
    candidate = candidate_path(path, id)

    with {:ok, checked} <- gateway(opts, %{replace: {Path.basename(path), candidate}}) do
      separate(path, id, routes, checked, opts, 0)
    end
  end

  defp separate(path, id, routes, checked, opts, pass) do
    {keep, dropped} = Enum.split_with(routes, &route_clear?(checked, &1))

    Enum.each(dropped, fn route ->
      fqdn = Routes.route_fqdn(route)

      source =
        case Config.parse_backend(route.backend) do
          {:ok, {ip, port}} -> Config.conflicting_source(checked, fqdn, ip, port)
          _ -> nil
        end

      where = if is_binary(source), do: " in #{source}", else: ""
      Logger.warning("Gateway.Routes: leaving out #{fqdn}; another declaration#{where}")
    end)

    cond do
      dropped == [] ->
        {:ok, routes, checked}

      pass >= 1 ->
        with :ok <- rewrite(path, id, keep), do: {:ok, keep, checked}

      true ->
        with :ok <- rewrite(path, id, keep),
             {:ok, again} <-
               gateway(opts, %{replace: {Path.basename(path), candidate_path(path, id)}}) do
          separate(path, id, keep, again, opts, pass + 1)
        end
    end
  end

  defp rewrite(path, id, routes) do
    write_candidate(path, id, Routes.render_toml(routes, id))
  end

  defp route_clear?(checked, route) do
    case Config.parse_backend(route.backend) do
      {:ok, {ip, port}} ->
        Config.serves_unambiguous?(checked, Routes.route_fqdn(route), ip, port)

      _ ->
        false
    end
  end

  defp intended(routes, checked) do
    if Enum.all?(routes, &route_clear?(checked, &1)) do
      :ok
    else
      {:error, :route_not_in_check}
    end
  end

  defp omitted_names(entries, routes) do
    published = MapSet.new(Enum.map(routes, &Routes.route_fqdn/1))

    Enum.flat_map(entries, fn entry ->
      domain = Map.get(entry, :custom_domain)

      if is_binary(domain) and domain != "" and not MapSet.member?(published, domain) do
        [domain]
      else
        []
      end
    end)
  end

  defp confirmed(routes, fresh, []), do: {:ok, routes, {:confirmed, fresh}}
  defp confirmed(routes, fresh, omitted), do: {:ok, routes, {:confirmed, fresh, omitted}}

  defp time_left(opts) do
    if System.monotonic_time(:millisecond) >= Keyword.fetch!(opts, :deadline) do
      {:error, :deadline}
    else
      :ok
    end
  end

  defp confirm(path, id, opts) do
    poll = Keyword.get(opts, :confirm_poll, @confirm_poll)
    overall = Keyword.fetch!(opts, :deadline)

    # confirm_timeout caps only the wait for the marker. It cannot extend the
    # publication deadline, and chunks received while waiting do not move it.
    deadline =
      case Keyword.get(opts, :confirm_timeout) do
        ms when is_integer(ms) ->
          min(overall, System.monotonic_time(:millisecond) + ms)

        _ ->
          overall
      end

    await(path, id, opts, deadline, poll)
  end

  defp await(path, id, opts, deadline, poll, seen \\ :none) do
    marker =
      case read_applied(opts) do
        {:ok, applied} -> String.trim(applied)
        _ -> :unreadable
      end

    confirmed =
      if marker != seen and marker != :unreadable do
        with {:ok, body} <- File.read(path),
             true <- Routes.publication_current?(body, id),
             {:ok, fresh} <- gateway(opts, %{}),
             true <- fresh["digest"] == marker do
          {:ok, fresh}
        else
          _ -> :continue
        end
      else
        :continue
      end

    case confirmed do
      {:ok, fresh} ->
        {:ok, fresh}

      :continue ->
        if System.monotonic_time(:millisecond) >= deadline do
          {:error, :unconfirmed}
        else
          Process.sleep(poll)
          await(path, id, opts, deadline, poll, marker)
        end
    end
  end

  defp gateway(opts, call) do
    case Keyword.get(opts, :check) do
      fun when is_function(fun, 1) ->
        case fun.(call) do
          {:ok, body} = ok when is_map(body) ->
            hosts = Config.hosts_of(body)

            if is_list(body["apexes"] || body[:apexes]) and
                 Enum.all?(hosts, &Config.host_complete?/1) do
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
    [routes_enabled: true, replace: {file, candidate}] ++ shared_check_opts(opts)
  end

  defp check_opts(opts, _) do
    [routes_enabled: true] ++ shared_check_opts(opts)
  end

  defp shared_check_opts(opts) do
    remaining = max(Keyword.fetch!(opts, :deadline) - System.monotonic_time(:millisecond), 0)

    Keyword.take(opts, [:runner, :bin, :config, :deadline])
    |> Keyword.put(:timeout, remaining)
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
    Mjolnir.Gateway.BaseFile.write_readable(candidate_path(path, id), toml)
  end

  defp candidate_path(path, id) do
    Path.join(Path.dirname(path), Path.basename(path) <> "." <> id <> ".candidate")
  end

  defp cleanup_candidate(path, id) do
    _ = File.rm(candidate_path(path, id))
    :ok
  end

  defp reload(opts) do
    case Keyword.get(opts, :reload) do
      fun when is_function(fun, 0) -> bound_call(fun, opts)
      _ -> group_reload(opts)
    end
  end

  defp bound_call(fun, opts) do
    remaining = max(Keyword.fetch!(opts, :deadline) - System.monotonic_time(:millisecond), 0)
    task = Task.async(fn -> fun.() end)

    case Task.yield(task, remaining) do
      {:ok, _} ->
        :ok

      _ ->
        Process.unlink(task.pid)
        Process.demonitor(task.ref, [:flush])
        {:error, :deadline}
    end
  end

  defp group_reload(opts) do
    case Config.exec_group(["systemctl", "reload", "mjolnir-gateway"], opts) do
      {:ok, _, _, 0} ->
        :ok

      {:error, :deadline} ->
        {:error, :deadline}

      {:ok, out, _, code} ->
        Logger.warning("Gateway.Routes: reload exited #{code}: #{out}")
        :ok

      _ ->
        :ok
    end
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

  defp load_entries(opts) do
    case Keyword.fetch(opts, :registry_entries) do
      {:ok, entries} when is_list(entries) -> {:ok, entries}
      {:ok, _} -> {:error, :registry_unreadable}
      :error -> read_registry(opts)
    end
  end

  defp read_registry(opts) do
    server = Keyword.get(opts, :registry, Registry)
    {:ok, Registry.list(server)}
  rescue
    _ -> {:error, :registry_unreadable}
  catch
    :exit, _ -> {:error, :registry_unreadable}
  end
end
