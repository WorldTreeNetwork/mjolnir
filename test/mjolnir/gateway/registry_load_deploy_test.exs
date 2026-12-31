defmodule Mjolnir.Gateway.RegistryLoadDeployTest do
  @moduledoc """
  An incomplete load of the deploy registry, in a whole redeploy
  (`add-registry-complete-load`, D4, "The deploy test"): task TL2.

  App H (`app`) is on VM A and is replaced by B, which the gateway confirms. A is a
  process that `Mjolnir.Deploy.Stop` asks to stop, or does not.
  """

  use ExUnit.Case, async: false

  import ExUnit.CaptureLog

  alias Mjolnir.Deploy.Registry
  alias Mjolnir.Gateway.RouteReconciler
  alias Mjolnir.Test.GatewayCutover, as: Cutover
  alias Mjolnir.Test.GatewaySim, as: Sim
  alias Mjolnir.Test.StandInVm

  @j_domain "j.example.com"

  setup do
    {:ok, ctx: Cutover.start!(base: Sim.domain("example.com")) |> Cutover.on_a!()}
  end

  def somebody_reads(id, test), do: send(test, {:somebody_read, Mjolnir.VM.get(id)})

  # The registry process alone, on the files as they are.
  defp restart!(ctx, opts \\ []) do
    _ = stop_supervised(ctx.registry)
    opts = [name: ctx.registry, dir: dir(ctx)] ++ opts

    capture_log(fn ->
      start_supervised!(%{id: ctx.registry, start: {Registry, :start_link, [opts]}})
    end)
  end

  defp dir(ctx), do: Path.join(ctx.dir, "registry")
  defp file(ctx, app), do: Path.join(dir(ctx), app <> ".json")

  # A redeploy of H that tells which reads the decision made, in order.
  defp redeploy(ctx, opts \\ []) do
    test = self()

    # The deploy runs in this process. Of the reads of A, those made by it and by the
    # processes it starts are steps of the decision. A running node has other readers:
    # the health monitor asks every registered VM twice a minute.
    StandInVm.set(ctx.vm_a,
      on_state: fn reader -> if Cutover.of?(reader, test), do: send(test, {:step, :state}) end
    )

    read = fn id ->
      answer = Registry.generation(ctx.registry, id)
      send(test, {:step, answer})
      answer
    end

    ops = Keyword.merge([generation: read], Keyword.get(opts, :ops, []))

    log =
      capture_log(fn ->
        send(test, {:run, Cutover.redeploy(ctx, Keyword.put(opts, :ops, ops))})
      end)

    assert_received {:run, run}
    # The publication was confirmed, whatever became of A.
    assert {:ok, :confirmed, _, [], _} = run.reply
    assert Cutover.lock_free_after?(ctx, run)
    Map.merge(run, %{steps: steps(), log: log})
  end

  defp loads_less(ctx, before, left \\ 200) do
    cond do
      Process.whereis(ctx.registry) not in [nil, before] ->
        Registry.generation(ctx.registry, ctx.a) == {:error, :incomplete_load}

      left > 0 ->
        Process.sleep(10)
        loads_less(ctx, before, left - 1)
    end
  end

  defp steps do
    receive do
      {:step, step} -> [step | steps()]
    after
      0 -> []
    end
  end

  defp kept!(ctx, run, word) do
    assert run.a == :kept
    assert {:ok, %{route: "pending", route_detail: detail}} = run.result

    assert detail ==
             "the route is confirmed; previous VM #{ctx.a} was not stopped (#{word}) " <>
               "and may still be running. " <>
               "Check that no route or app still uses it before mj kill #{ctx.a}. " <>
               "Until then both versions can run, including scheduled jobs against a shared database."

    a = ctx.a

    assert {:ok, %{previous_vm: "kept", previous_vm_id: ^a, previous_vm_reason: ^word}} =
             run.result

    refute run.log =~ "veto kept"
  end

  defp stopped!(run) do
    assert run.a == :stopped
    assert {:ok, result} = run.result
    refute Map.has_key?(result, :route)
  end

  describe "J and H on A" do
    setup %{ctx: ctx} do
      Cutover.seed!(ctx, "j", ctx.a, @j_domain)
      :ok
    end

    test "J's record did not load: no stop is sent, and J comes back to a VM that runs",
         %{ctx: ctx} do
      # A directory in the place of the file: root cannot read it either.
      saved = File.read!(file(ctx, "j"))
      File.rm!(file(ctx, "j"))
      File.mkdir!(file(ctx, "j"))
      assert restart!(ctx) =~ "load incomplete (1 skipped)"
      assert [%{app_name: "app"}] = Registry.list(ctx.registry)

      name = Cutover.reconciler!(ctx)
      run = redeploy(ctx, reconciler: name)
      kept!(ctx, run, "registry")
      assert run.steps == [:state, {:error, :incomplete_load}]
      refute Enum.any?(Sim.get(ctx.sim, :live).hosts, &(&1["fqdn"] == @j_domain))

      # The repair, the registry alone, and a publication.
      File.rmdir!(file(ctx, "j"))
      File.write!(file(ctx, "j"), saved)
      refute restart!(ctx) =~ "load incomplete"
      Sim.set(ctx.sim, phase: :publication)
      assert {:ok, :confirmed, body, [], _} = RouteReconciler.publish(name)
      backend = Cutover.ip_a() <> ":3000"
      assert Enum.any?(body["hosts"], &(&1["fqdn"] == @j_domain and &1["backend"] == backend))
      assert Process.alive?(ctx.vm_a)
    end

    test "J's record loaded: A is kept because J names it, before any read", %{ctx: ctx} do
      refute restart!(ctx) =~ "load incomplete"
      run = redeploy(ctx)
      kept!(ctx, run, "named")
      assert run.steps == []
    end

    test "a read of A by somebody else is no step of the deploy", %{ctx: ctx} do
      refute restart!(ctx) =~ "load incomplete"
      test = self()

      # Started by the timer server, and its answer is awaited inside the deploy.
      read = fn ->
        {:ok, _} = :timer.apply_after(1, __MODULE__, :somebody_reads, [ctx.a, test])
        assert_receive {:somebody_read, {:ok, %{state: :running}}}, 5_000
      end

      run = redeploy(ctx, after_publish: read)
      kept!(ctx, run, "named")
      assert run.steps == []
    end
  end

  describe "nothing but H's old row names A" do
    setup %{ctx: ctx} do
      Cutover.seed!(ctx, "j", Mjolnir.VmId.generate(), nil)
      :ok
    end

    test "a complete load: A is stopped", %{ctx: ctx} do
      refute restart!(ctx) =~ "load incomplete"
      run = redeploy(ctx)
      stopped!(run)
      assert [:state, {:ok, %{count: 0}}] = run.steps
    end

    test "one unrelated record that did not load: no stop is sent", %{ctx: ctx} do
      File.write!(file(ctx, "unrelated"), "{}")
      assert restart!(ctx) =~ "load incomplete (1 skipped)"
      run = redeploy(ctx)
      kept!(ctx, run, "registry")
      assert run.steps == [:state, {:error, :incomplete_load}]
    end

    test "a listing that failed: no stop is sent", %{ctx: ctx} do
      assert restart!(ctx, ls: fn _ -> {:error, :enoent} end) =~ "load incomplete (0 skipped)"
      Cutover.seed!(ctx, "app", ctx.a, Cutover.domain())
      run = redeploy(ctx)
      kept!(ctx, run, "registry")
      assert run.steps == [:state, {:error, :incomplete_load}]
    end

    # Both processes loaded completely and count zero, so only the epoch differs.
    test "the registry restarted between the write and the read: no stop is sent", %{ctx: ctx} do
      restart!(ctx)
      run = redeploy(ctx, after_publish: fn -> refute restart!(ctx) =~ "load incomplete" end)
      kept!(ctx, run, "count")
      assert [:state, {:ok, %{count: 0}}] = run.steps
    end

    test "a count that was read is not recalled by a restart that loads less", %{ctx: ctx} do
      restart!(ctx)

      read = fn id ->
        answer = Registry.generation(ctx.registry, id)
        # Its supervisor starts it again. The decision runs in a process of its own,
        # where the test's cannot be stopped by the function above.
        File.write!(file(ctx, "unrelated"), "{}")
        before = Process.whereis(ctx.registry)
        GenServer.stop(ctx.registry)
        assert loads_less(ctx, before)
        answer
      end

      stopped!(redeploy(ctx, ops: [generation: read]))
      assert Registry.generation(ctx.registry, ctx.b) == {:error, :incomplete_load}
    end
  end
end
