defmodule Mjolnir.Gateway.Publisher do
  @moduledoc false

  require Logger

  alias Mjolnir.Deploy.Registry
  alias Mjolnir.Gateway.Config
  alias Mjolnir.Gateway.Routes
  alias Mjolnir.Gateway.Serving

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
         routes <- build(opts, running, apexes, checked, entries) do
      case try_unchanged(path, id, routes, entries, running, opts) do
        {:ok, _, _} = done ->
          done

        :continue ->
          write_publication(path, id, routes, entries, running, opts)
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

  defp write_publication(path, id, routes, entries, running, opts) do
    toml = Routes.render_toml(routes, id)

    with :ok <- write_candidate(path, id, toml),
         candidate = candidate_path(path, id),
         {:ok, routes} <- settle(path, id, routes, opts),
         :ok <- time_left(opts),
         :ok <- File.rename(candidate, path),
         {:ok, choice} <- choose_path(opts),
         :ok <- time_left(opts),
         :ok <- reload(opts) do
      case choice do
        :inference ->
          finish_inference(path, id, routes, entries, running, opts)

        {:socket, noted} ->
          finish_socket(path, id, routes, entries, running, opts, noted)

        {:unconfirmed, word} ->
          log_unconfirmed(id, word)
          {:ok, routes, :pending}
      end
    else
      {:error, reason} = err ->
        cleanup_candidate(path, id)
        Logger.warning("Gateway.Routes: publication refused (#{inspect(reason)}); apps.toml unchanged")
        err

      other ->
        cleanup_candidate(path, id)
        {:error, other}
    end
  end

  # D10. C0 has already been used to build R. The seven conditions are asked
  # only here, and the check of condition 7 runs only when the first six hold.
  defp try_unchanged(path, id, routes, entries, running, opts) do
    if Serving.query_mode(opts) == :off do
      :continue
    else
      source = Config.generated_source(opts)
      expected = expected_endpoints(routes)

      if length(expected) != length(routes) do
        :continue
      else
        unchanged_ask(path, id, routes, entries, running, opts, source, expected)
      end
    end
  end

  defp unchanged_ask(path, id, routes, entries, running, opts, source, expected) do
    case Serving.ask(
             [generated_equals: {source, expected}, served_alone: expected],
             ask_opts(opts, nil)
           ) do
        {:ok, %{head: head, answers: answers}} ->
          cond do
            not at_rest?(head) or head.rejected != nil ->
              :continue

            answers[:generated_equals] != true or answers[:served_alone] != true ->
              :continue

            not file_is_r?(path, routes, opts) ->
              :continue

            true ->
              unchanged_check(path, id, routes, entries, running, opts, head)
          end

        _ ->
          :continue
      end
  end

  defp unchanged_check(path, id, routes, entries, running, opts, head) do
    case time_left(opts) do
      :ok ->
        case gateway(opts, %{}) do
          {:ok, fresh} ->
            if fresh["digest"] == head.digest do
              deliver(path, id, routes, entries, running, opts, fresh, evidence(:unchanged, head))
            else
              :continue
            end

          _ ->
            :continue
        end

      _ ->
        :continue
    end
  end

  defp file_is_r?(path, routes, opts) do
    reader = Keyword.get(opts, :read_generated, &File.read/1)

    case reader.(path) do
      {:ok, body} ->
        case Regex.run(~r/^# mjolnir-publication: (\d+)\s*$/m, body) do
          [_, file_id] -> body == Routes.render_toml(routes, file_id)
          _ -> false
        end

      _ ->
        false
    end
  end

  defp expected_endpoints(routes) do
    Enum.flat_map(routes, fn route ->
      case Config.parse_backend(route.backend) do
        {:ok, {ip, port}} when is_binary(ip) and is_integer(port) ->
          [{Routes.route_fqdn(route), ip, port}]

        _ ->
          []
      end
    end)
  end

  defp choose_path(opts) do
    case Serving.query_mode(opts) do
      :off ->
        {:ok, :inference}

      mode ->
        case Serving.ask([], ask_opts(opts, nil)) do
          {:ok, %{head: head}} ->
            {:ok, {:socket, head}}

          :absent when mode == :auto ->
            Logger.warning(
              "Gateway.Routes: serving socket absent at #{Serving.socket_path(opts)}; confirming by inference"
            )

            {:ok, :inference}

          :absent ->
            {:ok, {:unconfirmed, "absent"}}

          {:unavailable, word} ->
            {:ok, {:unconfirmed, Serving.log_word?(word) && word || "internal"}}

          _ ->
            {:ok, {:unconfirmed, "internal"}}
        end
    end
  end

  defp finish_inference(path, id, routes, entries, running, opts) do
    case confirm(path, id, opts) do
      {:ok, fresh} ->
        deliver(path, id, routes, entries, running, opts, fresh, :inference)

      {:error, :unconfirmed} ->
        log_unconfirmed(id, "unconfirmed")
        {:ok, routes, :pending}
    end
  end

  defp finish_socket(path, id, routes, entries, running, opts, noted) do
    case await_socket(path, id, opts, noted) do
      {:ok, fresh, head} ->
        deliver(path, id, routes, entries, running, opts, fresh, evidence(:socket, head))

      {:error, :unconfirmed} ->
        log_unconfirmed(id, "unconfirmed")
        {:ok, routes, :pending}

      {:error, :refused, kind} ->
        Logger.warning(
          "Gateway.Routes: publication #{id} refused by the gateway (#{kind}); see the gateway journal"
        )

        {:ok, routes, :pending}
    end
  end

  defp deliver(_path, id, routes, entries, running, opts, fresh, evidence) do
    omitted =
      Enum.uniq(omitted_names(entries, routes) ++ unserved(wanted(opts, running, entries), fresh))

    case time_left(opts) do
      :ok ->
        log_confirmed(id, evidence)
        confirmed(routes, fresh, omitted, evidence)

      _ ->
        Logger.warning(
          "Gateway.Routes: publication #{id} confirmed after the deadline; leaving both generations running"
        )

        {:ok, routes, :pending}
    end
  end

  defp evidence(word, head) do
    {word, head.instance, head.generation, head.digest}
  end

  defp log_confirmed(id, :inference) do
    Logger.info("Gateway.Routes: publication #{id} confirmed by inference")
  end

  defp log_confirmed(id, {word, _instance, generation, _digest}) do
    Logger.info("Gateway.Routes: publication #{id} confirmed by #{word} at generation #{generation}")
  end

  defp log_unconfirmed(id, word) do
    Logger.warning(
      "Gateway.Routes: publication #{id} was not confirmed (#{word}); leaving both generations running"
    )
  end

  defp ask_opts(opts, previous) do
    left = max(Keyword.fetch!(opts, :deadline) - System.monotonic_time(:millisecond), 0)

    base = [
      deadline_ms: min(left, 1_000),
      socket: Keyword.get(opts, :socket, Serving.socket_path(opts))
    ]

    base =
      Enum.reduce([:serving, :unit_pids, :gateway_serving_query], base, fn key, acc ->
        case Keyword.fetch(opts, key) do
          {:ok, value} -> Keyword.put(acc, key, value)
          :error -> acc
        end
      end)

    if is_map(previous), do: Keyword.put(base, :previous, previous), else: base
  end

  defp at_rest?(head), do: head.started == head.finished

  defp await_socket(path, id, opts, noted) do
    poll = Keyword.get(opts, :confirm_poll, @confirm_poll)
    overall = Keyword.fetch!(opts, :deadline)

    deadline =
      case Keyword.get(opts, :confirm_timeout) do
        ms when is_integer(ms) -> min(overall, System.monotonic_time(:millisecond) + ms)
        _ -> overall
      end

    socket_loop(path, id, opts, deadline, poll, noted, :none)
  end

  defp socket_loop(path, id, opts, deadline, poll, noted, seen) do
    previous = %{instance: noted.instance, generation: noted.generation, digest: noted.digest}

    case Serving.ask([], ask_opts(opts, previous)) do
      {:ok, %{head: head}} ->
        judge_socket(path, id, opts, deadline, poll, noted, seen, head)

      _ ->
        socket_again(path, id, opts, deadline, poll, noted, seen)
    end
  end

  defp judge_socket(path, id, opts, deadline, poll, noted, seen, head) do
    cond do
      head.instance != noted.instance ->
        case reload(opts) do
          :ok ->
            socket_loop(path, id, opts, deadline, poll, head, :none)

          {:error, :deadline} ->
            {:error, :unconfirmed}
        end

      not at_rest?(head) ->
        socket_again(path, id, opts, deadline, poll, noted, seen)

      match?(nil, head.rejected) and head.generation > noted.started ->
        key = {head.generation, head.digest}

        if key != seen do
          case applied_check(path, id, opts, head) do
            {:ok, fresh} -> {:ok, fresh, head}
            :continue -> socket_again(path, id, opts, deadline, poll, noted, key)
          end
        else
          socket_again(path, id, opts, deadline, poll, noted, seen)
        end

      match?(%{attempt: _attempt}, head.rejected) and head.rejected.attempt > noted.started ->
        {:error, :refused, head.rejected.kind}

      true ->
        socket_again(path, id, opts, deadline, poll, noted, seen)
    end
  end

  defp applied_check(path, id, opts, head) do
    with {:ok, body} <- File.read(path),
         true <- Routes.publication_current?(body, id),
         {:ok, fresh} <- gateway(opts, %{}),
         true <- fresh["digest"] == head.digest do
      {:ok, fresh}
    else
      _ -> :continue
    end
  end

  defp socket_again(path, id, opts, deadline, poll, noted, seen) do
    if System.monotonic_time(:millisecond) >= deadline do
      {:error, :unconfirmed}
    else
      Process.sleep(poll)
      socket_loop(path, id, opts, deadline, poll, noted, seen)
    end
  end

  defp build(opts, running, apexes, checked, entries) do
    reserved = Config.reserved_set(checked, Config.generated_source(opts))

    Routes.build_routes(entries, extra(opts), running, apexes, resolver(opts), reserved: reserved)
  end

  # Every name whose VM should be reachable, with our address for it. It does
  # not depend on what the gateway declares now, so a passing edit there cannot
  # make the controller forget a name.
  defp wanted(opts, running, entries) do
    ip = resolver(opts)

    for spec <- Routes.reachable_specs(entries, extra(opts), running),
        do: {spec.fqdn, "#{ip.(spec.vm_id)}:#{spec.port}"}
  end

  defp extra(opts) do
    Keyword.get(opts, :extra_domains, Application.get_env(:mjolnir, :gateway_extra_domains, []))
  end

  defp resolver(opts), do: Keyword.get(opts, :ip_resolver, &Mjolnir.Network.allocate_ip/1)

  # Checks the candidate until it holds no contested route. A route whose name
  # another file also declares is written out and the file is checked again, so
  # the file that goes live is always one that passed. Each pass drops at least
  # one route.
  #
  # A check that does not list one of our routes, from our file and at its own
  # address, refuses the publication. Whatever else it lists, it did not read
  # our declaration, so it must not empty the file.
  defp settle(path, id, routes, opts) do
    replace = {Path.basename(path), candidate_path(path, id)}

    with :ok <- time_left(opts),
         {:ok, checked} <- gateway(opts, %{replace: replace}),
         index = Config.route_index(checked),
         :ok <- listed(routes, index, Config.generated_source(opts)) do
      case Enum.split_with(routes, &(rivals(target(&1), index) == [])) do
        {routes, []} ->
          {:ok, routes}

        {keep, dropped} ->
          Enum.each(dropped, &warn_contested(&1, index))

          with :ok <- time_left(opts), :ok <- rewrite(path, id, keep) do
            settle(path, id, keep, opts)
          end
      end
    end
  end

  defp listed(routes, index, source) do
    ours? = fn route ->
      {fqdn, backend} = target(route)
      {Config.parse_backend(backend), source} in Map.get(index, fqdn, [])
    end

    if Enum.all?(routes, ours?), do: :ok, else: {:error, :route_not_in_check}
  end

  # Wanted names the gateway does not serve at our address alone, whatever the
  # reason: no apex, reserved, contested before or after the check, not listed.
  defp unserved(wanted, fresh) do
    index = Config.route_index(fresh)

    for {fqdn, _} = target <- wanted,
        not Map.has_key?(index, fqdn) or rivals(target, index) != [],
        do: fqdn
  end

  defp target(route), do: {Routes.route_fqdn(route), route.backend}

  defp rivals({fqdn, backend}, index) do
    endpoint = Config.parse_backend(backend)

    index
    |> Map.get(fqdn, [])
    |> Enum.reject(fn {found, _source} -> found == endpoint and endpoint != :error end)
  end

  defp warn_contested(route, index) do
    [{_, source} | _] = rivals(target(route), index)
    where = if is_binary(source), do: " in #{source}", else: ""

    Logger.warning(
      "Gateway.Routes: leaving out #{Routes.route_fqdn(route)}; another declaration#{where}"
    )
  end

  defp rewrite(path, id, routes) do
    write_candidate(path, id, Routes.render_toml(routes, id))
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

  defp confirmed(routes, fresh, [], :inference), do: {:ok, routes, {:confirmed, fresh}}
  defp confirmed(routes, fresh, omitted, :inference), do: {:ok, routes, {:confirmed, fresh, omitted}}

  defp confirmed(routes, fresh, [], evidence),
    do: {:ok, routes, {:confirmed, fresh, evidence}}

  defp confirmed(routes, fresh, omitted, evidence),
    do: {:ok, routes, {:confirmed, fresh, omitted, evidence}}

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
