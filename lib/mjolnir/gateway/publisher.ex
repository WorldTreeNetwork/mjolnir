defmodule Mjolnir.Gateway.Publisher do
  @moduledoc false

  require Logger

  alias Mjolnir.Deploy.Registry
  alias Mjolnir.Gateway.Config
  alias Mjolnir.Gateway.Routes
  alias Mjolnir.Gateway.Serving

  @publication_budget 10_000
  @confirm_poll 100

  # One answer may cost the controller this long (D7).
  @ask_budget 1_000
  @budget_words ~w(too_large frame heap deadline)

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

        {:write, held, opts} ->
          write_publication(path, id, routes, entries, running, opts, held)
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

  defp write_publication(path, id, routes, entries, running, opts, held) do
    toml = Routes.render_toml(routes, id)

    with :ok <- write_candidate(path, id, toml),
         candidate = candidate_path(path, id),
         {:ok, routes} <- settle(path, id, routes, opts),
         :ok <- time_left(opts),
         :ok <- File.rename(candidate, path) do
      finish_write(path, id, routes, entries, running, opts, held)
    else
      {:error, reason} = err ->
        cleanup_candidate(path, id)

        Logger.warning(
          "Gateway.Routes: publication refused (#{inspect(reason)}); apps.toml unchanged" <>
            over_budget(opts)
        )

        err

      other ->
        cleanup_candidate(path, id)
        {:error, other}
    end
  end

  # The generated file is the new one from here on, whatever follows.
  defp finish_write(path, id, routes, entries, running, opts, held) do
    # After the rename: an attempt counted before it may have read the old
    # file. What happens here decides the path of the whole publication.
    choice = choose_path(opts, held)

    case {reload(opts), choice} do
      {{:error, reason} = err, choice} ->
        why = with {:unconfirmed, word} <- choice, do: ", #{word}", else: (_ -> "")

        Logger.warning(
          "Gateway.Routes: publication #{id} is written to apps.toml, and the reload did not " <>
            "return (#{inspect(reason)}#{why}); leaving both generations running" <>
            over_budget(opts)
        )

        err

      {:ok, :inference} ->
        finish_inference(path, id, routes, entries, running, opts)

      {:ok, {:socket, noted}} ->
        finish_socket(path, id, routes, entries, running, opts, noted)

      {:ok, {:unconfirmed, word}} ->
        log_unconfirmed(id, word, opts)
        {:ok, routes, :pending}
    end
  end

  # D10. The gateway's word is taken first, then the generated file is read,
  # then the files are checked again, and that check is the body handed on. The
  # check that `routes` were built from is evidence of nothing here: it is older
  # than the answer.
  #
  # `{:write, held, opts}` carries the answer, if there was one, so that the
  # next can be compared with it, and otherwise a budget that it passed.
  defp try_unchanged(path, id, routes, entries, running, opts) do
    expected = expected_endpoints(routes)

    with mode when mode != :off <- Serving.query_mode(opts),
         {:ok, %{head: head, answers: answers}} <-
           Serving.ask(
             [
               generated_equals: {Config.generated_source(opts), expected},
               served_alone: expected
             ],
             ask_opts(opts, nil)
           ) do
      with true <- at_rest?(head) and head.rejected == nil,
           true <- length(expected) == length(routes),
           true <- answers.generated_equals and answers.served_alone,
           true <- file_is_r?(path, routes, opts),
           :ok <- time_left(opts),
           {:ok, fresh} <- gateway(opts, %{}),
           true <- fresh["digest"] == head.digest do
        deliver(id, routes, entries, running, opts, fresh, evidence(:unchanged, head))
      else
        _ -> {:write, head, opts}
      end
    else
      other -> {:write, nil, passed_budget(opts, :unchanged, other)}
    end
  end

  defp file_is_r?(path, routes, opts) do
    case read_generated(path, opts) do
      {:ok, body} ->
        case Regex.run(~r/^# mjolnir-publication: (\d+)\s*$/m, body) do
          [_, file_id] -> body == Routes.render_toml(routes, file_id)
          _ -> false
        end

      _ ->
        false
    end
  end

  defp read_generated(path, opts), do: Keyword.get(opts, :read_generated, &File.read/1).(path)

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

  # Only a path with no entry, and only under `:auto`, selects the inference.
  defp choose_path(opts, held) do
    case Serving.query_mode(opts) do
      :off ->
        :inference

      mode ->
        case Serving.ask([], ask_opts(opts, held)) do
          {:ok, %{head: head}} ->
            {:socket, head}

          :absent when mode == :auto ->
            Logger.warning(
              "Gateway.Routes: serving socket absent at #{Serving.socket_path(opts)}; confirming by inference"
            )

            :inference

          other ->
            {:unconfirmed, word_of(other)}
        end
    end
  end

  defp word_of(:absent), do: "absent"
  defp word_of({:unavailable, word}), do: if(Serving.log_word?(word), do: word, else: "internal")
  defp word_of(_), do: "internal"

  defp finish_inference(path, id, routes, entries, running, opts) do
    case confirm(path, id, opts) do
      {:ok, fresh} ->
        deliver(id, routes, entries, running, opts, fresh, :inference)

      {:error, :unconfirmed} ->
        Logger.warning(
          "Gateway.Routes: publication #{id} was not confirmed; leaving both generations running" <>
            over_budget(opts)
        )

        {:ok, routes, :pending}
    end
  end

  defp finish_socket(path, id, routes, entries, running, opts, noted) do
    case await_socket(path, id, opts, noted) do
      {:ok, fresh, head, opts} ->
        deliver(id, routes, entries, running, opts, fresh, evidence(:socket, head))

      {:error, why, opts} ->
        log_unconfirmed(id, why, opts)
        {:ok, routes, :pending}
    end
  end

  defp deliver(id, routes, entries, running, opts, fresh, evidence) do
    omitted =
      Enum.uniq(omitted_names(entries, routes) ++ unserved(wanted(opts, running, entries), fresh))

    # Read last: a late answer must not authorise a stop.
    case time_left(opts) do
      :ok ->
        log_confirmed(id, evidence, opts)
        confirmed(routes, fresh, omitted, evidence)

      _ ->
        Logger.warning(
          "Gateway.Routes: publication #{id} confirmed after the deadline; leaving both generations running" <>
            over_budget(opts)
        )

        {:ok, routes, :pending}
    end
  end

  defp evidence(word, head) do
    {word, head.instance, head.generation, head.digest}
  end

  defp log_confirmed(id, :inference, opts) do
    Logger.info("Gateway.Routes: publication #{id} confirmed by inference" <> over_budget(opts))
  end

  defp log_confirmed(id, {word, _instance, generation, _digest}, opts) do
    Logger.info(
      "Gateway.Routes: publication #{id} confirmed by #{word} at generation #{generation}" <>
        over_budget(opts)
    )
  end

  defp log_unconfirmed(id, why, opts) do
    Logger.warning(
      "Gateway.Routes: publication #{id} was not confirmed (#{why}); leaving both generations running" <>
        over_budget(opts)
    )
  end

  # A budget that an answer passed is what an operator must act on, and it may
  # be hidden by what happens later: the publication goes on, and can still be
  # confirmed. So it is kept for the one line that ends the publication: for the
  # unchanged check and for the wait, the word of the last answer that passed
  # one. The note needs none: an answer that fails there is the reason the line
  # gives.
  #
  # A deadline does not replace another word, it is added to it. It is the least
  # specific, and the end of a publication can cause it.
  defp passed_budget(opts, place, {:unavailable, word}) when word in @budget_words do
    passed = Keyword.get(opts, :passed_budgets, %{})

    other = if word == "deadline", do: List.delete(Map.get(passed, place, []), word), else: []
    Keyword.put(opts, :passed_budgets, Map.put(passed, place, other ++ [word]))
  end

  defp passed_budget(opts, _place, _answer), do: opts

  defp over_budget(opts) do
    passed = Keyword.get(opts, :passed_budgets, %{})

    case for {place, name} <- [unchanged: "unchanged check", wait: "wait"],
             words = passed[place],
             do: "#{Enum.join(words, " and ")} at the #{name}" do
      [] -> ""
      words -> "; an answer was outside a budget: " <> Enum.join(words, ", ")
    end
  end

  defp ask_opts(opts, held) do
    opts
    |> Keyword.take([:serving, :unit_pids, :peer_pid, :socket])
    |> Keyword.merge(deadline_ms: min(left(opts), @ask_budget), previous: held)
  end

  defp left(opts),
    do: max(Keyword.fetch!(opts, :deadline) - System.monotonic_time(:millisecond), 0)

  defp at_rest?(head), do: head.started == head.finished

  # D6, step 7. Where `await/6` reads the marker, this asks the gateway.
  defp await_socket(path, id, opts, noted) do
    socket_loop(%{
      path: path,
      id: id,
      opts: opts,
      deadline: wait_deadline(opts),
      poll: Keyword.get(opts, :confirm_poll, @confirm_poll),
      noted: noted,
      held: noted,
      seen: nil,
      why: "deadline"
    })
  end

  # Without time left nothing is asked: that answer could only be `deadline`,
  # and would say nothing about the gateway.
  defp socket_loop(wait) do
    ask = ask_opts(wait.opts, wait.held)

    if ask[:deadline_ms] == 0 or System.monotonic_time(:millisecond) >= wait.deadline,
      do: {:error, wait.why, wait.opts},
      else: socket_round(wait, ask)
  end

  defp socket_round(%{noted: noted} = wait, ask) do
    case Serving.ask([], ask) do
      {:ok, %{head: head}} ->
        wait = %{wait | held: head}
        loaded = {head.generation, head.digest}

        cond do
          # Counters of two processes are not compared. Its table is the one it
          # loaded at its start; count again from here and ask for a new load.
          head.instance != noted.instance ->
            case reload(wait.opts) do
              :ok -> socket_again(%{wait | noted: head, seen: nil, why: "instance"})
              {:error, :deadline} -> {:error, "deadline", wait.opts}
            end

          not at_rest?(head) ->
            socket_again(%{wait | why: "reload in flight"})

          head.rejected != nil and head.rejected.attempt > noted.started ->
            {:error,
             "reload attempt #{head.rejected.attempt} refused, #{head.rejected.kind}; " <>
               "see the journal of mjolnir-gateway", wait.opts}

          head.rejected != nil or head.generation <= noted.started ->
            socket_again(%{wait | why: "no reload after the rename"})

          # As the marker: the files are checked again only for another load.
          loaded == wait.seen ->
            socket_again(wait)

          true ->
            case applied_check(wait.path, wait.id, wait.opts, head.digest) do
              {:ok, fresh} -> {:ok, fresh, head, wait.opts}
              :continue -> socket_again(%{wait | seen: loaded, why: "digest"})
            end
        end

      other ->
        opts = passed_budget(wait.opts, :wait, other)

        # The end of the publication left this question less than a whole budget.
        # That it passed what it had is kept, beside what the gateway last said.
        cut? = other == {:unavailable, "deadline"} and ask[:deadline_ms] < @ask_budget
        socket_again(%{wait | why: if(cut?, do: wait.why, else: word_of(other)), opts: opts})
    end
  end

  defp socket_again(wait) do
    left = max(wait.deadline - System.monotonic_time(:millisecond), 0)
    Process.sleep(min(wait.poll, left))
    socket_loop(wait)
  end

  # The file still carries this publication or a later one, and a fresh check
  # of the files has the digest the gateway says it applied.
  defp applied_check(path, id, opts, applied) do
    with {:ok, body} <- read_generated(path, opts),
         true <- Routes.publication_current?(body, id),
         {:ok, fresh} <- gateway(opts, %{}),
         true <- fresh["digest"] == applied do
      {:ok, fresh}
    else
      _ -> :continue
    end
  end

  # `confirm_timeout` caps only the wait. It cannot extend the publication
  # deadline, and chunks received while waiting do not move it.
  defp wait_deadline(opts) do
    overall = Keyword.fetch!(opts, :deadline)

    case Keyword.get(opts, :confirm_timeout) do
      ms when is_integer(ms) -> min(overall, System.monotonic_time(:millisecond) + ms)
      _ -> overall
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

  defp confirmed(routes, fresh, omitted, :inference),
    do: {:ok, routes, {:confirmed, fresh, omitted}}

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
    await(path, id, opts, wait_deadline(opts), poll)
  end

  defp await(path, id, opts, deadline, poll, seen \\ :none) do
    marker =
      case read_applied(opts) do
        {:ok, applied} -> String.trim(applied)
        _ -> :unreadable
      end

    confirmed =
      if marker != seen and marker != :unreadable,
        do: applied_check(path, id, opts, marker),
        else: :continue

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
