defmodule Mjolnir.Gateway.StopDeployTest.Handler do
  @moduledoc false
  # Hands on the lines of a decision, and answers late when it is told to.
  def log(%{msg: msg, level: level}, %{config: %{test: test, blocks: blocks}}) do
    line =
      case msg do
        {:string, text} -> IO.chardata_to_string(text)
        other -> inspect(other)
      end

    if line =~ "app previous VM" do
      if blocks do
        send(test, {:writing, self()})
        receive(do: (:release -> :ok))
      end

      send(test, {:line, level, line})
    end
  end
end

defmodule Mjolnir.Gateway.StopDeployTest do
  @moduledoc """
  The stop of the previous VM as the deploy wires it (`add-serialised-vm-stop`, D7
  and D8, Q1 to Q5): tasks TB3, TB5, TB7 and TB9, and the cases of TB1 and TB4 that
  go through the deploy. The decision itself is tested in `Mjolnir.Deploy.StopTest`.

  App `app` is on VM A and is replaced by B. C is a third VM.
  """

  use ExUnit.Case, async: false

  alias Mjolnir.API.Adopt
  alias Mjolnir.Deploy.Orchestrator
  alias Mjolnir.Deploy.Registry
  alias Mjolnir.Deploy.Runtime
  alias Mjolnir.Deploy.VmLock
  alias Mjolnir.Gateway.BaseFile
  alias Mjolnir.Gateway.Certs
  alias Mjolnir.Gateway.RouteReconciler
  alias Mjolnir.Gateway.StopDeployTest.Handler
  alias Mjolnir.Test.GatewayCutover, as: Cutover
  alias Mjolnir.Test.GatewaySim, as: Sim
  alias Mjolnir.Test.LockWait
  alias Mjolnir.Test.StandInVm

  @domain "app.example.com"
  @hand "gateway.d/hand.toml"
  @base Sim.domain("example.com") <> Sim.route("base.example.com", "10.0.0.50:80")
  @to_a Sim.route("j.example.com", "10.0.0.1:9")
  @guest %{
    pin: %{pin: "bun-microkernel-1", cmdline: "console=ttyS0", kernel_sha256: "ab"},
    entry: "dist/server.js",
    image: %{path: "/images/d1.ext4", digest: "d1", size: 1, entry: "dist/server.js", files: []},
    app_slug: "app"
  }
  @settings [
    :stop_decide_ms,
    :stop_evidence_ms,
    :stop_accept_ms,
    :vm_stop_timeout_ms,
    :stop_cleanup_ms
  ]

  setup do
    saved = for key <- @settings, do: {key, Application.fetch_env(:mjolnir, key)}

    on_exit(fn ->
      for {key, value} <- saved do
        case value do
          {:ok, value} -> Application.put_env(:mjolnir, key, value)
          :error -> Application.delete_env(:mjolnir, key)
        end
      end
    end)

    Logger.put_module_level(Mjolnir.Deploy.Stop, :info)
    on_exit(fn -> Logger.delete_module_level(Mjolnir.Deploy.Stop) end)
    handler(false)
  end

  defp handler(blocks) do
    _ = :logger.remove_handler(:stop_deploy_test)
    config = %{config: %{test: self(), blocks: blocks}}
    :ok = :logger.add_handler(:stop_deploy_test, Handler, config)
    on_exit(fn -> :logger.remove_handler(:stop_deploy_test) end)
  end

  # ── A redeploy ─────────────────────────────────────────────────────────────

  defp set(settings), do: for({key, ms} <- settings, do: Application.put_env(:mjolnir, key, ms))

  # `mode`: the gateway answers, or nothing is at the path of its socket, or `off`.
  defp world(mode \\ :socket, opts \\ []) do
    ctx = Cutover.start!(Keyword.merge([base: @base], opts)) |> Cutover.on_a!()
    if mode == :absent, do: Sim.set(ctx.sim, socket: :absent)
    off = if mode == :off, do: [gateway_serving_query: :off], else: []
    c = Mjolnir.VmId.generate()
    ips = %{ctx.a => "10.0.0.1", ctx.b => "10.0.0.2", c => "10.0.0.3"}

    vm = fn id ->
      {:ok, pid} = StandInVm.start(id, ips[id])
      on_exit(fn -> Process.exit(pid, :kill) end)
      pid
    end

    w = Map.merge(ctx, %{c: c, ips: ips, off: off, vm_b: vm.(ctx.b), vm_c: vm.(c)})
    test = self()

    for {id, pid} <- [{w.a, w.vm_a}, {w.b, w.vm_b}, {w.c, w.vm_c}] do
      StandInVm.set(pid, on_stop_by: fn _ -> send(test, {:request, id}) end)
    end

    with_reconciler(w)
  end

  defp with_reconciler(w) do
    ids = Map.keys(w.ips)
    render = [running_vm_ids: ids, ip_resolver: &Map.get(w.ips, &1), budget: 600] ++ w.off
    Map.put(w, :reconciler, Cutover.reconciler!(w, render: render))
  end

  # Redeploys the app to `new:`, in a process of its own. `before` and `later` run
  # around the publication; `ops` are of the deploy.
  defp deploy(w, opts \\ []) do
    test = self()
    new = Keyword.get(opts, :new, w.b)

    publish = fn ->
      Keyword.get(opts, :before, fn -> :ok end).()
      reply = RouteReconciler.publish(w.reconciler, 10_000)
      Sim.set(w.sim, phase: :veto)
      Keyword.get(opts, :later, fn -> :ok end).()
      reply
    end

    ops =
      %{
        spawn: fn _ -> {:ok, %{id: new}} end,
        get_ticket: fn _ -> {:ok, "ticket"} end,
        exec: fn _, _, _ -> {:ok, ""} end,
        stop: fn _ -> flunk("a stop by id") end,
        registry_get: &Registry.get(w.registry, &1),
        registry_put: &Registry.put(w.registry, &1, &2),
        generation: &Registry.generation(w.registry, &1),
        guest_ip: &Map.fetch!(w.ips, &1),
        reserved_hosts: fn -> {:ok, MapSet.new()} end,
        apexes: fn -> {:ok, ["example.com"]} end,
        publish: publish
      }
      |> Map.merge(Map.new(Sim.serving(w.sim) ++ w.off))
      |> Map.merge(Map.new(Keyword.get(opts, :ops, [])))
      |> Map.reject(&match?({:generation, nil}, &1))

    guest = if opts[:guest], do: [guest: @guest], else: []

    start = fn ->
      Runtime.start(
        "app",
        "snap",
        %{start_command: "true", port: 3000},
        [
          ops: ops,
          routes_enabled: true,
          custom_domain: Keyword.get(opts, :explicit),
          ticket_timeout: 1_000,
          gateway_domain: "vm.example"
        ] ++ guest
      )
    end

    pid = spawn(fn -> send(test, {:done, new, start.()}) end)
    on_exit(fn -> Process.exit(pid, :kill) end)
    pid
  end

  defp done(w, id \\ nil) do
    id = id || w.b
    assert_receive {:done, ^id, {:ok, result}}, 5_000
    result
  end

  defp run(w, opts \\ []) do
    deploy(w, opts)
    done(w, opts[:new])
  end

  defp gate(step) do
    test = self()

    fn
      ^step ->
        send(test, {:at, step, self()})
        receive(do: ({:go, ^step} -> :ok))

      _ ->
        :ok
    end
  end

  defp at(step) do
    assert_receive {:at, ^step, worker}, 5_000
    worker
  end

  defp go(worker, step), do: send(worker, {:go, step})
  defp on(step, fun), do: fn other -> if other == step, do: fun.() end

  defp requests do
    receive do
      {:request, id} -> [id | requests()]
    after
      0 -> []
    end
  end

  defp now, do: System.monotonic_time(:millisecond)

  # A clock that stands, and what moves it.
  defp clock do
    cell = :atomics.new(1, [])
    :atomics.put(cell, 1, now())
    {fn -> :atomics.get(cell, 1) end, &:atomics.add(cell, 1, &1)}
  end

  defp eventually(fun, left \\ 400) do
    cond do
      fun.() -> :ok
      left == 0 -> flunk("it did not happen")
      true -> Process.sleep(5) && eventually(fun, left - 1)
    end
  end

  defp request_queued(vm) do
    eventually(fn ->
      {:messages, messages} = Process.info(vm, :messages)
      Enum.any?(messages, &match?({:"$gen_call", _, {:stop_by, _}}, &1))
    end)
  end

  # A answers its state read and is then held, before it can take a request.
  defp hold_after_read(w), do: StandInVm.set(w.vm_a, on_state: fn -> send(self(), :block) end)

  defp hosts(w), do: Sim.get(w.sim, :live).hosts
  defp to_a?(w), do: Enum.any?(hosts(w), &((&1["backend"] || "") =~ ~r/\A10\.0\.0\.1:/))
  defp asked(w), do: for({:ask, %{phase: phase}} <- Sim.events(w.sim), do: phase)

  defp stopped!(w, result) do
    refute Map.has_key?(result, :route)
    refute Map.has_key?(result, :previous_vm)
    line = "Deploy.Runtime: app previous VM #{w.a} stopped"
    assert_receive {:line, :info, ^line}, 2_000
    refute Process.alive?(w.vm_a)
    assert requests() == [w.a]
  end

  defp kept!(w, result, word) do
    assert %{route: "pending", previous_vm: "kept", previous_vm_reason: ^word} = result
    assert result.previous_vm_id == w.a
    line = "Deploy.Runtime: app previous VM #{w.a} kept (#{word})"
    assert_receive {:line, :warning, ^line}, 2_000
    assert Process.alive?(w.vm_a)
  end

  defp survives!(:kept, w), do: assert(Process.alive?(w.vm_a))
  defp survives!(:unknown, _), do: :ok

  defp unknown!(w, result, word) do
    assert %{route: "pending", previous_vm: "unknown", previous_vm_reason: ^word} = result
    assert result.previous_vm_id == w.a
    line = "Deploy.Runtime: app previous VM #{w.a} unknown (#{word})"
    assert_receive {:line, :warning, ^line}, 2_000
  end

  # ── TB7 ────────────────────────────────────────────────────────────────────

  # Every row of T2 to T4 that a deploy can reach, once per word and result. The
  # worker's `served` (T4, row 7) is one it cannot: the deploy has made that check on
  # the same body. `Mjolnir.Deploy.StopTest` gives the worker its input for it.
  @rows [
    {:kept, "route", :s1a},
    {:kept, "omitted", :s1b},
    {:kept, "target", :s1b},
    {:kept, "served", :s1b},
    {:kept, "named", :s2},
    {:kept, "process", :s2},
    {:kept, "state", :s2},
    {:kept, "untyped", :s2},
    {:kept, "points", :s2},
    {:kept, "veto", :s2},
    {:kept, "base", :s2},
    {:kept, "registry", :s2},
    {:kept, "count", :s2},
    {:kept, "deadline", :s2},
    {:kept, "stale", :s2},
    {:kept, "expired", :s2},
    {:kept, "not_running", :s2},
    {:kept, "died", :s2},
    {:unknown, "died", :s3},
    {:unknown, "deadline", :s3},
    {:unknown, "unproven", :s3},
    {:unknown, "abnormal", :s3},
    {:unknown, "ending", :s3},
    {:unknown, "gone", :s3},
    {:unknown, "no_answer", :s3}
  ]

  defp sentence(:s1a, a, _) do
    "the route is not confirmed; previous VM #{a} may still be running. " <>
      "Check that no route or app still uses it before mj kill #{a}. " <>
      "Until then both versions can run, including scheduled jobs against a shared database."
  end

  defp sentence(:s1b, a, _) do
    "the publication is confirmed, but app.example.com is not verified at the new VM; " <>
      "previous VM #{a} may still be running. " <>
      "Check that no route or app still uses it before mj kill #{a}. " <>
      "Until then both versions can run, including scheduled jobs against a shared database."
  end

  defp sentence(:s2, a, word) do
    "the route is confirmed; previous VM #{a} was not stopped (#{word}) and may still be " <>
      "running. Check that no route or app still uses it before mj kill #{a}. " <>
      "Until then both versions can run, including scheduled jobs against a shared database."
  end

  defp sentence(:s3, a, word) do
    "the route is confirmed; a stop may have been sent to previous VM #{a}, and it was not " <>
      "seen to end cleanly (#{word}). It may have ended, may be ending or may still be " <>
      "running: see mj info #{a}. Check that no route or app still uses it before mj kill #{a}."
  end

  # The world, and the options of its deploy.
  defp arrange(:kept, "untyped"), do: {world(:socket, untyped: true), []}

  defp arrange(kind, word) do
    w = world()
    {w, row(kind, word, w)}
  end

  defp row(:kept, "route", _), do: [ops: [publish: fn -> {:ok, :pending} end]]

  defp row(:kept, "omitted", w) do
    Sim.save!(w.sim, @hand, Sim.route(@domain, "10.0.0.9:80"))
    []
  end

  # B answers at another address than the one that was published for it.
  defp row(:kept, "served", w) do
    StandInVm.set(w.vm_b, ip: "10.0.0.99")
    []
  end

  defp row(:kept, "target", w) do
    StandInVm.set(w.vm_b, ip: nil)
    []
  end

  defp row(:kept, "named", w) do
    Cutover.seed!(w, "other", w.a, nil)
    []
  end

  defp row(:kept, "process", w) do
    GenServer.call(w.vm_a, :unregister)
    []
  end

  defp row(:kept, "state", w) do
    StandInVm.set(w.vm_a, state: :paused)
    []
  end

  defp row(:kept, "points", w) do
    Sim.save!(w.sim, @hand, @to_a)
    []
  end

  # In the live table only.
  defp row(:kept, "veto", w) do
    later = fn ->
      Sim.save!(w.sim, @hand, @to_a)
      Sim.signal(w.sim)
    end

    [later: later]
  end

  defp row(:kept, "base", _), do: [later: fn -> BaseFile.transact(fn -> :ok end) end]
  defp row(:kept, "registry", _), do: reads({:error, :incomplete_load})
  defp row(:kept, "count", _), do: reads({:error, :timeout})
  defp row(:kept, "deadline", _), do: jump(8, 15_000)
  defp row(:kept, "stale", _), do: jump(8, 3_000)

  defp row(:kept, "expired", w) do
    StandInVm.set(w.vm_a, now: fn -> 1_000_000_000_000_000 end)
    []
  end

  defp row(:kept, "not_running", w),
    do: at_step(9, fn -> StandInVm.set(w.vm_a, state: :paused) end)

  defp row(:kept, "died", _), do: at_step(5, fn -> Process.exit(self(), :kill) end)
  defp row(:unknown, "died", _), do: at_step(:announced, fn -> Process.exit(self(), :kill) end)

  defp row(:unknown, "deadline", _) do
    {read, advance} = clock()

    ends = fn ->
      advance.(29_000)
      Process.exit(self(), :kill)
    end

    [ops: [now: read, at: on(:announced, ends)]]
  end

  # A clock behind the node's at the start, so that the end is soon.
  defp row(:unknown, "unproven", _) do
    set(stop_decide_ms: 0, stop_accept_ms: 0, vm_stop_timeout_ms: 0, stop_cleanup_ms: 0)
    started = now() - 1_500

    lock = fn _, _ ->
      Process.flag(:trap_exit, true)
      Process.sleep(:infinity)
    end

    [ops: [now: fn -> started end, lock: lock]]
  end

  defp row(:unknown, "abnormal", w) do
    StandInVm.set(w.vm_a, on_terminate: fn -> Process.exit(self(), :kill) end)
    []
  end

  defp row(:unknown, "ending", w) do
    set(vm_stop_timeout_ms: 300)
    StandInVm.set(w.vm_a, on_terminate: fn -> receive(do: (:release -> :ok)) end)
    []
  end

  defp row(:unknown, "gone", w) do
    test = self()

    ends = fn _ ->
      send(test, {:request, w.a})
      exit(:normal)
    end

    StandInVm.set(w.vm_a, on_stop_by: ends)
    []
  end

  defp row(:unknown, "no_answer", w) do
    set(stop_accept_ms: 50)
    hold_after_read(w)
    []
  end

  defp reads(answer), do: [ops: [generation: fn _ -> answer end]]
  defp at_step(step, fun), do: [ops: [at: on(step, fun)]]

  defp jump(step, ms) do
    {read, advance} = clock()
    [ops: [now: read, at: on(step, fn -> advance.(ms) end)]]
  end

  describe "TB7: what the deployer and the journal read" do
    for {kind, word, sentence} <- @rows, guest <- [false, true] do
      test "#{kind}, #{word}#{if guest, do: ", of a microkernel guest"}" do
        {kind, word} = {unquote(kind), unquote(word)}
        {w, opts} = arrange(kind, word)
        result = run(w, [guest: unquote(guest)] ++ opts)

        # The row, and what it finds in the way.
        file = %{"omitted" => "hand.toml", "served" => "apps.toml"}[word]
        conflict = if file, do: " A conflicting declaration is in gateway.d/#{file}.", else: ""

        assert Map.take(result, fields()) == %{
                 route: "pending",
                 route_detail: sentence(unquote(sentence), w.a, word) <> conflict,
                 previous_vm: to_string(kind),
                 previous_vm_id: w.a,
                 previous_vm_reason: word
               }

        line = "Deploy.Runtime: app previous VM #{w.a} #{kind} (#{word})"
        assert_receive {:line, :warning, ^line}, 2_000
        refute_received {:line, _, _}
        survives!(kind, w)
      end
    end

    for guest <- [false, true] do
      test "stopped#{if guest, do: ", of a microkernel guest"}" do
        w = world()
        result = run(w, guest: unquote(guest))
        assert Map.take(result, fields()) == %{}
        stopped!(w, result)
        refute_received {:line, _, _}
      end

      # Wrong: the new VM named as the previous one.
      test "a first deploy and the same VM again#{if guest, do: ", of a microkernel guest"}" do
        for row <- [:first, :same],
            how <- [:route, :omitted, :target, :served, :confirmed] do
          w = world()

          if row == :first,
            do: :ok = Registry.delete(w.registry, "app"),
            else: Cutover.seed!(w, "app", w.b, @domain)

          opts = if how == :confirmed, do: [], else: row(:kept, to_string(how), w)
          result = run(w, [guest: unquote(guest), explicit: @domain] ++ opts)

          expected =
            if how == :confirmed,
              do: %{},
              else: %{route: "pending", route_detail: "the route is not confirmed"}

          assert {row, how, Map.take(result, fields())} == {row, how, expected}
          assert requests() == []
        end

        refute_receive {:line, _, _}, 50
      end

      # Wrong: the two ids compared as they are written.
      test "the same VM under its old id#{if guest, do: ", of a microkernel guest"}" do
        for how <- [:route, :target, :confirmed] do
          w = world()

          old =
            "0f8fad5b-d9cb-469f-a165-" <>
              Base.encode16(:crypto.strong_rand_bytes(6), case: :lower)

          new = Mjolnir.VmId.storage_id(old)
          refute new == old
          {:ok, vm} = StandInVm.start(new, "10.0.0.2")
          on_exit(fn -> Process.exit(vm, :kill) end)
          ips = Map.merge(w.ips, %{old => "10.0.0.2", new => "10.0.0.2"})
          w = with_reconciler(%{w | b: new, vm_b: vm, ips: ips})
          Cutover.seed!(w, "app", old, @domain)
          assert {:ok, %{service_vm_id: ^old}} = Registry.get(w.registry, "app")

          opts = if how == :confirmed, do: [], else: row(:kept, to_string(how), w)
          result = run(w, [guest: unquote(guest)] ++ opts)

          expected =
            if how == :confirmed,
              do: %{},
              else: %{route: "pending", route_detail: "the route is not confirmed"}

          assert {how, Map.take(result, fields())} == {how, expected}
          assert Process.alive?(vm)
        end

        refute_receive {:line, _, _}, 50
      end
    end

    test "untyped and an incomplete registry together: untyped" do
      w = world(:socket, untyped: true)
      kept!(w, run(w, reads({:error, :incomplete_load})), "untyped")
    end

    test "the orchestrator's result, its progress line, and the last line of the API" do
      for {kind, word} <- [{:kept, "points"}, {:unknown, "died"}, {:stopped, nil}] do
        {w, opts} = if word, do: arrange(kind, word), else: {world(), []}
        service = run(w, opts)
        {:ok, result} = orchestrated(service)
        assert Map.take(result, fields()) == Map.take(service, fields())
        assert map_size(Map.take(result, fields())) == if(word, do: 5, else: 0)
        assert result.service_vm_id == w.b
        lines = progress()
        assert Enum.any?(lines, &(&1 == {"run", service[:route_detail]})) == (word != nil)

        last = last_line(result)
        assert last["ok"] == true

        for key <- fields(),
            do: assert({key, last[to_string(key)]} == {key, service[key]})
      end
    end
  end

  defp fields, do: [:route, :route_detail, :previous_vm, :previous_vm_id, :previous_vm_reason]

  defp progress do
    receive do
      {:progress, stage, line} -> [{stage, line} | progress()]
    after
      0 -> []
    end
  end

  defp orchestrated(service) do
    test = self()
    plan = %{runtime: "node@20", package_manager: :bun, steps: [], start_command: "x", port: 3000}

    ops = %{
      detect: fn _ -> {:ok, plan} end,
      build: fn _, _, _ ->
        {:ok, %{release_snapshot: "snap", cache_hits: 0, cache_misses: 0, built: []}}
      end,
      read_secrets: fn _ -> :none end,
      run: fn _, _, _, _ -> {:ok, service} end
    }

    Orchestrator.deploy("app", System.tmp_dir!(),
      ops: ops,
      deployer: "x",
      on_progress: fn stage, line -> send(test, {:progress, stage, line}) end
    )
  end

  # The route of the API, with an orchestrator that answers `result`.
  defp last_line(result) do
    dir = Path.join(System.tmp_dir!(), "stop-api-#{Mjolnir.VmId.generate()}")
    File.mkdir_p!(Path.join(dir, "app"))
    on_exit(fn -> File.rm_rf(dir) end)
    File.write!(Path.join(dir, "app/README.md"), "# hi")
    tar = Path.join(dir, "src.tgz")
    files = [{~c"app", to_charlist(Path.join(dir, "app"))}]
    :ok = :erl_tar.create(to_charlist(tar), files, [:compressed])

    :persistent_term.put(__MODULE__, result)
    on_exit(fn -> :persistent_term.erase(__MODULE__) end)
    was = Application.fetch_env(:mjolnir, :deploy_src_dir)
    Application.put_env(:mjolnir, :deploy_src_dir, Path.join(dir, "src"))

    on_exit(fn ->
      case was do
        {:ok, was} -> Application.put_env(:mjolnir, :deploy_src_dir, was)
        :error -> Application.delete_env(:mjolnir, :deploy_src_dir)
      end
    end)

    with_module(
      Orchestrator,
      quote do
        def deploy(_, _, _), do: {:ok, :persistent_term.get(unquote(__MODULE__))}
      end,
      fn ->
        conn =
          Plug.Test.conn(:post, "/api/deploy", File.read!(tar))
          |> Map.put(:remote_ip, {127, 0, 0, 1})
          |> Plug.Conn.put_req_header("x-app-name", "app")
          |> Plug.Conn.put_req_header("x-owner-id", "4vJ9JU1bJJE96FWSJKvHsmmFADCg4gpZQff4P3bkLKi")
          |> Mjolnir.API.Router.call(Mjolnir.API.Router.init([]))

        assert conn.status == 200
        conn.resp_body |> String.split("\n", trim: true) |> List.last() |> Jason.decode!()
      end
    )
  end

  # `module` with another body while `fun` runs. The shipped one is loaded again.
  defp with_module(module, body, fun) do
    was = Code.get_compiler_option(:ignore_module_conflict)
    Code.put_compiler_option(:ignore_module_conflict, true)

    try do
      Module.create(module, body, Macro.Env.location(__ENV__))
      fun.()
    after
      Code.put_compiler_option(:ignore_module_conflict, was)
      :code.purge(module)
      {:module, _} = :code.load_file(module)
    end
  end

  # ── TB1 and TB4, through the deploy ────────────────────────────────────────

  describe "the deploy as wired" do
    # M19, M12. Wrong: another VM's id handed over, for the lock, the state, the
    # count or the stop. C runs and no route names it.
    test "the lock, the state, the count and the stop are of A" do
      w = world()
      test = self()

      for {id, pid} <- [{w.a, w.vm_a}, {w.c, w.vm_c}],
          do: StandInVm.set(pid, on_state: fn -> send(test, {:read, id}) end)

      lock = fn id, fun ->
        send(test, {:locks, id})
        VmLock.transact(id, fun)
      end

      count = fn id ->
        send(test, {:counts, id})
        Registry.generation(w.registry, id)
      end

      stopped!(w, run(w, ops: [lock: lock, generation: count]))
      a = w.a
      assert_received {:locks, ^a}
      assert_received {:read, ^a}
      assert_received {:counts, ^a}
      refute_received {:locks, _}
      refute_received {:read, _}
      refute_received {:counts, _}
      assert Process.alive?(w.vm_c)
    end

    test "an address of A that is none keeps it before the check is asked" do
      w = world()
      StandInVm.set(w.vm_a, ip: "10.0.0.one")
      kept!(w, run(w), "state")
    end

    test "without a function of its own the count is read from the deploy registry" do
      w = default_registry()
      stopped!(w, run(w, ops: [generation: nil]))
    end

    # Wrong: a default that answers what the deploy expects.
    test "and that count keeps A when an adoption came after the write" do
      w = default_registry()
      kept!(w, run(w, later: fn -> adopted(w) end, ops: [generation: nil]), "count")
      assert requests() == []
    end

    # Steer 45. Wrong: an exception in the deploy, after its registry write.
    for key <- @settings do
      test "a setting that is no integer has its default: #{key}" do
        for given <- [1.5, :infinity, nil, "20"] do
          w = world()
          set([{unquote(key), given}])
          stopped!(w, run(w))
        end
      end
    end

    # The registry of the application, on files of this test.
    defp default_registry do
      :ok = Supervisor.terminate_child(Mjolnir.Deploy.Supervisor, Registry)
      on_exit(fn -> {:ok, _} = Supervisor.restart_child(Mjolnir.Deploy.Supervisor, Registry) end)
      w = world()
      opts = [name: Registry, dir: Path.join(w.dir, "default")]
      start_supervised!(%{id: Registry, start: {Registry, :start_link, [opts]}})
      w = with_reconciler(%{w | registry: Registry})
      Cutover.seed!(w, "app", w.a, @domain)
      w
    end

    # M5. Wrong: the check read again.
    test "the body that is judged is the one the confirmation returned" do
      for mode <- [:off, :absent] do
        w = world(mode)
        later = fn -> Sim.save!(w.sim, @hand, @to_a) end
        stopped!(w, run(w, later: later))
        {:ok, body} = Sim.look(w.sim, %{})
        assert Enum.any?(body["hosts"], &(&1["backend"] == "10.0.0.1:9"))
      end
    end

    # M18.
    test "the worker killed after it announced: unknown and pending, and nothing was sent" do
      w = world()
      deploy(w, ops: [at: gate(:announced)])
      Process.exit(at(:announced), :kill)
      unknown!(w, done(w), "died")
      assert requests() == []
      assert %{state: :running} = GenServer.call(w.vm_a, :get_state)
    end

    # Wrong: the line written in the process of the deploy.
    test "steer 43: a log handler that blocks holds the line and not the deploy" do
      handler(true)

      for {opts, line} <- [{[], "stopped"}, {reads({:error, :timeout}), "kept (count)"}] do
        w = world()
        deploy = deploy(w, opts)
        done(w)
        eventually(fn -> not Process.alive?(deploy) end)
        assert_receive {:writing, writer}, 2_000
        assert writer != deploy
        refute_received {:line, _, _}
        send(writer, :release)
        line = "Deploy.Runtime: app previous VM #{w.a} #{line}"
        assert_receive {:line, _, ^line}, 2_000
      end
    end
  end

  # ── TB3 ────────────────────────────────────────────────────────────────────

  # An adoption of A by app `y`, as the API makes it. Returns when it has read A once
  # and was refused A's lock.
  defp adopt(w) do
    test = self()

    read = fn id ->
      n = Process.get(:reads, 0) + 1
      Process.put(:reads, n)
      send(test, {:adoption_asks, n})
      vm = Mjolnir.VM.get(id)
      send(test, {:adoption_read, n, elem(vm, 0)})
      vm
    end

    ops = Map.put(adopt_ops(w), :vm_get, read)

    LockWait.refused!(w.a, fn ->
      send(test, {:adopted, Adopt.adopt("y", w.a, 3000, release_snapshot: "s", ops: ops)})
    end)

    assert_received {:adoption_read, 1, :ok}
    refute_received {:adoption_asks, 2}
  end

  # The same, in this process and at once.
  defp adopted(w) do
    {:ok, _} = Adopt.adopt("y", w.a, 3000, release_snapshot: "s", ops: adopt_ops(w))
  end

  defp adopt_ops(w) do
    %{
      registry_get: &Registry.get(w.registry, &1),
      registry_put: &Registry.put(w.registry, &1, &2),
      reconcile: fn -> :ok end
    }
  end

  defp count(w, id) do
    {:ok, %{count: count}} = Registry.generation(w.registry, id)
    count
  end

  describe "TB3: the schedule of D1" do
    test "C replaces B while the decision about A runs: A is stopped" do
      w = world()
      deploy(w, ops: [at: gate(6)])
      worker = at(6)
      # B's own deploy has not returned, and its row is replaced already.
      result = run(w, new: w.c)
      refute Map.has_key?(result, :route)
      line = "Deploy.Runtime: app previous VM #{w.b} stopped"
      assert_receive {:line, :info, ^line}, 2_000
      assert requests() == [w.b]

      go(worker, 6)
      stopped!(w, done(w))
      refute Enum.any?(Registry.list(w.registry), &(&1.service_vm_id == w.a))
      refute to_a?(w)
      refute File.read!(w.sim.path) =~ "10.0.0.1:"
      assert [%{"backend" => "10.0.0.3:3000"}] = Enum.filter(hosts(w), &(&1["fqdn"] == @domain))
    end

    test "an adoption of A waits for the lock, and finds no VM" do
      w = world()
      deploy(w, ops: [at: gate(6)])
      worker = at(6)
      before = count(w, w.a)
      adopt(w)
      assert count(w, w.a) == before
      go(worker, 6)
      stopped!(w, done(w))
      assert_receive {:adoption_read, 2, :error}, 12_000
      assert_receive {:adopted, {:error, :vm_not_found}}
      refute Enum.any?(Registry.list(w.registry), &(&1.service_vm_id == w.a))
    end

    test "C is served before the question is asked: A is kept, by the veto" do
      w = world()
      deploy(w, ops: [at: gate(4)])
      worker = at(4)
      run(w, new: w.c)
      assert requests() == [w.b]
      go(worker, 4)
      kept!(w, done(w), "veto")
      assert requests() == []
    end

    # M17. Wrong: the expected count read afresh by the deploy.
    test "an adoption between the write and the decision: A is kept, by the count" do
      w = world()
      kept!(w, run(w, later: fn -> adopted(w) end), "count")
      assert requests() == []
    end
  end

  # ── TB5 ────────────────────────────────────────────────────────────────────

  # The real edit of the base file. Held between its read and its write.
  defp install(w) do
    test = self()
    toml = Path.join(w.sim.dir, "gateway.toml")

    pid =
      spawn(fn ->
        result =
          Certs.ensure("u.example.com",
            cert: "cert",
            key: "key",
            domain: false,
            gateway_toml_path: toml,
            certs_dir: Path.join(w.dir, "certs"),
            validate_pair: fn _, _ -> :ok end,
            cert_covers: fn _, _ -> :ok end,
            chown: fn _, _, _ -> :ok end,
            check: fn _ -> :ok end,
            reload: fn -> Sim.signal(w.sim) end,
            after_read: fn ->
              send(test, {:install_read, self()})
              receive(do: (:release -> :ok))
            end
          )

        send(test, {:installed, result})
      end)

    on_exit(fn -> Process.exit(pid, :kill) end)
    assert_receive {:install_read, ^pid}, 5_000
    pid
  end

  defp installed(pid) do
    send(pid, :release)
    assert_receive {:installed, {:ok, :installed}}, 5_000
  end

  defp with_j(mode), do: world(mode, base: @base <> @to_a)
  defp drop_j(w), do: Sim.save!(w.sim, "gateway.toml", @base)
  defp base_file(w), do: File.read!(Path.join(w.sim.dir, "gateway.toml"))

  describe "TB5: an older base file" do
    # TB9 for the two modes in which nothing is asked.
    for mode <- [:socket, :absent, :off] do
      # Wrong: the decision without step 5.
      test "an install that is in flight: kept, and A serves what it brings back (#{mode})" do
        w = with_j(unquote(mode))
        install = install(w)
        drop_j(w)
        kept!(w, run(w), "base")
        refute to_a?(w)
        installed(install)
        assert base_file(w) =~ "u.example.com"
        assert to_a?(w)
        assert requests() == []
        assert Process.alive?(w.vm_a)
        asked!(w, unquote(mode))
      end

      # Wrong: the second reading of `began` not compared. Nothing was in flight at the
      # note, and `finished` has not moved.
      test "an install that begins after the note and is still in flight (#{mode})" do
        w = with_j(unquote(mode))
        {worker, install} = install_after_note(w)
        {_, began, finished} = BaseFile.activity()
        assert began == finished + 1
        go(worker, 5)
        kept!(w, done(w), "base")
        assert requests() == []
        installed(install)
        assert to_a?(w)
        assert Process.alive?(w.vm_a)
        asked!(w, unquote(mode))
      end

      # Wrong: step 5 passes when nothing is in flight at each of the two reads.
      test "an install that begins after the note and ends before the second read (#{mode})" do
        w = with_j(unquote(mode))
        {worker, install} = install_after_note(w)
        installed(install)
        assert to_a?(w)
        go(worker, 5)
        kept!(w, done(w), "base")
        assert requests() == []
        asked!(w, unquote(mode))
      end

      test "in flight at the note, and ended by the second read (#{mode})" do
        w = with_j(unquote(mode))
        install = install(w)
        drop_j(w)
        deploy(w, ops: [at: gate(5)])
        worker = at(5)
        installed(install)
        go(worker, 5)
        kept!(w, done(w), "base")
        assert requests() == []
        asked!(w, unquote(mode))
      end
    end

    # A deploy whose worker waits before step 5, and an install that read the file with
    # J after the note. J was gone again before the publication was asked for.
    defp install_after_note(w) do
      test = self()
      # Nothing is in flight at the note, also after a holder that was killed elsewhere.
      BaseFile.transact(fn -> :ok end)
      assert {_, idle, idle} = BaseFile.activity()

      before = fn ->
        send(test, {:asks, self()})
        receive(do: (:go -> :ok))
      end

      deploy(w, before: before, ops: [at: gate(5)])
      assert_receive {:asks, deploy}, 5_000
      install = install(w)
      drop_j(w)
      send(deploy, :go)
      {at(5), install}
    end

    # The gateway was asked by the publication and the veto, or never.
    defp asked!(w, :socket), do: assert(asked(w) != [])
    defp asked!(w, _), do: assert(asked(w) == [])

    # M13. Wrong: the note taken after the publication.
    test "an edit that begins and ends while the publication is asked for" do
      w = world()
      kept!(w, run(w, before: fn -> BaseFile.transact(fn -> :ok end) end), "base")
      assert requests() == []
    end

    test "an install that ended before the note: the check has its route" do
      w = with_j(:socket)
      install = install(w)
      drop_j(w)
      installed(install)
      kept!(w, run(w), "points")
    end

    test "an install that begins after the second read has no route to A" do
      w = with_j(:socket)
      drop_j(w)
      deploy(w, ops: [at: gate(6)])
      worker = at(6)
      install = install(w)
      go(worker, 6)
      stopped!(w, done(w))
      installed(install)
      assert base_file(w) =~ "u.example.com"
      refute base_file(w) =~ "j.example.com"
      refute to_a?(w)
    end

    test "no edit at all: stopped" do
      w = with_j(:socket)
      drop_j(w)
      stopped!(w, run(w))
    end
  end

  # ── TB9 ────────────────────────────────────────────────────────────────────

  describe "TB9: with nothing to ask" do
    for mode <- [:off, :absent] do
      test "a request that waits, and ends inside or outside its time (#{mode})" do
        w = world(unquote(mode))
        hold_after_read(w)
        deploy(w)
        request_queued(w.vm_a)
        send(w.vm_a, :release)
        stopped!(w, done(w))
        assert asked(w) == []

        w = world(unquote(mode))
        {read, advance} = clock()
        hold_after_read(w)
        StandInVm.set(w.vm_a, now: read)
        deploy(w, ops: [now: read])
        request_queued(w.vm_a)
        advance.(2_001)
        send(w.vm_a, :release)
        kept!(w, done(w), "expired")
        assert requests() == [w.a]
        assert asked(w) == []

        set(stop_accept_ms: 50)
        w = world(unquote(mode))
        hold_after_read(w)
        deploy(w)
        unknown!(w, done(w), "no_answer")
        send(w.vm_a, :release)
        assert %{state: :running} = GenServer.call(w.vm_a, :get_state)
        assert requests() == [w.a]
        assert asked(w) == []
      end

      test "the lock held past the end: kept, deadline (#{mode})" do
        w = world(unquote(mode))
        test = self()

        holder =
          spawn(fn ->
            VmLock.transact(w.a, fn ->
              send(test, :held)
              Process.sleep(:infinity)
            end)
          end)

        on_exit(fn -> Process.exit(holder, :kill) end)
        assert_receive :held
        set(stop_decide_ms: 0, stop_accept_ms: 0, vm_stop_timeout_ms: 0, stop_cleanup_ms: 2_000)
        started = now() - 1_700
        first = :atomics.new(1, [])
        read = fn -> if :atomics.add_get(first, 1, 1) == 1, do: started, else: now() end
        kept!(w, run(w, ops: [now: read]), "deadline")
        assert requests() == []
        assert asked(w) == []
      end

      # The rest of TB2: how A ends or does not, once a request is on its way.
      for {kind, word} <- [
            {:kept, "expired"},
            {:kept, "not_running"},
            {:unknown, "gone"},
            {:unknown, "ending"},
            {:unknown, "abnormal"},
            {:unknown, "died"}
          ] do
        test "a request and its end: #{kind}, #{word} (#{mode})" do
          w = world(unquote(mode))
          result = run(w, row(unquote(kind), unquote(word), w))
          unquote(:"#{kind}!")(w, result, unquote(word))
          # Lost after its announcement and before it was sent.
          assert length(requests()) == unquote(if word == "died", do: 0, else: 1)
          assert asked(w) == []
        end
      end
    end
  end
end
