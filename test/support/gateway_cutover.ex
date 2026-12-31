defmodule Mjolnir.Test.StandInVm do
  @moduledoc """
  A process that `Mjolnir.VM.get/1` and `Mjolnir.Deploy.Stop` take for a VM.

  `on_state` runs inside the state read, so between that read and the decision. One
  without an argument runs once, and not for the health monitor of the application,
  which reads every registered VM twice a minute. One with an argument runs in every
  read and gets the process that reads. Like a real VM a stand-in outlives
  `Mjolnir.VMRegistry`.

  A stop request is answered by the clause of `Mjolnir.VM` itself. `now` is the
  clock it is judged by, when it is not the node's. `on_stop_by` runs before the
  clause and `on_terminate` at the end of an accepted stop. `:block` as a message
  holds the process until it gets `:release`. `whole` is the state it answers with,
  when that is more than a state and an address.
  """
  use GenServer

  def start(id, ip, opts \\ []) do
    GenServer.start(__MODULE__, Map.merge(%{id: id, ip: ip}, Map.new(opts)))
  end

  def set(pid, changes), do: GenServer.call(pid, {:set, Map.new(changes)})

  @impl true
  def init(opts) do
    Process.flag(:trap_exit, true)
    if opts[:register] != false, do: {:ok, _} = register(opts.id)

    defaults = %{state: :running, on_state: nil, now: nil, on_stop_by: nil, on_terminate: nil}
    {:ok, Map.merge(defaults, opts)}
  end

  defp register(id), do: Registry.register(Mjolnir.VMRegistry, id, nil)

  @impl true
  def handle_call(:get_state, {reader, _}, vm) do
    vm = read(vm.on_state, reader, vm)
    net = if vm.ip, do: %{guest_ip: vm.ip}
    {:reply, vm[:whole] || %{state: vm.state, net_config: net}, vm}
  end

  def handle_call({:stop_by, expiry}, from, vm) do
    if vm.on_stop_by, do: vm.on_stop_by.(expiry)

    # The answer of the real clause, whatever tuple carries it.
    case Mjolnir.VM.handle_call({:stop_by, by_clock(vm.now, expiry)}, from, %{state: vm.state}) do
      {:reply, answer, _} -> {:reply, answer, vm}
      {:stop, reason, _} -> {:stop, reason, vm}
      {:stop, reason, answer, _} -> {:stop, reason, answer, vm}
      {:noreply, _} -> {:noreply, vm}
    end
  end

  def handle_call({:set, changes}, _from, vm), do: {:reply, :ok, Map.merge(vm, changes)}

  def handle_call(:unregister, _from, vm) do
    {:reply, Registry.unregister(Mjolnir.VMRegistry, vm.id), vm}
  end

  defp read(nil, _reader, vm), do: vm

  defp read(on_state, reader, vm) when is_function(on_state, 1) do
    on_state.(reader)
    vm
  end

  # Once: the deploy reads the state of the previous VM one time.
  defp read(on_state, reader, vm) do
    if reader == Process.whereis(Mjolnir.Health.Monitor) do
      vm
    else
      on_state.()
      %{vm | on_state: nil}
    end
  end

  # An expiry that the node's clock judges as `now` judges the one given.
  defp by_clock(nil, expiry), do: expiry

  defp by_clock(now, expiry) do
    shift = if Mjolnir.VM.in_time?(now.(), expiry), do: 60_000, else: -1
    System.monotonic_time(:millisecond) + shift
  end

  @impl true
  def handle_info(:block, vm) do
    receive do
      :release -> {:noreply, vm}
    end
  end

  def handle_info(_, vm), do: {:noreply, vm}

  @impl true
  def terminate(_reason, vm), do: if(vm.on_terminate, do: vm.on_terminate.())
end

defmodule Mjolnir.Test.GatewayCutover do
  @moduledoc """
  One redeploy that replaces VM A by VM B, for real as far as this machine can:
  `Deploy.Runtime`, the deploy registry, `RouteReconciler`, `Publisher`,
  `Serving` and `Mjolnir.Deploy.Stop` are the shipped ones. The gateway is a
  `Mjolnir.Test.GatewaySim`, or whatever `render:` and `ops:` put in its place.
  """

  import ExUnit.Callbacks, only: [on_exit: 1, start_supervised!: 1]

  alias Mjolnir.Deploy.Registry
  alias Mjolnir.Deploy.Runtime
  alias Mjolnir.Gateway.RouteReconciler
  alias Mjolnir.Test.GatewaySim, as: Sim
  alias Mjolnir.Test.StandInVm

  @domain "app.example.com"
  @ip_a "10.0.0.1"
  @ip_b "10.0.0.2"

  def domain, do: @domain
  def ip_a, do: @ip_a
  def ip_b, do: @ip_b

  @doc "Options: `:base` and the others of `GatewaySim.start!/2`."
  def start!(opts \\ []) do
    dir = Path.join(System.tmp_dir!(), "deploy-#{Mjolnir.VmId.generate()}")
    on_exit(fn -> File.rm_rf(dir) end)
    sim = Sim.start!(dir, opts)

    registry = :"deploy_registry_#{System.unique_integer([:positive])}"

    start_supervised!(%{
      id: registry,
      start: {Registry, :start_link, [[name: registry, dir: Path.join(dir, "registry")]]}
    })

    ctx = %{
      sim: sim,
      dir: dir,
      registry: registry,
      a: Mjolnir.VmId.generate(),
      b: Mjolnir.VmId.generate()
    }

    {:ok, vm_a} = StandInVm.start(ctx.a, @ip_a)
    on_exit(fn -> Process.exit(vm_a, :kill) end)
    Map.put(ctx, :vm_a, vm_a)
  end

  @doc "A row of the deploy registry."
  def seed!(ctx, app, vm, domain) do
    {:ok, _} =
      Registry.put(ctx.registry, app, %{
        release_snapshot: "snap",
        service_vm_id: vm,
        port: 3000,
        custom_domain: domain
      })
  end

  @doc "The domain served from A, in the registry, on disk and in the live table."
  def on_a!(ctx) do
    seed!(ctx, "app", ctx.a, @domain)
    Sim.save!(ctx.sim, "gateway.d/apps.toml", Sim.route(@domain, @ip_a <> ":3000"))
    if Sim.get(ctx.sim, :reloads) == :auto, do: Sim.signal(ctx.sim)
    Sim.clear(ctx.sim)
    ctx
  end

  @doc """
  A reconciler of its own. It renders when asked, and not by itself unless
  `retry_ms:` says so.
  """
  def reconciler!(ctx, opts \\ []) do
    name = :"reconciler_#{System.unique_integer([:positive])}"

    render =
      Sim.opts(ctx.sim)
      |> Keyword.merge(
        registry: ctx.registry,
        running_vm_ids: [ctx.a, ctx.b],
        extra_domains: [],
        ip_resolver: &address(ctx, &1)
      )
      |> Keyword.merge(Keyword.get(opts, :render, []))

    start_supervised!(%{
      id: name,
      start:
        {RouteReconciler, :start_link,
         [
           [
             name: name,
             debounce_ms: 600_000,
             settle_delays_ms: [],
             retry_ms: Keyword.get(opts, :retry_ms, 600_000),
             render_opts: render
           ]
         ]}
    })

    name
  end

  defp address(%{a: a, b: b}, id) do
    case id do
      ^a -> @ip_a
      ^b -> @ip_b
      _ -> "10.0.0.77"
    end
  end

  @doc """
  Redeploy the app. Options:

    * `render:` options of the publisher, `ops:` operations of the deploy
    * `after_publish:` runs between the reply of the reconciler and the lock
    * `b:` options of B's stand-in, or `false` for none
    * `previous:` the row's domain is passed by the deploy itself (`explicit`)

  Returns the deploy's result, what the reconciler replied, and whether A runs.
  """
  def redeploy(ctx, opts \\ []) do
    name = Keyword.get_lazy(opts, :reconciler, fn -> reconciler!(ctx, opts) end)
    parent = self()
    after_publish = Keyword.get(opts, :after_publish, fn -> :ok end)

    publish = fn ->
      reply = RouteReconciler.publish(name, 10_000)
      send(parent, {:reconciler_replied, reply})
      Sim.set(ctx.sim, phase: :veto)
      after_publish.()
      reply
    end

    ops =
      %{
        spawn: fn _ ->
          case Keyword.get(opts, :b, []) do
            false ->
              :ok

            vm ->
              {:ok, pid} = StandInVm.start(ctx.b, @ip_b, vm)
              on_exit(fn -> Process.exit(pid, :kill) end)
          end

          {:ok, %{id: ctx.b}}
        end,
        get_ticket: fn _ -> {:ok, "ticket"} end,
        exec: fn _, _, _ -> {:ok, ""} end,
        registry_get: &Registry.get(ctx.registry, &1),
        registry_put: &Registry.put(ctx.registry, &1, &2),
        generation: &Registry.generation(ctx.registry, &1),
        guest_ip: &address(ctx, &1),
        reserved_hosts: fn -> {:ok, MapSet.new()} end,
        apexes: fn -> {:ok, ["example.com"]} end,
        publish: publish
      }
      |> Map.merge(Map.new(Sim.serving(ctx.sim)))
      |> Map.merge(Map.new(Keyword.get(opts, :ops, [])))

    result =
      Runtime.start("app", "snap", %{start_command: "true", port: 3000},
        ops: ops,
        routes_enabled: Keyword.get(opts, :routes_enabled, true),
        custom_domain: Keyword.get(opts, :explicit),
        ticket_timeout: 1_000,
        gateway_domain: "vm.example"
      )

    reply =
      receive do
        {:reconciler_replied, reply} -> reply
      after
        0 -> nil
      end

    %{result: result, reply: reply, a: if(Process.alive?(ctx.vm_a), do: :kept, else: :stopped)}
  end

  @doc "Whether `pid` is `root`, or was started by it or on its behalf, at any remove."
  def of?(pid, root) do
    case Process.info(pid, [:parent, :dictionary]) do
      _ when pid == root ->
        true

      [parent: parent, dictionary: dictionary] ->
        root in Keyword.get(dictionary, :"$callers", []) or
          (is_pid(parent) and of?(parent, root))

      nil ->
        false
    end
  end

  # The words of a deploy that kept the previous VM before it asked for a decision.
  @before ~w(route omitted target served named)

  @doc """
  The lock on A after a `redeploy/2`: free at once when nobody took it for a decision,
  and otherwise free or coming free.
  """
  def lock_free_after?(ctx, run) do
    word = with {:ok, result} <- run.result, do: Map.get(result, :previous_vm_reason)

    if run.a == :stopped or (is_binary(word) and word not in @before),
      do: lock_freed?(ctx.a),
      else: lock_free?(ctx.a)
  end

  @doc """
  The lock on the VM is free, or comes free: a deploy has its result before the
  process that decided has let go of the lock.
  """
  def lock_freed?(vm, left \\ 200) do
    cond do
      lock_free?(vm) -> true
      left == 0 -> false
      true -> Process.sleep(10) && lock_freed?(vm, left - 1)
    end
  end

  @doc "Nobody holds the lock on the VM."
  def lock_free?(vm) do
    parent = self()

    spawn(fn ->
      id = {Mjolnir.VmId.storage_id(vm), self()}
      got = :global.set_lock(id, [node()], 0)
      if got, do: :global.del_lock(id, [node()])
      send(parent, {:lock, got})
    end)

    receive do
      {:lock, got} -> got
    end
  end
end
