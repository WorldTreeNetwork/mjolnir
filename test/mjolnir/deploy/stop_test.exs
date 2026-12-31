defmodule Mjolnir.Deploy.StopTest.Reads do
  @moduledoc false
  # What a decision reads, as calls that can be traced.
  def lock(id, fun), do: Mjolnir.Deploy.VmLock.transact(id, fun)
  def address(state), do: state.net_config && state.net_config.guest_ip
  def serves(_ip), do: true
  def veto(_ip), do: true
  def generation(_id), do: {:ok, %{count: 3, epoch: :epoch}}
  def now, do: System.monotonic_time(:millisecond)
end

defmodule Mjolnir.Deploy.StopTest.Handler do
  @moduledoc false
  # A log handler that answers late, and only for the line of a decision.
  def log(%{msg: msg, level: level}, %{config: %{test: test}}) do
    line =
      case msg do
        {:string, text} -> IO.chardata_to_string(text)
        other -> inspect(other)
      end

    if line =~ "previous VM" do
      send(test, {:writing, self()})

      receive do
        :release -> send(test, {:written, level, line})
      end
    end
  end
end

defmodule Mjolnir.Deploy.StopTest do
  @moduledoc """
  One decision about a previous VM (`add-serialised-vm-stop`, D3 to D5 and D7),
  against processes that stand in for the VM: tasks TB1, TB2, TB4, the lines of TB3
  and TB6 that need no deploy, and TB10 by the seam. V1 to V6 and the M's are the
  conditions of design D8.
  """

  use ExUnit.Case, async: false

  alias Mjolnir.API.Adopt
  alias Mjolnir.Deploy.Registry
  alias Mjolnir.Deploy.Stop
  alias Mjolnir.Deploy.StopTest.Handler
  alias Mjolnir.Deploy.StopTest.Reads
  alias Mjolnir.Deploy.VmLock
  alias Mjolnir.Gateway.BaseFile
  alias Mjolnir.Test.LockWait
  alias Mjolnir.Test.StandInVm

  @settings [
    :stop_decide_ms,
    :stop_evidence_ms,
    :stop_accept_ms,
    :vm_stop_timeout_ms,
    :stop_cleanup_ms
  ]
  @ip "10.0.0.1"
  @epoch :epoch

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

    a = Mjolnir.VmId.generate()
    %{a: a, vm: vm!(a)}
  end

  # ── Helpers ────────────────────────────────────────────────────────────────

  defp set(settings), do: for({key, ms} <- settings, do: Application.put_env(:mjolnir, key, ms))

  # A stand-in that tells of every state read and every request.
  defp vm!(id, opts \\ []) do
    test = self()

    defaults = [
      on_state: fn -> send(test, {:state_read, id}) end,
      on_stop_by: fn expiry -> send(test, {:request, id, expiry}) end
    ]

    {:ok, pid} = StandInVm.start(id, @ip, Keyword.merge(defaults, opts))
    if opts[:owned] != false, do: on_exit(fn -> Process.exit(pid, :kill) end)
    pid
  end

  defp input(ctx, changes) do
    Map.merge(
      %{
        vm_id: ctx.a,
        address: &Reads.address/1,
        body: body([]),
        serves: &Reads.serves/1,
        veto: &Reads.veto/1,
        generation: &Reads.generation/1,
        displaced: %{count: 3, epoch: @epoch},
        note: BaseFile.activity()
      },
      Map.new(changes)
    )
  end

  defp decide(ctx, changes \\ []), do: Stop.previous(input(ctx, changes))

  # The deploy as a process of its own, with messages that are not of the decision.
  defp deploy(ctx, changes \\ []) do
    test = self()
    input = input(ctx, changes)

    pid =
      spawn(fn ->
        other = make_ref()

        foreign = [
          {:DOWN, other, :process, test, :normal},
          {other, :clock, :wake_up},
          {other, test, {:announced, 1}},
          {other, test, {:report, :stopped}}
        ]

        for message <- foreign, do: send(self(), message)
        send(test, {:result, Stop.previous(input), left() -- foreign, foreign -- left()})
      end)

    on_exit(fn -> Process.exit(pid, :kill) end)
    pid
  end

  defp left, do: self() |> Process.info(:messages) |> elem(1)

  defp result(timeout \\ 1_000) do
    assert_receive {:result, result, left, taken}, timeout
    # Nothing of the decision stays with the deploy, and nothing else is taken.
    assert {left, taken} == {[], []}
    result
  end

  # An edit of the base file that is held inside its pass.
  defp edit do
    test = self()

    {pid, mon} =
      spawn_monitor(fn ->
        BaseFile.transact(fn ->
          send(test, {:editing, self()})
          receive(do: (:go -> :ok))
        end)
      end)

    on_exit(fn -> Process.exit(pid, :kill) end)
    assert_receive {:editing, ^pid}
    {pid, mon}
  end

  # What the function given to the lock knows: the worker's input, the reference of
  # the decision and the deploy.
  defp insides(fun) do
    {:env, [d]} = :erlang.fun_info(fun, :env)
    {:env, env} = :erlang.fun_info(d.tell, :env)
    %{d: d, ref: Enum.find(env, &is_reference/1), deploy: Enum.find(env, &is_pid/1)}
  end

  # The worker stops at a step, says so, and goes on when it is told to.
  defp gate(step) do
    test = self()

    fn
      ^step ->
        send(test, {:at, step, self()})

        receive do
          {:go, ^step} -> :ok
        end

      _ ->
        :ok
    end
  end

  defp at(step) do
    assert_receive {:at, ^step, worker}, 1_000
    worker
  end

  defp go(worker, step), do: send(worker, {:go, step})

  # A clock that stands still at the time it is set to.
  defp clock(ms \\ Reads.now()) do
    cell = :atomics.new(1, [])
    :atomics.put(cell, 1, ms)
    cell
  end

  defp read(cell), do: fn -> :atomics.get(cell, 1) end
  defp advance(cell, ms), do: :atomics.add(cell, 1, ms)

  defp requests(id) do
    receive do
      {:request, ^id, expiry} -> [expiry | requests(id)]
    after
      0 -> []
    end
  end

  defp kept!(ctx, word, changes \\ []) do
    assert decide(ctx, changes) == {:kept, word}
    runs_untouched!(ctx)
  end

  defp runs_untouched!(ctx) do
    assert Process.alive?(ctx.vm)
    assert requests(ctx.a) == []
  end

  defp lock_free?(id) do
    Task.await(
      Task.async(fn ->
        key = {Mjolnir.VmId.storage_id(id), self()}
        got = :global.set_lock(key, [node()], 0)
        if got, do: :global.del_lock(key, [node()])
        got
      end)
    )
  end

  defp eventually(fun, ms \\ 2_000) do
    cond do
      fun.() ->
        :ok

      ms <= 0 ->
        flunk("it did not happen")

      true ->
        Process.sleep(5)
        eventually(fun, ms - 5)
    end
  end

  defp queued?(pid, match) do
    case Process.info(pid, :messages) do
      {:messages, messages} -> Enum.any?(messages, match)
      nil -> false
    end
  end

  # What a worker has announced to its deploy.
  defp announced(deploy, worker) do
    {:messages, messages} = Process.info(deploy, :messages)
    for {_, ^worker, {:announced, expiry}} <- messages, do: expiry
  end

  defp request_queued(vm),
    do: eventually(fn -> queued?(vm, &match?({:"$gen_call", _, {:stop_by, _}}, &1)) end)

  # A request that lies in the mailbox of A and that A would still accept.
  defp live?(vm) do
    {:messages, messages} = Process.info(vm, :messages)
    expiries = for {:"$gen_call", _, {:stop_by, expiry}} <- messages, do: expiry
    match?([_], expiries) and Reads.now() < hd(expiries)
  end

  defp block(vm), do: send(vm, :block)
  defp release(vm), do: send(vm, :release)

  # Answers its state read and is then held, before it can take a request.
  defp busy!(ctx) do
    vm = ctx.vm
    test = self()
    a = ctx.a

    StandInVm.set(vm,
      on_state: fn ->
        send(test, {:state_read, a})
        block(self())
      end
    )

    vm
  end

  # Another process has the lock of the VM until it is told to go.
  defp hold_lock(id) do
    test = self()

    pid =
      spawn(fn ->
        VmLock.transact(id, fn ->
          send(test, :held)

          receive do
            :go -> :ok
          end
        end)
      end)

    on_exit(fn -> Process.exit(pid, :kill) end)
    assert_receive :held
    pid
  end

  defp down!(pid, reason) do
    mon = Process.monitor(pid)
    assert_receive {:DOWN, ^mon, :process, ^pid, ^reason}, 1_000
  end

  # The registry of the VM processes, gone or gone and back.
  defp vm_registry_down do
    :ok = Supervisor.terminate_child(Mjolnir.Supervisor, Mjolnir.VMRegistry)
  end

  defp vm_registry_restart do
    vm_registry_down()
    {:ok, _} = vm_registry_up()
  end

  defp vm_registry_up, do: Supervisor.restart_child(Mjolnir.Supervisor, Mjolnir.VMRegistry)

  defp body(hosts), do: %{"version" => 1, "hosts" => hosts}

  defp route(fqdn, backend, tcp) do
    host = %{"fqdn" => fqdn, "kind" => "route", "source" => "x.toml", "backend" => backend}
    if tcp, do: Map.put(host, "tcp", tcp), else: host
  end

  # ── The reads, by tracing the functions that make them ─────────────────────

  @reads [
    {Reads, :lock, 2, :lock},
    {Mjolnir.VM, :registered_process, 1, :process},
    {GenServer, :call, 3, :state},
    {Reads, :address, 1, :address},
    {Reads, :serves, 1, :check},
    {Reads, :veto, 1, :veto},
    {BaseFile, :activity, 0, :base},
    {Reads, :generation, 1, :count},
    {Reads, :now, 0, :clock},
    {:gen_server, :send_request, 2, :request}
  ]
  @order [
    :lock,
    :process,
    :state,
    :process,
    :address,
    :check,
    :clock,
    :veto,
    :base,
    :count,
    :process,
    :clock,
    :request
  ]

  # The result, and the reads of the worker up to its request.
  defp traced(ctx, changes \\ []) do
    input = input(ctx, [lock: &Reads.lock/2, now: &Reads.now/0] ++ changes)
    for {m, _, _, _} <- @reads, do: Code.ensure_loaded!(m)
    for {m, f, a, _} <- @reads, do: :erlang.trace_pattern({m, f, a}, true, [])
    :erlang.trace(:new_processes, true, [:call])
    result = Stop.previous(input)
    :erlang.trace(:new_processes, false, [:call])
    for {m, f, a, _} <- @reads, do: :erlang.trace_pattern({m, f, a}, false, [])
    ref = :erlang.trace_delivered(:all)
    assert_receive {:trace_delivered, :all, ^ref}
    {result, trace() |> until_request()}
  end

  defp trace do
    receive do
      {:trace, _, :call, {m, f, args}} ->
        arity = length(args)
        {_, _, _, name} = Enum.find(@reads, &match?({^m, ^f, ^arity, _}, &1))
        [name | trace()]
    after
      0 -> []
    end
  end

  defp until_request(reads) do
    {before, rest} = Enum.split_while(reads, &(&1 != :request))
    # One request at most.
    assert Enum.count(rest, &(&1 == :request)) <= 1
    before ++ Enum.take(rest, 1)
  end

  # The reads up to the nth of `name`.
  defp up_to(name, nth \\ 1) do
    index =
      @order |> Enum.with_index() |> Enum.filter(&(elem(&1, 0) == name)) |> Enum.at(nth - 1)

    Enum.take(@order, elem(index, 1) + 1)
  end

  describe "TB1: the order, and each condition alone" do
    test "a clean stop reads in the order of D3 and sends one request", ctx do
      mon = Process.monitor(ctx.vm)
      assert traced(ctx) == {:stopped, @order}
      assert_receive {:DOWN, ^mon, :process, _, :normal}
      assert [_] = requests(ctx.a)
      eventually(fn -> lock_free?(ctx.a) end)
    end

    test "step 2: no registered process", ctx do
      GenServer.call(ctx.vm, :unregister)
      assert traced(ctx) == {{:kept, "process"}, up_to(:process)}
      runs_untouched!(ctx)
    end

    test "step 2, V5: a state read that times out", ctx do
      set(vm_stop_timeout_ms: 40)
      block(ctx.vm)
      assert traced(ctx) == {{:kept, "state"}, up_to(:state)}
      release(ctx.vm)
      # Neither asked again nor stopped by its id.
      assert %{state: :running} = GenServer.call(ctx.vm, :get_state)
      runs_untouched!(ctx)
    end

    test "step 2: a VM that ends in its state read", ctx do
      StandInVm.set(ctx.vm, on_state: fn -> exit(:gone) end)
      assert traced(ctx) == {{:kept, "state"}, up_to(:state)}
      assert requests(ctx.a) == []
    end

    test "step 2, V3: replaced during the state read, and nothing more is read", ctx do
      %{vm: vm, a: a} = ctx
      id = a

      StandInVm.set(vm,
        on_state: fn ->
          Elixir.Registry.unregister(Mjolnir.VMRegistry, id)
          vm!(id, owned: false)
        end
      )

      on_exit(fn ->
        if pid = Mjolnir.VM.registered_process(id), do: Process.exit(pid, :kill)
      end)

      assert traced(ctx) == {{:kept, "process"}, up_to(:process, 2)}
      runs_untouched!(ctx)
    end

    test "step 2, V2: a state that is not running", ctx do
      for state <- [:booting, :stopping, nil] do
        StandInVm.set(ctx.vm, state: state)
        assert traced(ctx) == {{:kept, "state"}, up_to(:process, 2)}
      end

      runs_untouched!(ctx)
    end

    test "step 2: an address that is none", ctx do
      StandInVm.set(ctx.vm, ip: nil)
      assert traced(ctx) == {{:kept, "state"}, up_to(:address)}
      runs_untouched!(ctx)
    end

    test "step 3: the body of the check, given to the worker directly", ctx do
      test = self()

      fails = fn ip ->
        send(test, {:checked, ip})
        false
      end

      rows = %{
        "untyped" => [route("j.example.com", "#{@ip}:9", nil)],
        "points" => [route("j.example.com", "x", %{"ip" => @ip, "port" => 9})],
        "served" => [route("j.example.com", "x", %{"ip" => "10.0.0.9", "port" => 9})]
      }

      for {word, hosts} <- rows do
        {result, reads} = traced(ctx, serves: fails, body: body(hosts))
        assert {word, result} == {word, {:kept, word}}
        assert reads == up_to(:address)
        # It is asked about A.
        assert_received {:checked, @ip}
      end

      kept!(ctx, "points", serves: fails, body: %{"hosts" => :unreadable})
      # A body with a route to A does not matter when the check passes.
      kept!(ctx, "served", serves: fn _ -> :yes end)
    end

    test "step 4: a veto that does not pass, by anything but true", ctx do
      test = self()

      for answer <- [false, nil, :yes] do
        veto = fn ip ->
          send(test, {:vetoed, ip})
          answer
        end

        assert {{:kept, "veto"}, reads} = traced(ctx, veto: veto)
        assert reads == up_to(:clock)
        assert_received {:vetoed, @ip}
      end

      runs_untouched!(ctx)
    end

    test "step 5, M9: the base file", ctx do
      {ref, n, n} = BaseFile.activity()
      other = :atomics.new(2, [])
      on_exit(fn -> :persistent_term.put({BaseFile, :activity}, ref) end)

      # An edit between the two samples, which leaves both at rest.
      edits = fn _ -> BaseFile.transact(fn -> true end) end
      assert traced(ctx, veto: edits) |> elem(0) == {:kept, "base"}

      # One that begins after the note and is in flight at step 5: only `began` moved.
      note = BaseFile.activity()
      assert {^ref, idle, idle} = note
      {holder, down} = edit()
      assert BaseFile.activity() == {ref, idle + 1, idle}
      kept!(ctx, "base", note: note)
      send(holder, :go)
      assert_receive {:DOWN, ^down, :process, _, :normal}

      # A sample that cannot be, and other counters with the same numbers.
      assert traced(ctx, note: :unknown) == {{:kept, "base"}, up_to(:base)}
      {^ref, now, now} = BaseFile.activity()
      assert now == n + 2
      :atomics.put(other, 1, now)
      :atomics.put(other, 2, now)
      kept!(ctx, "base", note: {other, now, now})

      # Busy at the note, and the same busy numbers now.
      :persistent_term.put({BaseFile, :activity}, other)
      :atomics.add(other, 1, 1)
      busy = BaseFile.activity()
      assert {^other, began, finished} = busy
      assert began != finished
      kept!(ctx, "base", note: busy)

      # No count: no sample at either end.
      :persistent_term.erase({BaseFile, :activity})
      kept!(ctx, "base", note: BaseFile.activity())
    end

    # Steer 44. Wrong: its pass is not counted, and both samples are the new idle one.
    test "step 5: an edit from before the start of the application, still in flight", ctx do
      {ref, _, _} = BaseFile.activity()
      on_exit(fn -> :persistent_term.put({BaseFile, :activity}, ref) end)
      :persistent_term.erase({BaseFile, :activity})
      {holder, _} = edit()
      assert {:error, {:already_started, _}} = Mjolnir.Application.start(:normal, [])
      kept!(ctx, "base", note: BaseFile.activity())
      assert Process.alive?(holder)
    end

    test "step 6, M8: the count, the epoch, and a read that fails", ctx do
      fails = [
        {"count", fn _ -> {:ok, %{count: 4, epoch: @epoch}} end},
        {"count", fn _ -> {:ok, %{count: 3, epoch: :other}} end},
        {"count", fn _ -> {:error, :timeout} end},
        {"count", fn _ -> raise "no" end},
        {"count", fn _ -> exit(:timeout) end},
        {"count", fn _ -> throw(:no) end},
        {"registry", fn _ -> {:error, :incomplete_load} end}
      ]

      for {word, read} <- fails do
        assert traced(ctx, generation: read) == {{:kept, word}, up_to(:base)}
      end

      # It is asked about A.
      test = self()
      a = ctx.a

      read = fn id ->
        send(test, {:count_of, id})
        :no
      end

      kept!(ctx, "count", generation: read)
      assert_received {:count_of, ^a}
    end

    test "step 7, V4: replaced during the conditions", ctx do
      gone = fn _ ->
        GenServer.call(ctx.vm, :unregister)
        {:ok, %{count: 3, epoch: @epoch}}
      end

      assert {{:kept, "process"}, reads} = traced(ctx, generation: gone)
      # The count by a function of its own, so without its name.
      assert reads == up_to(:process, 3) -- [:count]
      runs_untouched!(ctx)
    end

    test "step 7: the registry of the processes restarted, and A's process lives on", ctx do
      on_exit(&vm_registry_up/0)
      at = fn step -> if step == 7, do: vm_registry_restart() end
      kept!(ctx, "process", at: at)
    end

    test "V6: the registry of the processes is down, at the first lookup and at the last", ctx do
      on_exit(&vm_registry_up/0)
      kept!(ctx, "process", at: fn step -> if step == 7, do: vm_registry_down() end)
      kept!(ctx, "process")
    end

    test "step 8, M4: the decide limit and the evidence window, to the millisecond", ctx do
      set(stop_decide_ms: 1_000, stop_evidence_ms: 300)

      late = fn {before_4, before_8} ->
        cell = clock()

        at = fn
          4 -> advance(cell, before_4)
          8 -> advance(cell, before_8)
          _ -> :ok
        end

        decide(ctx, now: read(cell), at: at)
      end

      assert late.({1_000, 0}) == {:kept, "deadline"}
      assert late.({900, 100}) == {:kept, "deadline"}
      assert late.({0, 300}) == {:kept, "stale"}
      assert late.({0, 299 + 1_000}) == {:kept, "deadline"}
      runs_untouched!(ctx)
      # The VM takes the request in time, whatever the clock here says.
      StandInVm.set(ctx.vm, now: fn -> -1_000_000_000_000_000 end)
      assert late.({700, 299}) == :stopped
    end

    test "M4: the clock of step 8 is read after the count", ctx do
      set(stop_decide_ms: 1_000)
      cell = clock()

      slow = fn _ ->
        advance(cell, 1_000)
        {:ok, %{count: 3, epoch: @epoch}}
      end

      kept!(ctx, "deadline", now: read(cell), generation: slow)
    end

    test "each seam is before its step, and all of them", ctx do
      test = self()
      note = &send(test, {:step, &1})

      veto = fn _ ->
        note.(:veto)
        true
      end

      count = fn id ->
        note.(:count)
        Reads.generation(id)
      end

      assert decide(ctx, at: note, veto: veto, generation: count) == :stopped

      steps = for {:step, step} <- left(), do: step
      assert steps == [4, :veto, 5, 6, :count, 7, 8, 9, :announced]
    end
  end

  describe "TB1: the lock and the process" do
    test "M1, M2: A is not read before its lock is held", ctx do
      a = ctx.a
      test = self()
      holder = hold_lock(a)

      lock = fn id, fun ->
        send(test, {:locks, self()})
        receive(do: (:lock -> VmLock.transact(id, fun)))
      end

      deploy(ctx, lock: lock)
      assert_receive {:locks, worker}
      LockWait.refused_to!(a, worker, fn -> send(worker, :lock) end)
      refute_received {:state_read, ^a}
      send(holder, :go)
      assert result(10_000) == :stopped
      assert_received {:state_read, ^a}
    end

    test "M1: the lock is held from the state read to the end of A", ctx do
      %{a: a, vm: vm} = ctx
      held = fn -> refute lock_free?(a) end
      StandInVm.set(vm, on_state: held, on_stop_by: fn _ -> held.() end, on_terminate: held)
      mon = Process.monitor(vm)
      assert decide(ctx, veto: fn _ -> held.() == false end) == :stopped
      assert_received {:DOWN, ^mon, :process, _, :normal}
    end

    test "M3: the request goes to the process that was read", ctx do
      %{a: a, vm: vm} = ctx
      deploy(ctx, at: gate(9))
      worker = at(9)
      GenServer.call(vm, :unregister)
      test = self()
      second = vm!(a, on_stop_by: fn _ -> send(test, :second) end)
      go(worker, 9)
      assert result() == :stopped
      assert [_] = requests(a)
      refute_received :second
      assert Process.alive?(second)
    end

    test "V1: the state is read from the process that was resolved", ctx do
      %{a: a, vm: vm} = ctx
      # The first read answers for a VM that is registered no more, and a second
      # one by the id would find another.
      deploy(ctx, at: gate(4))
      worker = at(4)
      assert_received {:state_read, ^a}
      go(worker, 4)
      assert result() == :stopped
      refute_received {:state_read, ^a}
      refute Process.alive?(vm)
    end

    test "V10: an id in its old spelling finds the VM under the canonical one", ctx do
      legacy = "0f8fad5b-d9cb-469f-a165-70867728950e"
      vm = vm!(Mjolnir.VmId.storage_id(legacy))
      assert decide(%{ctx | a: legacy, vm: vm}) == :stopped
      refute Process.alive?(vm)
    end
  end

  describe "TB2: a request that waits in the mailbox" do
    test "released before the expiry: accepted, stopped once", ctx do
      vm = busy!(ctx)
      mon = Process.monitor(vm)
      deploy(ctx)
      request_queued(vm)
      release(vm)
      assert result() == :stopped
      assert_receive {:DOWN, ^mon, :process, _, :normal}
      assert [_] = requests(ctx.a)
    end

    test "released after the expiry and before the wait ends: refused, and it runs on", ctx do
      vm = busy!(ctx)
      cell = clock()
      StandInVm.set(vm, now: read(cell))
      deploy(ctx, now: read(cell))
      request_queued(vm)
      advance(cell, 2_001)
      release(vm)
      assert result() == {:kept, "expired"}
      assert [_] = requests(ctx.a)
      assert Mjolnir.VM.registered_process(ctx.a) == vm
    end

    test "V5: released only after the wait: no answer, then refused, one request in all", ctx do
      set(stop_accept_ms: 50)
      vm = busy!(ctx)
      deploy(ctx)
      request_queued(vm)
      assert result(3_000) == {:unknown, "no_answer"}
      eventually(fn -> lock_free?(ctx.a) end)
      assert requests(ctx.a) == []
      release(vm)
      assert %{state: :running} = GenServer.call(vm, :get_state)
      assert [_] = requests(ctx.a)
      assert Mjolnir.VM.registered_process(ctx.a) == vm
    end

    test "accepted and slow to end: ending; the answer came first", ctx do
      set(vm_stop_timeout_ms: 80)
      # Another process that ends normally, with a monitor the worker can see.
      other = spawn(fn -> receive(do: (:go -> :ok)) end)
      test = self()

      at = fn
        :announced -> Process.monitor(other)
        _ -> :ok
      end

      held = fn ->
        send(test, :ending)
        send(other, :go)
        receive(do: (:release -> :ok))
      end

      StandInVm.set(ctx.vm, on_terminate: held)
      deploy(ctx, at: at)
      assert_receive :ending
      assert result() == {:unknown, "ending"}
      refute Process.alive?(other)
      mon = Process.monitor(ctx.vm)
      release(ctx.vm)
      assert_receive {:DOWN, ^mon, :process, _, :normal}, 1_000
    end

    test "accepted and killed before its end: abnormal, before the expiry", ctx do
      vm = ctx.vm
      StandInVm.set(vm, on_terminate: fn -> Process.exit(self(), :kill) end)
      assert decide(ctx) == {:unknown, "abnormal"}
      assert [expiry] = requests(ctx.a)
      assert Reads.now() < expiry
    end

    test "ended without an answer, normally or not: gone, before the expiry" do
      for reason <- [:normal, :boom] do
        a = Mjolnir.VmId.generate()
        vm = vm!(a, on_stop_by: fn _ -> exit(reason) end)
        started = Reads.now()
        assert decide(%{a: a, vm: vm}) == {:unknown, "gone"}
        assert Reads.now() - started < 1_000
      end
    end

    # Wrong: the wait given up without a look at what has come.
    test "an answer that is there when the clock is past the wait counts", ctx do
      mon = make_ref()
      vm = ctx.vm

      now = fn ->
        # The worker's reading after its request: A has answered and ended by then.
        if Process.get(mon), do: eventually(fn -> not Process.alive?(vm) end)
        Reads.now() + if(Process.get(mon), do: 60_000, else: 0)
      end

      at = fn step -> if step == :announced, do: Process.put(mon, true) end
      assert decide(ctx, now: now, at: at) == :stopped
    end

    test "gone between the last lookup and the request: gone", ctx do
      at = fn step -> if step == :announced, do: Process.exit(ctx.vm, :kill) end
      assert decide(ctx, at: at) == {:unknown, "gone"}
      assert requests(ctx.a) == []
    end

    test "not running, and past the expiry: expired; not running alone: not_running", ctx do
      cell = clock()
      StandInVm.set(ctx.vm, now: read(cell))

      stops_running = fn late ->
        fn step ->
          if step == 9, do: StandInVm.set(ctx.vm, state: :stopping)
          if step == :announced, do: advance(cell, late)
        end
      end

      assert decide(ctx, now: read(cell), at: stops_running.(2_001)) == {:kept, "expired"}
      StandInVm.set(ctx.vm, state: :running)
      assert decide(ctx, now: read(cell), at: stops_running.(2_000)) == {:kept, "not_running"}
      assert [_, _] = requests(ctx.a)
      assert Process.alive?(ctx.vm)
    end
  end

  # An adoption of A by app `y`, as the API makes it, on a registry of its own.
  defp adoption(ctx) do
    dir = Path.join(System.tmp_dir!(), "stop-#{Mjolnir.VmId.generate()}")
    on_exit(fn -> File.rm_rf(dir) end)
    name = :"stop_#{System.unique_integer([:positive])}"
    start_supervised!(%{id: name, start: {Registry, :start_link, [[name: name, dir: dir]]}})
    test = self()

    ops = %{
      registry_get: &Registry.get(name, &1),
      registry_put: &Registry.put(name, &1, &2),
      vm_get: fn id ->
        n = Process.get(:reads, 0) + 1
        Process.put(:reads, n)
        send(test, {:adoption_asks, n})
        answer = Mjolnir.VM.get(id)
        send(test, {:adoption_read, n, elem(answer, 0)})
        answer
      end,
      reconcile: fn -> :ok end
    }

    # It has asked for A's lock and was refused.
    LockWait.refused!(ctx.a, fn ->
      send(test, {:adopted, Adopt.adopt("y", ctx.a, 3000, release_snapshot: "s", ops: ops)})
    end)

    # Its first read, before the lock, was answered; the second has not begun.
    assert_received {:adoption_read, 1, :ok}
    refute_received {:adoption_asks, 2}
    fn -> for(%{service_vm_id: id} <- Registry.list(name), do: id) end
  end

  # The decision up to a request in the mailbox of a VM that is held, with an
  # adoption that has read the VM once and waits for the lock.
  defp adopted_while_live(ctx, changes) do
    vm = busy!(ctx)
    pid = deploy(ctx, [at: gate(4)] ++ changes)
    worker = at(4)
    # A has answered the decision's read and is held. Let it answer the adoption's
    # first read, and hold it again before the request.
    release(vm)
    named = adoption(ctx)
    block(vm)
    go(worker, 4)
    request_queued(vm)
    {pid, worker, named}
  end

  describe "TB3: an adoption while the request can be accepted" do
    # Wrong: the lock freed at the time-out of the call, or by a lost deploy.
    test "M15: it waits, and fails once A has accepted", ctx do
      set(stop_accept_ms: 4_000, vm_stop_timeout_ms: 300)
      {_, _, named} = adopted_while_live(ctx, [])
      # Past the time-out of a call that would be given `:vm_stop_timeout_ms`.
      Process.sleep(700)
      refute lock_free?(ctx.a)
      refute_received {:adoption_asks, 2}
      assert named.() == []
      # All of that while A could still accept.
      assert live?(ctx.vm)
      release(ctx.vm)
      assert result() == :stopped
      assert_receive {:adoption_read, 2, :error}, 12_000
      assert_receive {:adopted, {:error, :vm_not_found}}
      assert named.() == []
    end

    test "M16: the same with the deploy lost", ctx do
      set(stop_accept_ms: 4_000)
      {pid, worker, named} = adopted_while_live(ctx, [])
      Process.exit(pid, :kill)
      Process.sleep(500)
      assert Process.alive?(worker)
      refute lock_free?(ctx.a)
      refute_received {:adoption_asks, 2}
      assert live?(ctx.vm)
      mon = Process.monitor(ctx.vm)
      release(ctx.vm)
      assert_receive {:DOWN, ^mon, :process, _, :normal}
      assert_receive {:adoption_read, 2, :error}, 12_000
      assert_receive {:adopted, {:error, :vm_not_found}}
      assert named.() == []
    end

    test "after the expiry the adoption gets the lock, and A refuses and is named", ctx do
      set(stop_accept_ms: 50)
      {_, _, named} = adopted_while_live(ctx, [])
      assert result(3_000) == {:unknown, "no_answer"}
      release(ctx.vm)
      assert_receive {:adoption_read, 2, :ok}, 12_000
      assert_receive {:adopted, {:ok, _}}
      assert named.() == [ctx.a]
      assert [_] = requests(ctx.a)
      assert Process.alive?(ctx.vm)
    end
  end

  # A clock behind the node's at the start, so that the end is `ms` from now.
  defp ending_in(ms) do
    set(stop_decide_ms: 0, stop_accept_ms: 0, vm_stop_timeout_ms: 0)
    start = Reads.now() - 2_000 + ms
    first = :atomics.new(1, [])
    fn -> if :atomics.add_get(first, 1, 1) == 1, do: start, else: Reads.now() end
  end

  # A worker that waits for a lock it never gets, and says who it is.
  defp waiting_lock(opts \\ []) do
    test = self()

    fn _id, _fun ->
      if opts[:deaf], do: Process.flag(:trap_exit, true)
      {:links, [keeper]} = Process.info(self(), :links)
      send(test, {:waits, self(), keeper})
      Process.sleep(:infinity)
    end
  end

  defp waits do
    assert_receive {:waits, worker, keeper}
    {worker, keeper}
  end

  describe "TB4: the deadline" do
    test "another process has the lock past the end: kept, deadline", ctx do
      hold_lock(ctx.a)
      set(stop_cleanup_ms: 5_000)
      started = Reads.now()
      deploy(ctx, now: ending_in(300))
      assert result(3_000) == {:kept, "deadline"}
      assert (Reads.now() - started) in 295..2_000
      runs_untouched!(ctx)
      refute_received {:state_read, _}
    end

    test "the same, and the wake-up is handled before the keeper has run: unproven", ctx do
      set(stop_cleanup_ms: 0)
      deploy(ctx, now: ending_in(300), lock: waiting_lock())
      {worker, keeper} = waits()
      :erlang.suspend_process(keeper)
      assert result(3_000) == {:unknown, "unproven"}
      eventually(fn -> not Process.alive?(worker) end)
      runs_untouched!(ctx)
    end

    test "a gate before step 8 past the limit, with old evidence as well: deadline", ctx do
      cell = clock()
      deploy(ctx, now: read(cell), at: gate(8))
      worker = at(8)
      advance(cell, 15_000)
      go(worker, 8)
      assert result() == {:kept, "deadline"}
      runs_untouched!(ctx)
    end

    test "evidence older than the window by a slow count: stale", ctx do
      cell = clock()
      deploy(ctx, now: read(cell), at: gate(6))
      worker = at(6)
      advance(cell, 3_000)
      go(worker, 6)
      assert result() == {:kept, "stale"}
      runs_untouched!(ctx)
    end

    test "a veto or a count that answers late: its own word if it fails, else deadline", ctx do
      cell = clock()

      late = fn answer ->
        fn _ ->
          advance(cell, 15_000)
          answer
        end
      end

      kept!(ctx, "veto", now: read(cell), veto: late.(false))
      kept!(ctx, "deadline", now: read(cell), veto: late.(true))
      kept!(ctx, "count", now: read(cell), generation: late.({:error, :timeout}))
      count = {:ok, %{count: 3, epoch: @epoch}}
      kept!(ctx, "deadline", now: read(cell), generation: late.(count))
    end

    # Wrong: an expiry computed at the send, or from the time of the evidence.
    test "held after the clock was read, past the expiry: refused", ctx do
      cell = clock()
      StandInVm.set(ctx.vm, now: read(cell))
      gate = gate(9)

      deploy(ctx,
        now: read(cell),
        at: fn step ->
          if step == 6, do: advance(cell, 700)
          gate.(step)
        end
      )

      worker = at(9)
      t_c = read(cell).()
      advance(cell, 2_500)
      go(worker, 9)
      assert result() == {:kept, "expired"}
      assert requests(ctx.a) == [t_c + 2_000]
      assert Process.alive?(ctx.vm)
    end

    test "held from before the decide limit to after it, inside the expiry: accepted", ctx do
      cell = clock()
      StandInVm.set(ctx.vm, now: read(cell))
      at4 = fn step -> if step == 4, do: advance(cell, 14_999) end
      gate = gate(9)

      deploy(ctx,
        now: read(cell),
        at: fn step ->
          at4.(step)
          gate.(step)
        end
      )

      worker = at(9)
      advance(cell, 2_000)
      go(worker, 9)
      assert result() == :stopped
    end
  end

  describe "TB4: the end of the worker" do
    test "killed before it announced: kept, died, at once", ctx do
      deploy(ctx, at: gate(5))
      Process.exit(at(5), :kill)
      assert result() == {:kept, "died"}
      runs_untouched!(ctx)
    end

    # Wrong: a DOWN after an announcement called kept; the request before the
    # announcement, on either side of the gate.
    test "M14: killed after it announced and before it sent: unknown, died, at once", ctx do
      pid = deploy(ctx, at: gate(:announced))
      worker = at(:announced)
      assert [_] = announced(pid, worker)
      Process.exit(worker, :kill)
      assert result() == {:unknown, "died"}
      runs_untouched!(ctx)
      assert Process.info(ctx.vm, :messages) == {:messages, []}
    end

    test "what is announced is the expiry of the one request", ctx do
      pid = deploy(ctx, at: gate(:announced))
      worker = at(:announced)
      assert [expiry] = announced(pid, worker)
      assert requests(ctx.a) == []
      go(worker, :announced)
      assert result() == :stopped
      assert requests(ctx.a) == [expiry]
    end

    test "killed with the request in A's mailbox: unknown, and A decides by the expiry", ctx do
      for {late, ends} <- [{0, true}, {2_001, false}] do
        a = Mjolnir.VmId.generate()
        cell = clock()
        vm = vm!(a, now: read(cell))
        ctx = %{ctx | a: a, vm: vm}
        busy!(ctx)
        test = self()

        lock = fn id, fun ->
          send(test, {:worker, self()})
          VmLock.transact(id, fun)
        end

        deploy(ctx, now: read(cell), lock: lock)
        assert_receive {:worker, worker}
        request_queued(vm)
        mon = Process.monitor(vm)
        Process.exit(worker, :kill)
        assert result() == {:unknown, "died"}
        advance(cell, late)
        release(vm)

        if ends do
          assert_receive {:DOWN, ^mon, :process, _, :normal}
        else
          assert %{state: :running} = GenServer.call(vm, :get_state)
        end

        assert [_] = requests(a)
      end
    end

    test "the word is by the deploy's clock at the DOWN, at the end and before it", ctx do
      for {ms, word} <- [{28_999, "died"}, {29_000, "deadline"}] do
        cell = clock()

        ends = fn _, _ ->
          advance(cell, ms)
          exit(:kill)
        end

        kept!(ctx, word, now: read(cell), lock: ends)
      end
    end

    test "a worker that reports and ends at once: the report, also in one look", ctx do
      assert decide(ctx, veto: fn _ -> false end) == {:kept, "veto"}

      # Both are there before the deploy runs again.
      cell = clock()
      pid = deploy(ctx, now: read(cell), at: gate(9))
      worker = at(9)
      :erlang.suspend_process(pid)
      mon = Process.monitor(worker)
      go(worker, 9)
      assert_receive {:DOWN, ^mon, :process, _, :normal}
      eventually(fn -> queued?(pid, &match?({:DOWN, _, :process, ^worker, _}, &1)) end)
      :erlang.resume_process(pid)
      assert result() == :stopped
    end

    # The seam `:lock` runs in the worker, so that what it sends is from the worker.
    test "M14: what is no valid report changes nothing", ctx do
      others = [
        {:stopped, "stopped"},
        {:stopped, nil},
        {:kept, "died"},
        {:kept, "route"},
        {:kept, "no_answer"},
        {:kept, nil},
        {:unknown, "unproven"},
        {:unknown, "expired"},
        {:other, "veto"},
        {:other, "gone"},
        {:kept, "veto", 1},
        {:kept},
        :kept,
        nil
      ]

      for other <- others do
        lie = fn _, fun ->
          insides(fun).d.tell.({:report, other})
        end

        assert {other, decide(ctx, lock: lie)} == {other, {:kept, "died"}}
      end

      runs_untouched!(ctx)
    end

    test "M14: only a report of this decision and of its worker, and only the first", ctx do
      test = self()

      lock = fn id, fun ->
        %{d: d, ref: ref, deploy: deploy} = insides(fun)
        # Of another decision, and of another process.
        send(deploy, {make_ref(), self(), {:report, :stopped}})
        send(deploy, {ref, test, {:report, :stopped}})
        d.tell.(:report)
        VmLock.transact(id, fun)
        d.tell.({:report, :stopped})
      end

      me = self()

      spawn(fn ->
        send(me, {:was, Stop.previous(input(ctx, lock: lock, veto: fn _ -> false end))})
      end)

      assert_receive {:was, {:kept, "veto"}}
      runs_untouched!(ctx)
    end

    # Each differs from an announcement of this worker in one thing.
    test "an announcement of another process or decision, or no announcement, is none", ctx do
      test = self()

      for other <- [
            fn ref, _ -> {ref, test, {:announced, 1}} end,
            fn _, worker -> {make_ref(), worker, {:announced, 1}} end,
            fn ref, worker -> {ref, worker, {:announces, 1}} end
          ] do
        lock = fn _, fun ->
          %{ref: ref, deploy: deploy} = insides(fun)
          send(deploy, other.(ref, self()))
        end

        assert previous(ctx, lock: lock) == {:kept, "died"}
      end

      runs_untouched!(ctx)
    end

    # The same of a report, before the wake-up and at the look: the worker sends it,
    # and neither reports nor ends.
    test "M14: a message that is a report but for one thing is none, at the look either", ctx do
      set(stop_decide_ms: 0, stop_accept_ms: 0, vm_stop_timeout_ms: 0, stop_cleanup_ms: 100)
      test = self()

      for {what, other} <- [
            decision: fn _, worker -> {make_ref(), worker, {:report, :stopped}} end,
            process: fn ref, _ -> {ref, test, {:report, :stopped}} end,
            tag: fn ref, worker -> {ref, worker, {:reports, :stopped}} end
          ] do
        lock = fn _, fun ->
          Process.flag(:trap_exit, true)
          %{ref: ref, deploy: deploy} = insides(fun)
          send(deploy, other.(ref, self()))
          Process.sleep(:infinity)
        end

        result = previous(ctx, now: read(clock(Reads.now() - 1_900)), lock: lock)
        assert {what, result} == {what, {:unknown, "unproven"}}
      end

      runs_untouched!(ctx)
    end

    test "a message that is the wake-up but for one thing ends no wait", ctx do
      for other <- [
            fn _ -> {make_ref(), :clock, :wake_up} end,
            fn ref -> {ref, :timer, :wake_up} end,
            fn ref -> {ref, :clock, :tick} end
          ] do
        a = Mjolnir.VmId.generate()
        ctx = %{ctx | a: a, vm: vm!(a)}

        lock = fn id, fun ->
          %{ref: ref, deploy: deploy} = insides(fun)
          send(deploy, other.(ref))
          VmLock.transact(id, fun)
        end

        assert previous(ctx, lock: lock, at: fn _ -> Process.sleep(5) end) == :stopped
      end
    end

    # In a process of its own, whose mailbox is not looked at afterwards.
    defp previous(ctx, changes) do
      input = input(ctx, changes)
      Task.await(Task.async(fn -> Stop.previous(input) end))
    end

    test "an answer the VM does not have: unknown", ctx do
      for answer <- [:ok, {:refused, :else}, {:refused, nil}, :expired], do: odd!(ctx, answer)
    end

    defp odd!(ctx, answer) do
      ExUnit.CaptureLog.capture_log(fn ->
        a = Mjolnir.VmId.generate()
        test = self()

        {:ok, vm} =
          Task.start(fn ->
            {:ok, _} = Elixir.Registry.register(Mjolnir.VMRegistry, a, nil)
            send(test, :up)
            state = %{state: :running, net_config: %{guest_ip: @ip}}
            receive(do: ({:"$gen_call", from, :get_state} -> GenServer.reply(from, state)))
            receive(do: ({:"$gen_call", from, {:stop_by, _}} -> GenServer.reply(from, answer)))
            Process.sleep(:infinity)
          end)

        assert_receive :up
        assert decide(%{ctx | a: a, vm: vm}) == {:unknown, "died"}
        Process.exit(vm, :kill)
      end)
    end

    test "the release of the lock stalls: the deploy has its result at once", ctx do
      test = self()

      stalls = fn id, fun ->
        VmLock.transact(id, fn ->
          fun.()
          send(test, {:stalls, self()})
          Process.sleep(:infinity)
        end)
      end

      deploy(ctx, lock: stalls)
      assert result() == :stopped
      assert_receive {:stalls, worker}
      assert Process.alive?(worker)
      refute lock_free?(ctx.a)
      Process.exit(worker, :kill)
    end
  end

  describe "TB4: the wake-up" do
    # Wrong: a receive that does not match it; the deploy's kill before it.
    test "a worker that neither reports nor ends: unproven, and it is killed then", ctx do
      set(stop_cleanup_ms: 200)
      deploy(ctx, now: ending_in(300), lock: waiting_lock(deaf: true))
      {worker, keeper} = waits()
      down!(keeper, :end_of_decision)
      Process.sleep(50)
      assert Process.alive?(worker)
      mon = Process.monitor(worker)
      assert result(2_000) == {:unknown, "unproven"}
      assert_receive {:DOWN, ^mon, :process, _, :killed}
    end

    # The deploy does not run from before the cutoff until its wake-up is queued.
    # Before OTP 29 that is the message of the real timer, and nothing else is sent.
    # Since OTP 29 a timer for a suspended process waits for its resumption, so there
    # the message is put into the queue here, and what follows is of the order of the
    # messages alone. The timer itself is that of "the timers and the waits" below, on
    # every release.
    @real_timer :erlang.system_info(:otp_release) |> List.to_integer() < 29
    defp suspended(ctx, changes) do
      set(stop_cleanup_ms: 100)
      test = self()
      inner = changes[:lock] || (&VmLock.transact/2)

      lock = fn id, fun ->
        send(test, {:reference, insides(fun).ref})
        inner.(id, fun)
      end

      pid = deploy(ctx, Keyword.put(changes, :lock, lock))
      assert_receive {:reference, ref}
      wake_up = {ref, :clock, :wake_up}

      {pid,
       fn cutoff ->
         Process.sleep(max(cutoff - Reads.now(), 0) + 20)
         unless @real_timer, do: send(pid, wake_up)
         eventually(fn -> queued?(pid, &(&1 == wake_up)) end)
       end}
    end

    defp resumed(pid) do
      started = Reads.now()
      :erlang.resume_process(pid)
      result = result()
      # Without a further wait.
      assert Reads.now() - started < 300
      result
    end

    # Wrong: a report found at the look not counted; a limit from a clock reading.
    test "a report that came after the wake-up and before the deploy ran counts", ctx do
      # The clock stands, so that the worker decides in time. It outlives the keeper.
      set(stop_decide_ms: 1, stop_accept_ms: 0, vm_stop_timeout_ms: 1_000)
      start = Reads.now() - 2_600
      cell = clock(start)
      StandInVm.set(ctx.vm, now: read(cell))

      deaf = fn id, fun ->
        Process.flag(:trap_exit, true)
        VmLock.transact(id, fun)
      end

      {pid, wake_up} = suspended(ctx, now: read(cell), lock: deaf, at: gate(9))
      worker = at(9)
      :erlang.suspend_process(pid)
      wake_up.(start + 1 + 3_000 + 100)
      go(worker, 9)
      report = &match?({_, ^worker, {:report, :stopped}}, &1)
      eventually(fn -> queued?(pid, report) end)
      assert resumed(pid) == :stopped
    end

    # Code review 1 point 3. Wrong: the kill only when nothing was found.
    test "a report found at the look, of a worker that hangs in the release: both", ctx do
      set(stop_decide_ms: 1, stop_accept_ms: 0, vm_stop_timeout_ms: 1_000)
      start = Reads.now() - 2_600
      cell = clock(start)
      StandInVm.set(ctx.vm, now: read(cell))
      test = self()

      hangs = fn id, fun ->
        Process.flag(:trap_exit, true)

        VmLock.transact(id, fn ->
          fun.()
          send(test, :reported)
          Process.sleep(:infinity)
        end)
      end

      {pid, wake_up} = suspended(ctx, now: read(cell), lock: hangs, at: gate(9))
      worker = at(9)
      :erlang.suspend_process(pid)
      wake_up.(start + 1 + 3_000 + 100)
      go(worker, 9)
      assert_receive :reported
      assert Process.alive?(worker)
      refute lock_free?(ctx.a)
      mon = Process.monitor(worker)
      assert resumed(pid) == :stopped
      assert_receive {:DOWN, ^mon, :process, _, :killed}
      eventually(fn -> lock_free?(ctx.a) end)
    end

    test "no report and the DOWN: kept or unknown by the announcement", ctx do
      for {step, kind, late, word} <- [
            {5, :kept, 0, "died"},
            {:announced, :unknown, 0, "died"},
            {5, :kept, 5_000, "deadline"},
            {:announced, :unknown, 5_000, "deadline"}
          ] do
        set(stop_decide_ms: 1, stop_accept_ms: 0, vm_stop_timeout_ms: 300)
        start = Reads.now() - 2_000
        cell = clock(start)
        {pid, wake_up} = suspended(ctx, now: read(cell), at: gate(step))
        worker = at(step)
        :erlang.suspend_process(pid)
        wake_up.(start + 1 + 2_300 + 100)
        refute Process.alive?(worker)
        advance(cell, late)
        assert resumed(pid) == {kind, word}
      end

      runs_untouched!(ctx)
    end

    test "the DOWN after the wake-up, before the deploy ran: found at the look", ctx do
      for {step, kind} <- [{5, :kept}, {:announced, :unknown}] do
        set(stop_decide_ms: 1, stop_accept_ms: 0, vm_stop_timeout_ms: 300)
        start = Reads.now() - 2_000
        cell = clock(start)

        deaf = fn id, fun ->
          Process.flag(:trap_exit, true)
          VmLock.transact(id, fun)
        end

        {pid, wake_up} = suspended(ctx, now: read(cell), lock: deaf, at: gate(step))
        worker = at(step)
        :erlang.suspend_process(pid)
        wake_up.(start + 1 + 2_300 + 100)
        Process.exit(worker, :kill)
        eventually(fn -> queued?(pid, &match?({:DOWN, _, :process, ^worker, _}, &1)) end)
        assert resumed(pid) == {kind, "died"}
      end

      runs_untouched!(ctx)
    end

    # The clock stands, so only a wake-up at an absolute time comes here in time.
    test "what is no valid report is none at the look either: unproven", ctx do
      set(stop_decide_ms: 0, stop_accept_ms: 0, vm_stop_timeout_ms: 0, stop_cleanup_ms: 100)

      lie = fn _, fun ->
        Process.flag(:trap_exit, true)
        insides(fun).d.tell.({:report, {:kept, "unproven"}})
        Process.sleep(:infinity)
      end

      deploy(ctx, now: read(clock(Reads.now() - 1_800)), lock: lie)
      assert result() == {:unknown, "unproven"}
    end

    # Wrong: a second, blocking look.
    test "neither a report nor the DOWN: unproven, and the worker is killed then", ctx do
      {pid, wake_up} = suspended(ctx, now: ending_in(200), lock: waiting_lock(deaf: true))
      {worker, _} = waits()
      :erlang.suspend_process(pid)
      wake_up.(Reads.now() + 300)
      assert Process.alive?(worker)
      mon = Process.monitor(worker)
      assert resumed(pid) == {:unknown, "unproven"}
      assert_receive {:DOWN, ^mon, :process, _, :killed}
    end
  end

  test "after a return nothing more comes to the deploy, not the wake-up either", ctx do
    set(stop_cleanup_ms: 0)
    StandInVm.set(ctx.vm, on_state: nil, on_stop_by: nil)
    # It does not answer the state read.
    block(ctx.vm)
    assert decide(ctx, now: ending_in(200), at: fn _ -> :ok end) == {:kept, "state"}
    release(ctx.vm)
    Process.sleep(300)
    assert left() == []
  end

  describe "TB4: the times" do
    test "the defaults, and the end and the cutoff they give" do
      for key <- @settings, do: Application.delete_env(:mjolnir, key)

      assert Stop.settings() == %{
               decide: 15_000,
               evidence: 3_000,
               accept: 2_000,
               stop: 10_000,
               cleanup: 1_000
             }

      assert Stop.times(-7, Stop.settings()) == %{
               decide: 14_993,
               evidence: 3_000,
               accept: 2_000,
               stop: 10_000,
               end: 28_993,
               cutoff: 29_993
             }
    end

    test "each setting is used from zero to an hour, and every sum is a legal time" do
      names = [
        stop_decide_ms: :decide,
        stop_evidence_ms: :evidence,
        stop_accept_ms: :accept,
        vm_stop_timeout_ms: :stop,
        stop_cleanup_ms: :cleanup
      ]

      for {key, name} <- names,
          {given, used} <-
            [
              {-1, 0},
              {0, 0},
              {7, 7},
              {3_600_000, 3_600_000},
              {3_600_001, 3_600_000},
              {5_000_000_000, 3_600_000}
              # Steer 45: no integer, so the default, and no rounding.
            ] ++ for(given <- [1.5, 1.0, -0.5, nil, :infinity, "20", []], do: {given, :default}) do
        Application.delete_env(:mjolnir, key)
        used = if used == :default, do: Stop.settings()[name], else: used
        set([{key, given}])
        assert {key, given, Stop.settings()[name]} == {key, given, used}
        times = Stop.times(1_000, Stop.settings())
        # Every expiry is before `decide` plus the window.
        assert times.end >= times.decide + times.accept + 2_000
        assert times.cutoff >= times.end
      end

      for key <- @settings, do: set([{key, 5_000_000_000}])
      assert Stop.times(5, Stop.settings()).cutoff == 14_402_005
      # Below the longest wait of a receive.
      assert 14_402_000 < 4_294_967_295
      timer = Process.send_after(self(), :far, Reads.now() + 14_402_000, abs: true)
      assert is_integer(Process.cancel_timer(timer))
    end

    test "one snapshot: a setting that changes after the start changes nothing", ctx do
      cell = clock()
      slow = fn -> Process.sleep(50) end
      StandInVm.set(ctx.vm, now: read(cell), on_state: slow, on_terminate: slow)

      # Before the first read of the worker. A wait of zero for the state or for the
      # end would be over before A is.
      lock = fn id, fun ->
        for key <- @settings, do: set([{key, 0}])
        set(stop_accept_ms: 60_000)
        VmLock.transact(id, fun)
      end

      assert decide(ctx, now: read(cell), lock: lock) == :stopped
      assert requests(ctx.a) == [read(cell).() + 2_000]
    end

    # What is armed and what is waited for, as the calls that do it, in their order.
    test "the timers and the waits: whose, for what time, how many", ctx do
      set(
        stop_decide_ms: 11_000,
        stop_evidence_ms: 4_000,
        stop_accept_ms: 1_700,
        vm_stop_timeout_ms: 7_000,
        stop_cleanup_ms: 900
      )

      cell = clock()
      t0 = read(cell).()
      StandInVm.set(ctx.vm, now: read(cell))
      # Time passes: the expiry is counted from the reading of step 8.
      at = fn step -> if step == 8, do: advance(cell, 300) end
      seen = calls(ctx, now: read(cell), at: at)
      %{a: a, vm: vm} = ctx
      finish = t0 + 11_000 + 1_700 + 1_000 + 7_000 + 1_000

      assert [
               {:erlang, :send_after, [cutoff, deploy, {ref, :clock, :wake_up}, [abs: true]]},
               {:spawn, keeper},
               {:spawn, worker}
             ] = seen[seen.deploy]

      assert deploy == seen.deploy and is_reference(ref)
      assert cutoff == finish + 900

      assert [{:erlang, :send_after, [^finish, ^keeper, own, [abs: true]]}] = seen[keeper]
      assert is_reference(own)

      # V1: the state is asked of the process that was looked up, and nothing is looked
      # up in between. The monitor is there before the request.
      expiry = t0 + 300 + 1_700
      lookup = {Elixir.Registry, :lookup, [Mjolnir.VMRegistry, a]}

      assert [
               ^lookup,
               {GenServer, :call, [^vm, :get_state, 7_000]},
               ^lookup,
               ^lookup,
               {:erlang, :monitor, [:process, ^vm]},
               {:gen_server, :send_request, [^vm, {:stop_by, ^expiry}]},
               {:gen_server, :wait_response, [_, 2_700]}
             ] = seen[worker]
    end

    @seen [
      {:erlang, :send_after, 3},
      {:erlang, :send_after, 4},
      {:erlang, :start_timer, 3},
      {:erlang, :start_timer, 4},
      {:erlang, :monitor, 2},
      {Elixir.Registry, :lookup, 2},
      {GenServer, :call, 2},
      {GenServer, :call, 3},
      {:gen_server, :send_request, 2},
      {:gen_server, :wait_response, 2}
    ]

    # These calls of a deploy and of every process it starts, and the starts, by process.
    defp calls(ctx, changes) do
      test = self()
      input = input(ctx, changes)

      pid =
        spawn(fn ->
          receive(do: (:start -> :ok))
          send(test, {:was, Stop.previous(input)})
        end)

      for {m, _, _} <- @seen, do: Code.ensure_loaded!(m)
      for call <- @seen, do: :erlang.trace_pattern(call, true, [:global])
      :erlang.trace(pid, true, [:call, :procs, :set_on_spawn])
      send(pid, :start)
      assert_receive {:was, :stopped}, 2_000
      for call <- @seen, do: :erlang.trace_pattern(call, false, [:global])
      ref = :erlang.trace_delivered(:all)
      assert_receive {:trace_delivered, :all, ^ref}

      heard()
      |> Enum.group_by(&elem(&1, 0), &elem(&1, 1))
      |> Map.put(:deploy, pid)
    end

    defp heard do
      receive do
        {:trace, pid, :call, call} -> [{pid, call} | heard()]
        {:trace, pid, :spawn, child, _} -> [{pid, {:spawn, child}} | heard()]
        {:trace, _, _, _} -> heard()
        {:trace, _, _, _, _} -> heard()
      after
        0 -> []
      end
    end
  end

  describe "TB4: the keeper" do
    # Wrong: its timer for a time before the end; its eye on the deploy.
    test "M16: the deploy is killed: the worker lives to the end and not longer", ctx do
      test = self()

      lock = fn id, _ ->
        {:links, [keeper]} = Process.info(self(), :links)

        VmLock.transact(id, fn ->
          send(test, {:waits, self(), keeper})
          Process.sleep(:infinity)
        end)
      end

      started = Reads.now()
      pid = deploy(ctx, now: ending_in(400), lock: lock)
      {worker, keeper} = waits()
      mon = Process.monitor(worker)
      Process.exit(pid, :kill)
      Process.sleep(200)
      assert Process.alive?(worker)
      refute lock_free?(ctx.a)
      assert_receive {:DOWN, ^mon, :process, _, :end_of_decision}, 2_000
      assert Reads.now() - started >= 400
      refute Process.alive?(keeper)
      eventually(fn -> lock_free?(ctx.a) end)
    end

    test "the keeper is killed: the worker ends, and the deploy says so", ctx do
      deploy(ctx, lock: waiting_lock())
      {_, keeper} = waits()
      Process.exit(keeper, :kill)
      assert result() == {:kept, "died"}
    end

    test "the worker ends: so does its keeper", ctx do
      test = self()

      lock = fn id, fun ->
        {:links, [keeper]} = Process.info(self(), :links)
        send(test, {:keeper, keeper})
        VmLock.transact(id, fun)
      end

      assert decide(ctx, lock: lock) == :stopped
      assert_received {:keeper, keeper}
      eventually(fn -> not Process.alive?(keeper) end)
    end

    test "a worker without a keeper ends before it takes the lock", ctx do
      {dead, mon} = spawn_monitor(fn -> :ok end)
      assert_receive {:DOWN, ^mon, :process, _, _}
      test = self()
      d = input(ctx, lock: fn _, _ -> send(test, :locked) end)

      ExUnit.CaptureLog.capture_log(fn ->
        {_, mon} = spawn_monitor(fn -> Stop.work(dead, d) end)
        assert_receive {:DOWN, ^mon, :process, _, reason}
        refute reason == :normal
      end)

      refute_received :locked
    end
  end

  describe "the line of a decision" do
    # Wrong: written in the process of the deploy.
    test "steer 43: a log handler that blocks does not hold the deploy, and the line comes" do
      :ok = :logger.add_handler(:stop_test, Handler, %{config: %{test: self()}})
      on_exit(fn -> :logger.remove_handler(:stop_test) end)
      Logger.put_module_level(Stop, :info)
      on_exit(fn -> Logger.delete_module_level(Stop) end)

      lines = [
        {:stopped, :info, "Deploy.Runtime: app previous VM vm-a stopped"},
        {{:kept, "veto"}, :warning, "Deploy.Runtime: app previous VM vm-a kept (veto)"},
        {{:unknown, "gone"}, :warning, "Deploy.Runtime: app previous VM vm-a unknown (gone)"}
      ]

      for {result, level, line} <- lines do
        test = self()

        deploy =
          spawn(fn -> send(test, {:handed_over, Stop.journal("app", "vm-a", result)}) end)

        assert_receive {:writing, writer}
        assert writer != deploy
        assert_receive {:handed_over, :ok}
        refute_received {:written, _, _}
        send(writer, :release)
        assert_receive {:written, ^level, ^line}
      end
    end

    test "a deploy that ends does not take its line along" do
      :ok = :logger.add_handler(:stop_test, Handler, %{config: %{test: self()}})
      on_exit(fn -> :logger.remove_handler(:stop_test) end)

      spawn(fn ->
        Stop.journal("app", "vm-a", {:kept, "veto"})
        Process.exit(self(), :kill)
      end)

      assert_receive {:writing, writer}
      send(writer, :release)
      assert_receive {:written, :warning, _}
    end
  end
end
