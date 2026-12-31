defmodule Mjolnir.Gateway.VetoDeployTest do
  @moduledoc """
  The question before the stop, in a whole redeploy: tasks C3 and C5d, and the
  lines of C5a and C5f that end in a deploy.

  A is replaced by B and the gateway confirms it. A is a process that
  `Mjolnir.Deploy.Stop` asks to stop, or does not.
  """

  use ExUnit.Case, async: false

  import ExUnit.CaptureLog

  alias Mjolnir.Deploy.Registry
  alias Mjolnir.Test.GatewayCutover, as: Cutover
  alias Mjolnir.Test.GatewayReplies, as: Replies
  alias Mjolnir.Test.GatewaySim, as: Sim
  alias Mjolnir.Test.StandInVm

  @domain "app.example.com"
  @base Sim.domain("example.com") <> Sim.route("base.example.com", "10.0.0.50:80")

  setup do
    ctx = Cutover.start!(base: @base) |> Cutover.on_a!()
    %{ctx: ctx, sim: ctx.sim}
  end

  defp kept(ctx, word, opts) do
    log =
      capture_log(fn ->
        run = Cutover.redeploy(ctx, opts)
        send(self(), {:run, run})
      end)

    assert_received {:run, run}
    assert run.a == :kept
    assert {:ok, %{route: "pending", route_detail: detail}} = run.result
    assert detail =~ "the route is confirmed; previous VM #{ctx.a} was not stopped (veto) and may"
    assert log =~ "veto kept the previous VM (#{word})"
    assert length(Regex.scan(~r/veto kept/, log)) == 1
    # It was the veto: the publication was confirmed.
    assert {:ok, :confirmed, _, [], {_, _, _, _}} = run.reply
    assert Sim.count(ctx.sim, :marker) == 0
    assert Cutover.lock_freed?(ctx.a)
    run
  end

  defp stopped(ctx, opts \\ []) do
    log = capture_log(fn -> send(self(), {:run, Cutover.redeploy(ctx, opts)}) end)
    assert_received {:run, run}
    assert run.a == :stopped
    assert {:ok, result} = run.result
    refute Map.has_key?(result, :route)
    refute log =~ "veto kept"
    assert Cutover.lock_freed?(ctx.a)
    run
  end

  defp vetoes(sim), do: for({:ask, %{phase: :veto} = ask} <- Sim.events(sim), do: ask)

  defp load(sim) do
    Sim.begin(sim)
    Sim.finish(sim)
  end

  # Loaded after the confirmation, so the confirmed body does not have it.
  defp loads(ctx, text) do
    fn ->
      Sim.save!(ctx.sim, "gateway.d/hand.toml", text)
      load(ctx.sim)
    end
  end

  describe "nothing changed" do
    test "one question, then the count, then the registered process, then the stop", %{ctx: ctx} do
      parent = self()

      Sim.hook(ctx.sim, :ask, fn _ ->
        if Sim.get(ctx.sim, :phase) == :veto do
          send(parent, {:step, :asked})
          refute Cutover.lock_free?(ctx.a)
        end

        :answer
      end)

      StandInVm.set(ctx.vm_a, on_state: fn -> send(parent, {:step, :state}) end)

      generation = fn id ->
        send(parent, {:step, :count})
        Registry.generation(ctx.registry, id)
      end

      stopped(ctx, ops: [generation: generation])
      assert {:messages, messages} = Process.info(self(), :messages)
      assert for({:step, step} <- messages, do: step) == [:state, :asked, :count]
      assert length(vetoes(ctx.sim)) == 1
    end

    test "the process is compared after the count is read", %{ctx: ctx} do
      generation = fn id ->
        # A is still alive, and is no longer the registered process.
        GenServer.call(ctx.vm_a, :unregister)
        Registry.generation(ctx.registry, id)
      end

      run = Cutover.redeploy(ctx, ops: [generation: generation])
      assert run.a == :kept
      assert {:ok, %{previous_vm_reason: "process"}} = run.result
      assert length(vetoes(ctx.sim)) == 1
    end

    test "after an unchanged publication the question is asked as well", %{ctx: ctx, sim: sim} do
      # An earlier pass has published the domain to B.
      name = Cutover.reconciler!(ctx)
      moved!(ctx, name)
      before = File.read!(sim.path)
      run = stopped(ctx, reconciler: name)
      assert {:ok, :confirmed, _, [], {:unchanged, _, _, _}} = run.reply
      assert length(vetoes(sim)) == 1
      assert File.read!(sim.path) == before
      assert Sim.count(sim, :reload) == 0
    end
  end

  # The domain is published to B, while the row of the app still names A.
  defp moved!(ctx, name) do
    Cutover.seed!(ctx, "app", ctx.b, @domain)

    assert {:ok, :confirmed, _, [], {:socket, _, _, _}} =
             Mjolnir.Gateway.RouteReconciler.publish(name)

    Cutover.seed!(ctx, "app", ctx.a, @domain)
    Sim.clear(ctx.sim)
  end

  describe "the live table changed after the confirmation" do
    # Wrong: no veto.
    test "a route of another name to A keeps it, and under off A is stopped", %{ctx: ctx} do
      hand = Sim.route("other.example.com", "10.0.0.1:9")
      kept(ctx, "points", after_publish: loads(ctx, hand))
      assert length(vetoes(ctx.sim)) == 1
    end

    test "the same under off", %{ctx: ctx} do
      hand = Sim.route("other.example.com", "10.0.0.1:9")

      run =
        stopped(ctx,
          after_publish: loads(ctx, hand),
          render: [gateway_serving_query: :off],
          ops: [gateway_serving_query: :off]
        )

      assert {:ok, :confirmed, %{}} = run.reply
      assert Sim.count(ctx.sim, :ask) == 0
    end

    test "a route to A on port 0", %{ctx: ctx} do
      hand =
        Sim.route("other.example.com", "10.0.0.1:0")

      kept(ctx, "points", after_publish: loads(ctx, hand))
    end

    test "a route to A's mapped address", %{ctx: ctx} do
      hand = Sim.route("other.example.com", "[::ffff:10.0.0.1]:9")
      kept(ctx, "points", after_publish: loads(ctx, hand))
    end

    test "a route to an address with a scope", %{ctx: ctx} do
      hand = Sim.route("other.example.com", "[fe80::1%2]:9")
      kept(ctx, "points", after_publish: loads(ctx, hand))
    end

    # Wrong: a gateway or a reader that drops the scope of a mapped address.
    test "a route to a mapped address with a scope keeps, and one without does not", %{ctx: ctx} do
      route = &Sim.route("other.example.com", "[::ffff:10.0.0.30#{&1}]:80")
      kept(ctx, "points", after_publish: loads(ctx, route.("%3")))
      assert [%{"scope" => 3, "ip" => "10.0.0.30"}] = others(ctx.sim)

      # The same deploy again, and the reload adds the address without a scope.
      Cutover.seed!(ctx, "app", ctx.a, @domain)
      Sim.set(ctx.sim, phase: :publication)
      loads(ctx, "").()
      stopped(%{ctx | b: Mjolnir.VmId.generate()}, after_publish: loads(ctx, route.("")))
      assert [%{"ip" => "10.0.0.30"} = tcp] = others(ctx.sim)
      refute Map.has_key?(tcp, "scope")
    end

    defp others(sim) do
      for %{"fqdn" => "other.example.com", "tcp" => tcp} <- Sim.get(sim, :live).hosts, do: tcp
    end

    test "the domain served at another address", %{ctx: ctx, sim: sim} do
      kept(ctx, "served",
        after_publish: fn ->
          Sim.save!(sim, "gateway.d/apps.toml", Sim.route(@domain, "10.0.0.9:3000"))
          load(sim)
        end
      )
    end

    test "a second route of the domain at another address", %{ctx: ctx} do
      kept(ctx, "served", after_publish: loads(ctx, Sim.route(@domain, "10.0.0.9:3000")))
    end

    test "the stated exclusion: a route to A loaded after the answer, and A is stopped", %{
      ctx: ctx,
      sim: sim
    } do
      # Between the answer and the stop, where the count is read (D9, "Excluded").
      generation = fn id ->
        assert length(vetoes(sim)) == 1
        loads(ctx, Sim.route("other.example.com", "10.0.0.1:9")).()
        Registry.generation(ctx.registry, id)
      end

      stopped(ctx, ops: [generation: generation])
      assert Enum.any?(Sim.get(sim, :live).hosts, &(&1["backend"] == "10.0.0.1:9"))
    end
  end

  describe "the gateway is not at rest, or is another" do
    # Wrong: the content without the check of being at rest.
    test "a reload in flight keeps, and is not waited for", %{ctx: ctx, sim: sim} do
      kept(ctx, "busy", after_publish: fn -> Sim.begin(sim) end)
      assert length(vetoes(sim)) == 1
    end

    test "a refused reload keeps", %{ctx: ctx} do
      kept(ctx, "refused", after_publish: loads(ctx, "BROKEN"))
    end

    test "another instance with a table that would do keeps", %{ctx: ctx, sim: sim} do
      kept(ctx, "instance",
        after_publish: fn ->
          Sim.restart(sim)
          for _ <- 1..5, do: load(sim)
        end
      )
    end

    test "a lower generation, and another digest at the same one", %{ctx: ctx, sim: sim} do
      kept(ctx, "generation",
        after_publish: fn ->
          Sim.set(sim, started: 1, finished: 1, generation: 1)
        end
      )
    end

    test "the same generation with another digest", %{ctx: ctx, sim: sim} do
      kept(ctx, "contradiction",
        after_publish: fn ->
          live = Sim.get(sim, :live)
          Sim.set(sim, live: %{live | digest: String.duplicate("0", 64)})
        end
      )
    end
  end

  describe "no answer" do
    test "no entry", %{ctx: ctx, sim: sim} do
      kept(ctx, "absent", after_publish: fn -> Sim.set(sim, socket: :absent) end)
    end

    test "a socket nobody listens on", %{ctx: ctx} do
      path = Sim.socket_path()
      {:ok, listener} = :gen_tcp.listen(0, ifaddr: {:local, path})
      :gen_tcp.close(listener)

      kept(ctx, "connect",
        ops: [serving: nil, socket: path, unit_pids: fn -> {:ok, [Sim.os_pid()]} end]
      )
    end

    test "a peer outside the unit", %{ctx: ctx} do
      kept(ctx, "peer", ops: [unit_pids: fn -> {:ok, [1]} end])
    end

    test "a socket that never answers: about a second, and the lock is free", %{ctx: ctx} do
      path = Sim.socket_path()
      Sim.listener!(path, fn -> [:hang] end)
      parent = self()

      ops = [serving: nil, socket: path, unit_pids: fn -> {:ok, [Sim.os_pid()]} end]

      kept(ctx, "deadline",
        ops: ops,
        after_publish: fn -> send(parent, {:at, System.monotonic_time(:millisecond)}) end
      )

      assert_received {:at, at}
      assert System.monotonic_time(:millisecond) - at < 1_800

      # A second deploy takes the lock, and stops A.
      Cutover.seed!(ctx, "app", ctx.a, @domain)
      Sim.set(ctx.sim, phase: :publication)
      stopped(%{ctx | b: Mjolnir.VmId.generate()})
    end

    test "a worker killed at the heap cap, and one that raises: the next deploy goes on", %{
      ctx: ctx
    } do
      big = fn ->
        <<_::8, rest::binary>> = String.duplicate("[1],", 1_000_000)
        "[[" <> rest <> "1]\n"
      end

      for {word, reply} <- [
            {"heap", fn -> {:ok, big.(), 4242} end},
            {"internal", fn -> raise "s3cret" end},
            {"json", fn -> {:ok, "{\n", 4242} end}
          ] do
        ctx = %{ctx | b: Mjolnir.VmId.generate()}
        Cutover.seed!(ctx, "app", ctx.a, @domain)
        Sim.set(ctx.sim, phase: :publication)

        serving = fn
          :lstat -> :socket
          _ -> reply.()
        end

        kept(ctx, word, ops: [serving: serving])
      end

      Cutover.seed!(ctx, "app", ctx.a, @domain)
      Sim.set(ctx.sim, phase: :publication)
      stopped(%{ctx | b: Mjolnir.VmId.generate()})
    end

    # C5c, the fourth place, and the budgets.
    test "each reply that is no answer keeps, and says so in one word", %{ctx: ctx, sim: sim} do
      {_, socket} = Sim.listen(sim)

      for {label, words, build} <- Replies.refused("10.0.0.1") ++ [Replies.contradiction()] do
        ctx = %{ctx | b: Mjolnir.VmId.generate()}
        Cutover.seed!(ctx, "app", ctx.a, @domain)
        Sim.hook(sim, :ask, nil)

        after_publish = fn ->
          Sim.hook(sim, :ask, fn _ -> build.(Sim.answer(sim), Sim.head(sim)) end)
        end

        log =
          capture_log(fn ->
            run =
              Cutover.redeploy(ctx,
                render: [serving: nil] ++ socket,
                after_publish: after_publish,
                ops: [serving: nil] ++ socket
              )

            assert {label, run.a} == {label, :kept}
            assert {^label, {:ok, %{route: "pending"}}} = {label, run.result}
          end)

        assert [[_, word]] = Regex.scan(~r/veto kept the previous VM \((\w+)\)/, log)
        assert {label, word in words, word} == {label, true, word}
        refute log =~ "10.0.0.9"
        assert Cutover.lock_freed?(ctx.a)
      end

      assert Sim.count(sim, :marker) == 0
    end
  end

  describe "the deployed reads after a favourable answer" do
    # Wrong: the question after the count.
    test "a count that changes during the question keeps", %{ctx: ctx, sim: sim} do
      Sim.hook(sim, :ask, fn _ ->
        if Sim.get(sim, :phase) == :veto, do: Cutover.seed!(ctx, "other", ctx.a, nil)
        :answer
      end)

      run = Cutover.redeploy(ctx)
      assert run.a == :kept
      assert {:ok, %{route: "pending", previous_vm_reason: "count"}} = run.result
      assert length(vetoes(sim)) == 1
    end

    test "a VM registry that restarted after the answer keeps", %{ctx: ctx, sim: sim} do
      on_exit(fn -> Supervisor.restart_child(Mjolnir.Supervisor, Mjolnir.VMRegistry) end)

      generation = fn id ->
        assert length(vetoes(sim)) == 1
        :ok = Supervisor.terminate_child(Mjolnir.Supervisor, Mjolnir.VMRegistry)
        {:ok, _} = Supervisor.restart_child(Mjolnir.Supervisor, Mjolnir.VMRegistry)
        Registry.generation(ctx.registry, id)
      end

      run = Cutover.redeploy(ctx, ops: [generation: generation])
      assert run.a == :kept
      assert {:ok, %{route: "pending", previous_vm_reason: "process"}} = run.result
    end
  end

  describe "who is not asked" do
    test "after an inference the socket is not asked, though it appeared", %{ctx: ctx, sim: sim} do
      Sim.set(sim, socket: :absent)
      hand = Sim.route("other.example.com", "10.0.0.1:9")

      # The question would have kept A.
      run =
        Cutover.redeploy(ctx,
          after_publish: fn ->
            loads(ctx, hand).()
            Sim.set(sim, socket: :socket)
          end
        )

      assert {:ok, :confirmed, %{}} = run.reply
      assert run.a == :stopped
      assert Sim.count(sim, :ask) == 0
    end

    test "a result without the term is an inference", %{ctx: ctx, sim: sim} do
      name = Cutover.reconciler!(ctx)

      publish = fn ->
        {:ok, :confirmed, body, [], {:socket, _, _, _}} =
          Mjolnir.Gateway.RouteReconciler.publish(name)

        Sim.set(sim, phase: :veto)
        {:ok, :confirmed, body}
      end

      run = Cutover.redeploy(ctx, reconciler: name, ops: [publish: publish])
      assert run.a == :stopped
      assert vetoes(sim) == []
    end

    test "a term that cannot be read keeps A", %{ctx: ctx, sim: sim} do
      name = Cutover.reconciler!(ctx)

      publish = fn ->
        {:ok, :confirmed, body, [], _} = Mjolnir.Gateway.RouteReconciler.publish(name)
        Sim.set(sim, phase: :veto)
        {:ok, :confirmed, body, [], {:elsewhere, 1}}
      end

      run = Cutover.redeploy(ctx, reconciler: name, ops: [publish: publish])
      assert run.a == :kept
      assert vetoes(sim) == []
    end

    test "with routes disabled the cutover is immediate and nothing is asked", %{
      ctx: ctx,
      sim: sim
    } do
      run = Cutover.redeploy(ctx, routes_enabled: false)
      assert run.a == :stopped
      assert run.reply == nil
      assert Sim.events(sim) == []
    end
  end

  # ── The lines of C5a and C5f that end in a deploy ─────────────────────────

  describe "the publication and the stop" do
    test "a gateway that never reloads: A runs and is named", %{ctx: ctx, sim: sim} do
      Sim.set(sim, reloads: :dropped)
      run = Cutover.redeploy(ctx, render: [confirm_timeout: 60])
      assert run.reply == {:ok, :pending}
      assert run.a == :kept
      assert {:ok, %{route: "pending", route_detail: detail}} = run.result
      assert detail =~ ctx.a
      assert vetoes(sim) == []
    end

    test "a restart, and then another route of the domain: published, and A is kept", %{
      ctx: ctx,
      sim: sim
    } do
      Sim.hook(sim, :ask, fn n ->
        if n == 3 do
          Sim.restart(sim)
          Sim.save!(sim, "gateway.d/hand.toml", Sim.route(@domain, "10.0.0.9:80"))
        end

        :answer
      end)

      run = Cutover.redeploy(ctx)
      assert {:ok, :confirmed, _, [@domain], {:socket, instance, 1, _}} = run.reply
      assert instance == Sim.get(sim, :instance)
      assert run.a == :kept
      assert {:ok, %{route: "pending", route_detail: detail}} = run.result
      assert detail =~ "gateway.d/hand.toml"
      assert Sim.count(sim, :reload) == 2
    end

    test "positive control: published before, nothing is written and A is stopped", %{
      ctx: ctx,
      sim: sim
    } do
      name = Cutover.reconciler!(ctx)
      moved!(ctx, name)
      stat = File.stat!(sim.path)
      run = stopped(ctx, reconciler: name)

      assert {:ok, :confirmed, %{"mark" => 2}, [], {:unchanged, _, _, _}} = run.reply
      assert File.stat!(sim.path).inode == stat.inode

      # The body is the one of the check that ran after the answer.
      assert [{:check, _}, {:ask, _}, {:generated, _}, {:check, _}, {:ask, %{phase: :veto}}] =
               Sim.events(sim)
    end

    # Wrong: the body of the check of step 1.
    test "a drop-in to A saved after the first check: loaded, and A is kept", %{
      ctx: ctx,
      sim: sim
    } do
      name = Cutover.reconciler!(ctx)
      moved!(ctx, name)

      Sim.hook(sim, :check, fn {_, n, result} ->
        if n == 1,
          do: Sim.save!(sim, "gateway.d/hand.toml", Sim.route("j.example.com", "10.0.0.1:9"))

        result
      end)

      run = Cutover.redeploy(ctx, reconciler: name)
      assert {:ok, :confirmed, body, [], {:socket, _, _, _}} = run.reply
      assert Enum.any?(body["hosts"], &(&1["backend"] == "10.0.0.1:9"))
      assert run.a == :kept
      assert {:ok, %{route: "pending"}} = run.result
      assert Sim.count(sim, :reload) == 1
      # The confirmed body keeps A. The question is not reached.
      assert vetoes(sim) == []
    end

    # Wrong: condition 7 on the digest of the check of step 1.
    test "review round 4: a drop-in taken away, checked, and put back", %{ctx: ctx, sim: sim} do
      hand = Sim.route("j.example.com", "10.0.0.1:9")
      Sim.save!(sim, "gateway.d/hand.toml", hand)
      name = Cutover.reconciler!(ctx)
      moved!(ctx, name)
      before = Sim.head(sim).generation
      assert Enum.any?(Sim.get(sim, :live).hosts, &(&1["fqdn"] == "j.example.com"))

      # A reload has read the files without the drop-in and is held.
      Sim.remove!(sim, "gateway.d/hand.toml")
      Sim.begin(sim)

      Sim.hook(sim, :check, fn {_, n, result} ->
        if n == 1 do
          # The check of step 1 has read the same files. Now the drop-in is
          # back, nobody signals, and the held reload swaps its table in.
          Sim.save!(sim, "gateway.d/hand.toml", hand)
          Sim.finish(sim)
          {:ok, %{"digest" => digest}} = result
          assert digest == Sim.head(sim).digest
        end

        result
      end)

      run = Cutover.redeploy(ctx, reconciler: name)
      assert {:ok, :confirmed, _, [], {:socket, _, generation, _}} = run.reply
      assert generation == before + 2
      assert Sim.count(sim, :reload) == 1
      assert run.a == :kept
      assert {:ok, %{route: "pending", route_detail: detail}} = run.result
      assert detail =~ "the route is confirmed; previous VM #{ctx.a} was not stopped (points)"
      assert Enum.any?(Sim.get(sim, :live).hosts, &(&1["fqdn"] == "j.example.com"))
    end
  end
end
