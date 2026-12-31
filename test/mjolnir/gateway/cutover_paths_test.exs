defmodule Mjolnir.Gateway.CutoverPathsTest do
  @moduledoc """
  Never weaker (task C4). One table of redeploys, each run three times: with the
  gateway's answers, with nothing at the path of the socket, and under `off`.
  The last two are the controller of 87eec25f.

  The question before the stop is answered in the deploy's favour, whatever the
  table holds, so a VM that is kept here is kept by a deployed condition. The
  numbers are the rows of "What this change promises" in the design.
  """

  use ExUnit.Case, async: false

  import ExUnit.CaptureLog

  alias Mjolnir.Deploy.Registry
  alias Mjolnir.Gateway.RouteReconciler
  alias Mjolnir.Test.GatewayCutover, as: Cutover
  alias Mjolnir.Test.GatewaySim, as: Sim
  alias Mjolnir.Test.StandInVm

  @domain "app.example.com"
  @hand "gateway.d/hand.toml"
  @base Sim.domain("example.com") <> Sim.route("base.example.com", "10.0.0.50:80")

  # {row, case, outcome}: A is `:kept` and named, with the file that is in the
  # way if there is one; or `:stopped`; or `:confirmed`, with nothing displaced.
  @table [
    {1, "the write to the registry fails", :failed},
    {1, "routes are disabled", :stopped},
    {1, "the domain is cleared before the write", :stopped},
    {2, "no reload is delivered", :kept},
    {2, "the reconciler is not running", :kept},
    {2, "the reconciler exits", :kept},
    {2, "the reply is later than the caller waits", :kept},
    {3, "another file has the domain", {:kept, @hand}},
    {3, "the domain is under no apex", :kept},
    {3, "a unix route has the domain", {:kept, @hand}},
    {4, "B is not registered", :kept},
    {4, "B's address is not known", :kept},
    {5, "B has another address", {:kept, "gateway.d/apps.toml"}},
    {5, "B has another port", {:kept, "gateway.d/apps.toml"}},
    {5, "another route of the domain appears with the reload", {:kept, @hand}},
    {6, "a first deploy", :confirmed},
    {6, "the same VM again", :confirmed},
    {7, "a configured extra names A", :kept},
    {7, "a configured extra names an app on A", :kept},
    {7, "another app is on A", :kept},
    {8, "A is not registered", :kept},
    {8, "A is not running", :kept},
    {8, "A is replaced while it answers", :kept},
    {8, "the VM registry is down at the first look", :kept},
    {8, "the VM registry goes down while A answers", :kept},
    {9, "another name routes to A on another port", :kept},
    {9, "another name routes to A's mapped address", :kept},
    {9, "an unrelated route to a mapped address with a scope", :kept},
    {9, "an unrelated route to port 0", :kept},
    {9, "an unrelated route to an address with a scope", :kept},
    {9, "A's address is not known", :kept},
    {9, "a route to the address A has, not the one it would be given", :kept},
    {10, "another app adopts A while the deploy waits", :kept},
    {10, "A is adopted and given back", :kept},
    {10, "a domain is given to A and moved away", :kept},
    {10, "another app takes A while its state is read", :kept},
    {10, "the count has moved", :kept},
    {10, "the registry has restarted", :kept},
    {10, "the count cannot be read", :kept},
    {11, "the VM registry restarts after the question", :kept},
    {11, "A is replaced after the count was read", :kept},
    {12, "the files are refused before the write", :kept},
    {12, "one route of a check has no endpoint", :kept},
    {12, "the files are refused by the reload", :kept},
    {12, "a file is saved after the load", :kept},
    {12, "the generated file has an older id", :kept},
    {12, "the last check ends after the deadline", :kept},
    {12, "a host of the last check is incomplete", :kept},
    {0, "nothing is in the way", :stopped},
    {0, "an alias and a unix route of other names", :stopped},
    {0, "the same route a second time", :stopped},
    {0, "B's address in its mapped spelling", :stopped},
    # Row 3 of D5: the one relaxation of remove-elixir-gateway-parser.
    {0, "an unrelated route to an address with the scope id zero", :stopped},
    {0, "B's mapped address with the scope id zero, a second time", :stopped}
  ]

  # What the answers path does in a case: `:check` before the reload (the files,
  # and the candidate), `:reload`, the generated file read for its id, and
  # `:check` after the reload. No case is of an unchanged pass; those are C5f's.
  @whole {2, 1, 1, 1}
  @counts %{
    # The publisher is not reached.
    "the write to the registry fails" => {0, 0, 0, 0},
    "routes are disabled" => {0, 0, 0, 0},
    "the domain is cleared before the write" => {0, 0, 0, 0},
    "the reconciler is not running" => {0, 0, 0, 0},
    "the reconciler exits" => {0, 0, 0, 0},
    # The check of the files on disk refuses them, and nothing is written.
    "the files are refused before the write" => {1, 0, 0, 0},
    "one route of a check has no endpoint" => {1, 0, 0, 0},
    # No answer is of a load after the note, so nothing is looked at.
    "no reload is delivered" => {2, 1, 0, 0},
    "the files are refused by the reload" => {2, 1, 0, 0},
    # The file is read, and its id forbids the check.
    "the generated file has an older id" => {2, 1, 1, 0}
  }

  # The word that a kept VM is reported with, for the condition of its row.
  @words Map.new(
           [
             {"route",
              [
                "no reload is delivered",
                "the reconciler is not running",
                "the reconciler exits",
                "the reply is later than the caller waits",
                "the files are refused before the write",
                "one route of a check has no endpoint",
                "the files are refused by the reload",
                "a file is saved after the load",
                "the generated file has an older id",
                "the last check ends after the deadline",
                "a host of the last check is incomplete"
              ]},
             {"omitted",
              [
                "another file has the domain",
                "the domain is under no apex",
                "a unix route has the domain",
                "another route of the domain appears with the reload"
              ]},
             {"target", ["B is not registered", "B's address is not known"]},
             {"served", ["B has another address", "B has another port"]},
             {"named",
              [
                "a configured extra names A",
                "a configured extra names an app on A",
                "another app is on A"
              ]},
             {"process",
              [
                "A is not registered",
                "A is replaced while it answers",
                "the VM registry is down at the first look",
                "the VM registry goes down while A answers",
                "the VM registry restarts after the question",
                "A is replaced after the count was read"
              ]},
             {"state", ["A is not running", "A's address is not known"]},
             {"points",
              [
                "another name routes to A on another port",
                "another name routes to A's mapped address",
                "an unrelated route to a mapped address with a scope",
                "an unrelated route to port 0",
                "an unrelated route to an address with a scope",
                "a route to the address A has, not the one it would be given"
              ]},
             {"count",
              [
                "another app adopts A while the deploy waits",
                "A is adopted and given back",
                "a domain is given to A and moved away",
                "another app takes A while its state is read",
                "the count has moved",
                "the registry has restarted",
                "the count cannot be read"
              ]}
           ]
           |> Enum.flat_map(fn {word, labels} -> for label <- labels, do: {label, word} end)
         )

  for {row, label, outcome} <- @table do
    test "row #{row}: #{label}" do
      expected = unquote(Macro.escape(outcome))

      [socket, absent, off] =
        for path <- [:socket, :absent, :off], do: run(unquote(label), path)

      assert outcome(socket) == expected
      assert outcome(absent) == expected
      assert outcome(off) == expected
      word = Map.get(@words, unquote(label))
      assert {word(socket), word(absent), word(off)} == {word, word, word}

      # The deploy says the same on each path, and the same names are left out.
      assert socket.said == off.said
      assert absent.said == off.said
      assert socket.left_out == off.left_out
      assert absent.left_out == off.left_out

      # What kept A was not the question.
      refute socket.log =~ "veto kept"
      assert length(socket.vetoes) <= 1
      assert absent.vetoes == [] and off.vetoes == []

      assert counts(socket.events) == Map.get(@counts, unquote(label), @whole)
      wait_as_deployed(socket.events)
      assert Enum.all?(off.events, &(elem(&1, 0) != :ask))
    end
  end

  # D6, row g. The publication is confirmed and the deploy is live; the check
  # does not say where any route goes, so the previous VM may still be used.
  for how <- [:socket, :unchanged, :inference, :off] do
    test "with the check of an earlier binary A is kept, confirmed by #{how}" do
      ctx = Cutover.start!(base: @base, untyped: true) |> Cutover.on_a!()
      if unquote(how) == :inference, do: Sim.set(ctx.sim, socket: :absent)
      mode = if unquote(how) == :off, do: [gateway_serving_query: :off], else: []
      name = Cutover.reconciler!(ctx, render: [budget: 600] ++ mode)

      log =
        capture_log(fn ->
          if unquote(how) == :unchanged do
            Cutover.seed!(ctx, "app", ctx.b, @domain)
            assert {:ok, :confirmed, _, [], _} = RouteReconciler.publish(name)
            Cutover.seed!(ctx, "app", ctx.a, @domain)
          end

          send(self(), {:run, Cutover.redeploy(ctx, reconciler: name, ops: mode)})
        end)

      assert_received {:run, run}
      assert log =~ "untyped"

      case run.reply do
        {:ok, :confirmed, _, [], {word, _, _, _}} -> assert word == unquote(how)
        {:ok, :confirmed, _} -> assert unquote(how) in [:inference, :off]
      end

      assert {:ok, %{service_vm_id: b, route: "pending", route_detail: detail}} = run.result
      assert b == ctx.b

      assert detail =~
               "the route is confirmed; previous VM #{ctx.a} was not stopped (untyped) and"

      refute detail =~ "conflicting declaration"
      assert run.a == :kept
      assert File.read!(ctx.sim.path) =~ "10.0.0.2:3000"
    end
  end

  # D4. The veto asks the same question as the body, and port 0 may be anywhere.
  test "a route to port 0 of another address that is loaded after the confirmation keeps A" do
    for {backend, a} <- [{"10.0.0.60:0", :kept}, {"10.0.0.60:80", :stopped}] do
      ctx = Cutover.start!(base: @base) |> Cutover.on_a!()

      later = fn ->
        hand!(ctx, Sim.route("other.example.com", backend))
        Sim.signal(ctx.sim)
      end

      log =
        capture_log(fn -> send(self(), {:run, Cutover.redeploy(ctx, after_publish: later)}) end)

      assert_received {:run, run}
      assert {:ok, :confirmed, _, [], {:socket, _, _, _}} = run.reply
      assert {backend, run.a} == {backend, a}
      assert log =~ "veto kept the previous VM (points)" == (a == :kept)
    end
  end

  test "every deployed condition has a case that keeps A" do
    rows = for {row, _, outcome} <- @table, outcome not in [:stopped, :confirmed], do: row
    # Row 6 has no such case: with nothing displaced there is nothing to keep.
    assert Enum.uniq(rows) |> Enum.sort() == Enum.to_list(1..12) -- [6]
  end

  test "each case with a count of its own is in the table" do
    labels = for {_, label, _} <- @table, do: label
    assert Map.keys(@counts) -- labels == []
    assert Map.keys(@words) -- labels == []
  end

  # T1, the one intended difference.
  test "a marker that comes after the deadline: stopped by the answer, kept under off" do
    for {path, a} <- [{:socket, :stopped}, {:absent, :kept}, {:off, :kept}] do
      result = run("the marker is late", path)
      ended = System.monotonic_time(:millisecond)
      assert {path, result.run.a} == {path, a}

      # The deadline that the publisher itself was given, and nothing shorter.
      assert_received {:publication_deadline, deadline}
      written = written(result.sim)
      assert {path, written > deadline} == {path, true}

      # The gateway had applied the file each time. The marker that came after
      # the deadline is the one the inference waited for.
      digest = Sim.head(result.sim).digest
      assert digest == Sim.load!(result.sim).digest
      assert Sim.get(result.sim, :applied) == digest

      # The answer ends it before the deadline. The deployed controller reads
      # the old marker up to the deadline, and is unconfirmed.
      reads = Enum.count(result.events, &(elem(&1, 0) == :marker))

      if path == :socket do
        assert ended < deadline
        assert reads == 0
      else
        assert ended >= deadline
        assert reads > 2
        assert result.run.reply == {:ok, :pending}
      end

      # It is too late for A as well.
      if a == :kept, do: assert(is_map(GenServer.call(result.vm_a, :get_state)))
    end
  end

  defp written(sim, left \\ 200) do
    case List.keyfind(Sim.events(sim), :marker_written, 0) do
      {_, at} -> at
      nil when left == 0 -> flunk("the marker was not written")
      nil -> Process.sleep(10) && written(sim, left - 1)
    end
  end

  # ── A case on a path ──────────────────────────────────────────────────────

  defp run(label, path) do
    ctx = Cutover.start!(base: @base) |> Cutover.on_a!()

    mode =
      case path do
        :socket -> []
        :absent -> Sim.set(ctx.sim, socket: :absent) && []
        :off -> [gateway_serving_query: :off]
      end

    base = [render: [budget: 600] ++ mode, ops: mode]
    arranged = arrange(label, ctx, base)

    opts =
      Keyword.merge(base, arranged, fn
        key, a, b when key in [:render, :ops] -> Keyword.merge(a, b)
        _, _, b -> b
      end)

    Sim.hook(ctx.sim, :ask, fn _ ->
      if Sim.get(ctx.sim, :phase) == :veto, do: favourable(ctx.sim), else: :answer
    end)

    log = capture_log(fn -> send(self(), {:run, Cutover.redeploy(ctx, opts)}) end)
    assert_received {:run, run}

    # The deploy did not wait for the publication. The count of its calls does.
    if label == "the reply is later than the caller waits", do: Process.sleep(200)
    Supervisor.restart_child(Mjolnir.Supervisor, Mjolnir.VMRegistry)
    Application.delete_env(:mjolnir, :gateway_extra_domains)
    assert Cutover.lock_free_after?(ctx, run)

    events = Sim.events(ctx.sim)

    %{
      run: run,
      sim: ctx.sim,
      vm_a: ctx.vm_a,
      log: log,
      said: said(log, ctx),
      left_out: left_out(run.reply),
      vetoes: for({:ask, %{phase: :veto}} = ask <- events, do: ask),
      events: events
    }
  end

  # An answer after which nothing is left to keep A but the deployed conditions.
  defp favourable(sim) do
    host = %{
      "fqdn" => @domain,
      "kind" => "route",
      "source" => "gateway.d/apps.toml",
      "backend" => "10.0.0.2:3000",
      "tcp" => %{"ip" => "10.0.0.2", "port" => 3000},
      "serving" => true
    }

    Sim.frame(put_in(Sim.answer(sim)["applied"]["hosts"], [host]))
  end

  defp outcome(%{run: %{a: a, result: result}}) do
    case result do
      {:ok, %{route: "pending", route_detail: detail} = result} ->
        assert a == :kept
        assert %{previous_vm: "kept", previous_vm_id: id, previous_vm_reason: word} = result
        assert detail =~ said_of(word, id)

        case Regex.run(~r/A conflicting declaration is in (\S+)\.$/, detail) do
          [_, source] -> {:kept, source}
          nil -> :kept
        end

      {:ok, result} ->
        refute Map.has_key?(result, :route)
        if a == :stopped, do: :stopped, else: :confirmed

      {:error, _} ->
        assert a == :kept
        :failed
    end
  end

  defp said_of("route", id),
    do: "the route is not confirmed; previous VM #{id} may still be running."

  defp said_of(word, id) when word in ~w(omitted target served) do
    "the publication is confirmed, but app.example.com is not verified at the new VM; " <>
      "previous VM #{id} may still be running."
  end

  defp said_of(word, id) do
    "the route is confirmed; previous VM #{id} was not stopped (#{word}) and may still be " <>
      "running."
  end

  defp word(%{run: %{result: {:ok, result}}}), do: Map.get(result, :previous_vm_reason)
  defp word(_), do: nil

  # Without the line of the decision, which another process writes in its own time.
  defp said(log, ctx) do
    for [line] <- Regex.scan(~r/Deploy\.Runtime: .*$/m, log),
        not (line =~ "app previous VM"),
        do: line |> String.replace(ctx.a, "A") |> String.replace(ctx.b, "B")
  end

  defp left_out({:ok, :confirmed, _, omitted}), do: omitted
  defp left_out({:ok, :confirmed, _, omitted, _}), do: omitted
  defp left_out({:ok, :confirmed, _}), do: []
  defp left_out(other), do: other

  defp counts(events) do
    {before, wait} = Enum.split_while(events, &(elem(&1, 0) != :reload))
    n = fn list, kind -> Enum.count(list, &(elem(&1, 0) == kind)) end
    {n.(before, :check), n.(events, :reload), n.(wait, :generated), n.(wait, :check)}
  end

  # C4b. The wait asks where the deployed one reads the marker, and is the same
  # otherwise: the file's id and then one check for each load that is new.
  defp wait_as_deployed(events) do
    refute Enum.any?(events, &(elem(&1, 0) == :marker))
    events = Enum.reject(events, &match?({:ask, %{phase: :veto}}, &1))
    {before, wait} = Enum.split_while(events, &(elem(&1, 0) != :reload))

    if wait == [] do
      # Nothing was written, so nothing was asked either.
      refute Enum.any?(events, &(elem(&1, 0) == :ask))
    else
      [{:ask, %{head: note, generated: text}} | _] = Enum.reverse(before)
      walk(wait, %{note: note, id: publication(text), seen: nil, reload: true})
    end
  end

  defp publication(text) do
    [_, id] = Regex.run(~r/^# mjolnir-publication: (\d+)$/m, text)
    String.to_integer(id)
  end

  defp walk([], state), do: refute(state.reload)

  defp walk([{:reload, _} | rest], %{reload: true} = state),
    do: walk(rest, %{state | reload: false})

  defp walk([{:ask, %{head: head}} | rest], %{reload: false} = state) do
    load = {head.generation, head.digest}

    cond do
      head.instance != state.note.instance ->
        walk(rest, %{state | note: head, seen: nil, reload: true})

      head.started != head.finished or head.rejected != nil or
        head.generation <= state.note.started or load == state.seen ->
        walk(rest, state)

      true ->
        assert [{:generated, {:ok, text}} | rest] = rest

        # A file of this publication or a later one is always checked. One with
        # an older id never is: the walk then goes on at a question or its end.
        rest =
          if publication(text) >= state.id do
            assert [{:check, call} | rest] = rest
            assert call == %{}
            rest
          else
            rest
          end

        walk(rest, %{state | seen: load})
    end
  end

  defp walk([event | _], state), do: flunk("#{inspect(elem(event, 0))} in #{inspect(state)}")

  # ── The cases ─────────────────────────────────────────────────────────────

  defp hand!(ctx, text), do: Sim.save!(ctx.sim, @hand, text)

  # Between the check of the candidate and the reload.
  defp after_candidate(ctx, fun) do
    Sim.hook(ctx.sim, :check, fn {call, _, result} ->
      if call[:replace], do: fun.()
      result
    end)
  end

  # The checks after the reload: the first one is the third.
  defp last_check(ctx, change) do
    Sim.hook(ctx.sim, :check, fn {call, n, result} ->
      if n >= 3, do: change.(call, result), else: result
    end)
  end

  defp each_body(ctx, change) do
    Sim.hook(ctx.sim, :check, fn {_, _, {:ok, body}} -> {:ok, change.(body)} end)
  end

  defp vm_registry_down,
    do: :ok = Supervisor.terminate_child(Mjolnir.Supervisor, Mjolnir.VMRegistry)

  defp vm_registry_up,
    do: {:ok, _} = Supervisor.restart_child(Mjolnir.Supervisor, Mjolnir.VMRegistry)

  defp replace_a(ctx) do
    GenServer.call(ctx.vm_a, :unregister)
    {:ok, _} = StandInVm.start(ctx.a, Cutover.ip_a())
  end

  # The count is read outside the test process, which alone may ask for this.
  defp replacement_ends(ctx) do
    on_exit(fn ->
      for {pid, _} <- Elixir.Registry.lookup(Mjolnir.VMRegistry, ctx.a),
          do: Process.exit(pid, :kill)
    end)
  end

  defp generation(ctx, change) do
    [ops: [generation: fn id -> change.(Registry.generation(ctx.registry, id)) end]]
  end

  defp publishing(fun), do: [ops: [publish: fun]]

  defp arrange("the write to the registry fails", _, _),
    do: [ops: [registry_put: fn _, _ -> {:error, :enospc} end]]

  defp arrange("routes are disabled", _, _), do: [routes_enabled: false]

  defp arrange("the domain is cleared before the write", ctx, _) do
    [
      ops: [
        registry_put: fn app, attrs ->
          Registry.put(ctx.registry, app, Map.put(attrs, :custom_domain, nil))
        end
      ]
    ]
  end

  defp arrange("no reload is delivered", ctx, _) do
    Sim.set(ctx.sim, reloads: :dropped)
    [render: [confirm_timeout: 50]]
  end

  defp arrange("the reconciler is not running", _, _),
    do: publishing(fn -> RouteReconciler.publish(:no_such_reconciler) end)

  defp arrange("the reconciler exits", _, _), do: publishing(fn -> exit(:noproc) end)

  defp arrange("the reply is later than the caller waits", ctx, base) do
    last_check(ctx, fn _, result ->
      Process.sleep(80)
      result
    end)

    name = Cutover.reconciler!(ctx, base)
    publishing(fn -> RouteReconciler.publish(name, 20) end)
  end

  defp arrange("another file has the domain", ctx, _) do
    hand!(ctx, Sim.route(@domain, "10.0.0.9:80"))
    []
  end

  defp arrange("the domain is under no apex", ctx, _) do
    Sim.save!(ctx.sim, "gateway.toml", Sim.domain("elsewhere.org"))
    []
  end

  defp arrange("a unix route has the domain", ctx, _) do
    hand!(ctx, Sim.route(@domain, "unix:/run/x.sock"))
    []
  end

  defp arrange("B is not registered", _, _), do: [b: false]
  defp arrange("B's address is not known", _, _), do: [b: [ip: nil]]
  defp arrange("B has another address", _, _), do: [b: [ip: "10.0.0.99"]]

  defp arrange("B has another port", ctx, _) do
    [
      ops: [
        registry_put: fn app, attrs ->
          with {:ok, row} <- Registry.put(ctx.registry, app, attrs), do: {:ok, %{row | port: 9}}
        end
      ]
    ]
  end

  defp arrange("another route of the domain appears with the reload", ctx, _) do
    after_candidate(ctx, fn -> hand!(ctx, Sim.route(@domain, "10.0.0.9:80")) end)
    []
  end

  defp arrange("a first deploy", ctx, _) do
    :ok = Registry.delete(ctx.registry, "app")
    [explicit: @domain]
  end

  defp arrange("the same VM again", ctx, _) do
    Cutover.seed!(ctx, "app", ctx.b, @domain)
    []
  end

  # The publisher is not given the extra, so no route to A keeps it.
  defp arrange("a configured extra names A", ctx, _) do
    extra = [%{vm_id: ctx.a, fqdn: "x.example.com", port: 9}]
    Application.put_env(:mjolnir, :gateway_extra_domains, extra)
    []
  end

  defp arrange("a configured extra names an app on A", ctx, _) do
    Cutover.seed!(ctx, "sidecar", ctx.a, nil)
    extra = [%{"app_name" => "sidecar", "fqdn" => "x.example.com", "port" => 9}]
    Application.put_env(:mjolnir, :gateway_extra_domains, extra)
    []
  end

  defp arrange("another app is on A", ctx, _) do
    Cutover.seed!(ctx, "other", ctx.a, nil)
    []
  end

  defp arrange("A is not registered", ctx, _),
    do: [after_publish: fn -> GenServer.call(ctx.vm_a, :unregister) end]

  defp arrange("A is not running", ctx, _) do
    StandInVm.set(ctx.vm_a, state: :paused)
    []
  end

  defp arrange("A is replaced while it answers", ctx, _) do
    # The replacement is started by A, which has no `on_exit`.
    on_exit(fn ->
      for {pid, _} <- Elixir.Registry.lookup(Mjolnir.VMRegistry, ctx.a),
          do: Process.exit(pid, :kill)
    end)

    StandInVm.set(ctx.vm_a,
      on_state: fn ->
        Elixir.Registry.unregister(Mjolnir.VMRegistry, ctx.a)
        {:ok, _} = StandInVm.start(ctx.a, Cutover.ip_a())
      end
    )

    []
  end

  # B's address is read just before the lock on A.
  defp arrange("the VM registry is down at the first look", _, _),
    do: [b: [on_state: &vm_registry_down/0]]

  defp arrange("the VM registry goes down while A answers", ctx, _) do
    StandInVm.set(ctx.vm_a, on_state: &vm_registry_down/0)
    []
  end

  defp arrange("another name routes to A on another port", ctx, _) do
    hand!(ctx, Sim.route("other.example.com", "10.0.0.1:9"))
    []
  end

  defp arrange("another name routes to A's mapped address", ctx, _) do
    hand!(ctx, Sim.route("other.example.com", "[::ffff:10.0.0.1]:9"))
    []
  end

  defp arrange("an unrelated route to a mapped address with a scope", ctx, _) do
    hand!(ctx, Sim.route("other.example.com", "[::ffff:10.0.0.60%3]:80"))
    []
  end

  defp arrange("one route of a check has no endpoint", ctx, _) do
    host = %{
      "fqdn" => "other.example.com",
      "kind" => "route",
      "source" => @hand,
      "backend" => "10.0.0.60:80"
    }

    each_body(ctx, &Map.update!(&1, "hosts", fn hosts -> hosts ++ [host] end))
    []
  end

  defp arrange("an unrelated route to port 0", ctx, _) do
    hand!(ctx, Sim.route("other.example.com", "10.0.0.60:0"))
    []
  end

  defp arrange("an unrelated route to an address with a scope", ctx, _) do
    hand!(ctx, Sim.route("other.example.com", "[fe80::9%2]:80"))
    []
  end

  defp arrange("A's address is not known", ctx, _) do
    StandInVm.set(ctx.vm_a, ip: nil)
    []
  end

  defp arrange("a route to the address A has, not the one it would be given", ctx, _) do
    StandInVm.set(ctx.vm_a, ip: "10.253.0.107")
    hand!(ctx, Sim.route("other.example.com", "10.253.0.107:9"))
    []
  end

  defp arrange("another app adopts A while the deploy waits", ctx, _),
    do: [after_publish: fn -> Cutover.seed!(ctx, "other", ctx.a, nil) end]

  defp arrange("A is adopted and given back", ctx, _) do
    [
      after_publish: fn ->
        Cutover.seed!(ctx, "other", ctx.a, nil)
        Cutover.seed!(ctx, "other", Mjolnir.VmId.generate(), nil)
      end
    ]
  end

  defp arrange("a domain is given to A and moved away", ctx, _) do
    Cutover.seed!(ctx, "second", Mjolnir.VmId.generate(), nil)

    [
      after_publish: fn ->
        Cutover.seed!(ctx, "second", ctx.a, "second.example.com")
        Cutover.seed!(ctx, "second", Mjolnir.VmId.generate(), "second.example.com")
      end
    ]
  end

  defp arrange("another app takes A while its state is read", ctx, _) do
    StandInVm.set(ctx.vm_a, on_state: fn -> Cutover.seed!(ctx, "other", ctx.a, nil) end)
    []
  end

  defp arrange("the count has moved", ctx, _),
    do: generation(ctx, fn {:ok, read} -> {:ok, %{read | count: read.count + 1}} end)

  defp arrange("the registry has restarted", ctx, _),
    do: generation(ctx, fn {:ok, read} -> {:ok, %{read | epoch: make_ref()}} end)

  defp arrange("the count cannot be read", ctx, _),
    do: generation(ctx, fn _ -> exit(:noproc) end)

  defp arrange("the VM registry restarts after the question", ctx, _) do
    generation(ctx, fn read ->
      vm_registry_down()
      vm_registry_up()
      read
    end)
  end

  defp arrange("A is replaced after the count was read", ctx, _) do
    replacement_ends(ctx)

    generation(ctx, fn read ->
      replace_a(ctx)
      read
    end)
  end

  defp arrange("the files are refused before the write", ctx, _) do
    hand!(ctx, "BROKEN")
    []
  end

  defp arrange("the files are refused by the reload", ctx, _) do
    after_candidate(ctx, fn -> hand!(ctx, "BROKEN") end)
    [render: [confirm_timeout: 50]]
  end

  defp arrange("a file is saved after the load", ctx, _) do
    last_check(ctx, fn call, _ ->
      hand!(ctx, Sim.route("other.example.com", "10.0.0.60:80"))
      Sim.hook(ctx.sim, :check, nil)
      # Not counted twice: this is the same check, a moment later.
      {:ok, body} = Sim.look(ctx.sim, call)
      {:ok, body}
    end)

    [render: [confirm_timeout: 50]]
  end

  defp arrange("the generated file has an older id", ctx, _) do
    [
      render: [
        confirm_timeout: 50,
        reload: fn ->
          text = File.read!(ctx.sim.path)
          File.write!(ctx.sim.path, String.replace(text, ~r/publication: \d+/, "publication: 1"))
          Sim.reload(ctx.sim)
        end
      ]
    ]
  end

  defp arrange("the last check ends after the deadline", ctx, _) do
    last_check(ctx, fn _, result ->
      Process.sleep(350)
      result
    end)

    [render: [budget: 300]]
  end

  defp arrange("a host of the last check is incomplete", ctx, _) do
    last_check(ctx, fn _, {:ok, body} ->
      {:ok, Map.update!(body, "hosts", fn [h | rest] -> [Map.delete(h, "backend") | rest] end)}
    end)

    [render: [confirm_timeout: 50]]
  end

  defp arrange("nothing is in the way", _, _), do: []

  defp arrange("an alias and a unix route of other names", ctx, _) do
    hand!(
      ctx,
      Sim.alias_of("al.example.com", "node") <> Sim.route("un.example.com", "unix:/run/u.sock")
    )

    []
  end

  # Before the write it would be another file's name, and left out.
  defp arrange("the same route a second time", ctx, _) do
    after_candidate(ctx, fn -> hand!(ctx, Sim.route(@domain, "10.0.0.2:3000")) end)
    []
  end

  defp arrange("B's address in its mapped spelling", ctx, _) do
    each_body(ctx, fn body ->
      Map.update!(body, "hosts", fn hosts ->
        for host <- hosts,
            do: Map.update!(host, "backend", &String.replace(&1, "10.0.0.2", "[::ffff:10.0.0.2]"))
      end)
    end)

    []
  end

  defp arrange("an unrelated route to an address with the scope id zero", ctx, _) do
    hand!(ctx, Sim.route("other.example.com", "[fe80::9%0]:80"))
    []
  end

  defp arrange("B's mapped address with the scope id zero, a second time", ctx, _) do
    after_candidate(ctx, fn -> hand!(ctx, Sim.route(@domain, "[::ffff:10.0.0.2%0]:3000")) end)
    []
  end

  # The gateway applies at once, and writes the marker after the deadline.
  defp arrange("the marker is late", ctx, _) do
    old = Sim.head(ctx.sim).digest
    Sim.set(ctx.sim, marker: {:holds, fn -> old end})

    # The publisher keeps a deadline that it is given. Without `confirm_timeout`
    # the wait ends there too, so one clock gates the wait and the marker.
    deadline = System.monotonic_time(:millisecond) + 600
    send(self(), {:publication_deadline, deadline})

    reload = fn ->
      Sim.reload(ctx.sim)

      spawn(fn ->
        Process.sleep(max(deadline + 1 - System.monotonic_time(:millisecond), 0))
        Sim.write_marker(ctx.sim)
      end)
    end

    [render: [deadline: deadline, reload: reload]]
  end
end
