defmodule Mjolnir.Gateway.ServingRealTest do
  @moduledoc """
  The controller against the gateway binary of this change, through its socket:
  the lines of C5a, C5b, C5f, C5h and C6 that name the real binary.

      mix test test/mjolnir/gateway/serving_real_test.exs

  The process list is a seam here, because a control group exists on Linux only.
  """

  use ExUnit.Case, async: false

  import ExUnit.CaptureLog

  alias Mjolnir.Gateway.Publisher
  alias Mjolnir.Gateway.RouteReconciler
  alias Mjolnir.Test.GatewayBinary, as: Binary
  alias Mjolnir.Test.GatewayCutover, as: Cutover
  alias Mjolnir.Test.GatewaySim, as: Sim

  @moduletag :gateway_binary
  @moduletag timeout: 120_000

  @domain "app.example.com"

  defp publish(gw, opts) do
    {ip, opts} = Keyword.pop(opts, :ip, "10.0.0.2")
    row = %{app_name: "app", service_vm_id: "vm-b", custom_domain: @domain, port: 3000}

    Binary.render(gw)
    |> Keyword.merge(
      registry_entries: [row],
      running_vm_ids: ["vm-b"],
      extra_domains: [],
      ip_resolver: fn _ -> ip end
    )
    |> Keyword.merge(opts)
    |> Publisher.render()
  end

  # Forwards each question, and keeps the answers. `before` runs first.
  defp recorded(gw, before) do
    {:ok, answers} = Agent.start_link(fn -> [] end)

    seam = fn
      :lstat ->
        :socket

      {:request, _} ->
        before.(Agent.get(answers, &length/1) + 1)
        {:ok, frame, _} = reply = Binary.forward(gw)
        Agent.update(answers, &(&1 ++ [Jason.decode!(frame)]))
        reply
    end

    {seam, fn -> Agent.get(answers, & &1) end}
  end

  defp counted(gw) do
    checks = :counters.new(1, [])

    check = fn call ->
      if call == %{}, do: :counters.add(checks, 1, 1)
      Binary.check(gw, call)
    end

    {check, fn -> :counters.get(checks, 1) end}
  end

  defp generations(answers),
    do: answers |> Enum.map(& &1["applied"]["generation"]) |> Enum.dedup()

  describe "C5a" do
    # The sequence of G2c. A is live at `g`. A publication to B is on disk, and
    # the reload that read it stalls: that is `s`. Then the app is back on A.
    # What the publication wants is live before its own load, and is not it.
    #
    # Sent at once, the publication's own signal waits behind `s`, and `s` is only
    # seen with the next attempt begun. Delivered later, the gateway is at rest at
    # `s` with B live. Wrong implementations that must fail the second: neither the
    # counter nor the digest.
    test "A live, B read by a stalled reload, and a publication back to A" do
      for signal <- [:at_once, :later], do: back_to_a(signal)
    end

    defp back_to_a(signal) do
      gw = Binary.start!(Binary.files!(Sim.domain("example.com")), gate: true)
      assert {:ok, _, {:confirmed, _, {:socket, _, g, _}}} = publish(gw, ip: "10.0.0.9")

      stalled = fn ->
        Binary.hold(gw, "reload:built")
        Binary.hangup(gw)
        Binary.await_held("reload:built")
      end

      capture_log(fn ->
        assert {:ok, _, :pending} =
                 publish(gw, ip: "10.0.0.2", reload: stalled, confirm_timeout: 200)
      end)

      s = g + 1
      assert File.read!(Path.join(gw.dir, "gateway.d/apps.toml")) =~ "10.0.0.2:3000"
      assert Binary.generation(gw) == g

      {seam, answers} =
        recorded(gw, fn n ->
          # Two rounds in flight; then it ends, and the next one is held for two.
          if n == 5 do
            if signal == :at_once, do: Binary.hold(gw, "reload:start")
            Binary.release(gw)
            Binary.eventually(fn -> Binary.generation(gw) == s end)
          end

          if n == 8,
            do: if(signal == :at_once, do: Binary.release(gw), else: Binary.hangup(gw))
        end)

      reload = if signal == :at_once, do: fn -> Binary.hangup(gw) end, else: fn -> :ok end

      {check, checks} = counted(gw)
      result = publish(gw, ip: "10.0.0.9", serving: seam, check: check, reload: reload)
      assert {:ok, _, {:confirmed, body, {:socket, _, generation, digest}}} = result
      assert generation == s + 1
      assert body["digest"] == digest
      assert [%{"backend" => "10.0.0.9:3000"}] = body["hosts"]

      assert generations(answers.()) == [g, s, s + 1]
      note = Enum.at(answers.(), 1)
      assert %{"started" => ^s, "finished" => ^g} = note["reload"]

      # In flight at `g`, and applied at `s`.
      assert Enum.count(answers.(), &(&1["applied"]["generation"] == g)) >= 4

      live =
        for %{"applied" => %{"generation" => n, "hosts" => [host]}} <- answers.(),
            uniq: true,
            do: {n, host["backend"]}

      assert live == [{g, "10.0.0.9:3000"}, {s, "10.0.0.2:3000"}, {s + 1, "10.0.0.9:3000"}]

      at_rest? =
        Enum.any?(answers.(), &match?(%{"started" => ^s, "finished" => ^s}, &1["reload"]))

      assert {signal, at_rest?} == {signal, signal == :later}

      # One to build the routes, one to confirm.
      assert checks.() == 2
    end

    # The note is `s`, the candidate is live at `s`, and only the counter tells
    # that no reload began after the rename and the note.
    defp loaded_before_the_note(gw, later) do
      {seam, answers} =
        recorded(gw, fn
          2 -> Binary.load!(gw)
          n -> later.(n)
        end)

      {check, checks} = counted(gw)

      opts = [ip: "10.0.0.2", serving: seam, check: check, reload: fn -> :ok end]
      {opts, answers, checks}
    end

    test "a generation equal to the count is not confirmed, though all else agrees" do
      gw = Binary.start!(Binary.files!(Sim.domain("example.com")))
      assert {:ok, _, {:confirmed, _, _}} = publish(gw, ip: "10.0.0.9")

      {opts, answers, checks} = loaded_before_the_note(gw, fn _ -> :ok end)

      log =
        capture_log(fn ->
          assert {:ok, _, :pending} = publish(gw, opts ++ [confirm_timeout: 600])
        end)

      assert log =~ "no reload after the rename"
      assert checks.() == 1

      [_, note | rounds] = answers.()
      assert length(rounds) > 3
      assert note["reload"]["started"] == note["applied"]["generation"]
      assert generations(rounds) == [note["applied"]["generation"]]

      # All else: the digest of a fresh check, the marker, the route.
      {:ok, body} = Binary.check(gw)
      assert body["digest"] == note["applied"]["digest"]
      assert [%{"backend" => "10.0.0.2:3000"}] = body["hosts"]

      Binary.eventually(fn ->
        String.trim(File.read!(Path.join(gw.state, "applied-config"))) == body["digest"]
      end)
    end

    test "the same, and a reload of the same bytes confirms it" do
      gw = Binary.start!(Binary.files!(Sim.domain("example.com")))
      assert {:ok, _, {:confirmed, _, _}} = publish(gw, ip: "10.0.0.9")

      {opts, answers, checks} =
        loaded_before_the_note(gw, fn n -> if n == 6, do: Binary.load!(gw) end)

      assert {:ok, _, {:confirmed, _, {:socket, _, generation, digest}}} = publish(gw, opts)
      note = Enum.at(answers.(), 1)
      assert generation == note["reload"]["started"] + 1
      assert digest == note["applied"]["digest"]
      assert length(answers.()) == 6
      assert checks.() == 2
    end

    test "a gateway that is not signalled: A keeps running and is named" do
      ctx = Cutover.start!()
      gw = Binary.start!(Binary.files!(Sim.domain("example.com")))
      Cutover.seed!(ctx, "app", ctx.a, @domain)
      name = Cutover.reconciler!(ctx, render: Binary.render(gw))
      assert {:ok, :confirmed, _, [], {:socket, _, _, _}} = RouteReconciler.publish(name)

      silent = [reload: fn -> :ok end, confirm_timeout: 500]
      run = redeploy(ctx, gw, render: Binary.render(gw) |> Keyword.merge(silent))
      assert run.reply == {:ok, :pending}
      assert run.a == :kept
      assert {:ok, %{route: "pending", route_detail: detail}} = run.result
      assert detail =~ "previous VM #{ctx.a} may still be running"

      # The control: the same, signalled.
      Cutover.seed!(ctx, "app", ctx.a, @domain)
      run = redeploy(%{ctx | b: Mjolnir.VmId.generate()}, gw)
      assert {:ok, :confirmed, _, [], {:socket, _, _, _}} = run.reply
      assert run.a == :stopped
    end
  end

  defp redeploy(ctx, gw, opts \\ []) do
    [render: Binary.render(gw), ops: Binary.asking(gw)]
    |> Keyword.merge(opts)
    |> then(&Cutover.redeploy(ctx, &1))
  end

  describe "C5b" do
    # The copy is first, so it has the lock and the path (Watch, note 5).
    test "a second copy that owns the path is not believed" do
      dir = Binary.files!(Sim.domain("example.com"))
      copy = Binary.start!(dir)
      gw = Binary.start!(dir)
      assert Binary.log(copy) =~ "serving socket is listening"
      assert Binary.log(gw) =~ "serving socket was not created"

      # Both are signalled, so the copy has the route as well.
      both = fn -> Enum.each([copy, gw], &Binary.hangup/1) end
      never = fn -> flunk("the marker was read") end

      log =
        capture_log(fn ->
          assert {:ok, _, :pending} = publish(gw, reload: both, read_applied: never)
        end)

      assert log =~ "(peer)"
      Binary.eventually(fn -> Binary.answer(copy)["applied"]["hosts"] != [] end)

      # With the copy in the list, the same answers confirm.
      believed = [unit_pids: fn -> {:ok, [copy.pid]} end, reload: both, read_applied: never]

      assert {:ok, _, {:confirmed, _, {:socket, _, _, _}}} =
               publish(gw, [ip: "10.0.0.3"] ++ believed)
    end
  end

  describe "C5f" do
    test "review round 4: a drop-in taken away, checked, and put back" do
      ctx = Cutover.start!()
      dir = Binary.files!(Sim.domain("example.com"))
      hand = Path.join(dir, "gateway.d/hand.toml")
      text = Sim.route("j.example.com", "10.0.0.1:9")
      File.write!(hand, text)
      gw = Binary.start!(dir, gate: true)

      # The domain is at B already, and the row of the app names A.
      Cutover.seed!(ctx, "app", ctx.b, @domain)
      name = Cutover.reconciler!(ctx, render: Binary.render(gw))
      assert {:ok, :confirmed, _, [], {:socket, _, g, _}} = RouteReconciler.publish(name)
      Cutover.seed!(ctx, "app", ctx.a, @domain)

      File.rm!(hand)
      Binary.hold(gw, "reload:built")
      Binary.hangup(gw)
      Binary.await_held("reload:built")

      signals = :counters.new(1, [])
      checks = :counters.new(1, [])

      check = fn call ->
        :counters.add(checks, 1, 1)
        result = Binary.check(gw, call)

        if :counters.get(checks, 1) == 1 do
          File.write!(hand, text)
          Binary.release(gw)
          Binary.eventually(fn -> Binary.generation(gw) == g + 1 end)
          {:ok, body} = result
          live = Binary.answer(gw)["applied"]
          assert live["digest"] == body["digest"]
          refute Enum.any?(live["hosts"], &(&1["fqdn"] == "j.example.com"))
        end

        result
      end

      reload = fn ->
        :counters.add(signals, 1, 1)
        Binary.hangup(gw)
      end

      render = Binary.render(gw) |> Keyword.merge(check: check, reload: reload)
      run = redeploy(ctx, gw, render: render)

      assert {:ok, :confirmed, body, [], {:socket, _, generation, _}} = run.reply
      assert generation == g + 2
      assert :counters.get(signals, 1) == 1
      assert Enum.any?(body["hosts"], &(&1["fqdn"] == "j.example.com"))
      assert run.a == :kept
      assert {:ok, %{route: "pending", route_detail: detail}} = run.result
      assert detail =~ "the route is confirmed; previous VM #{ctx.a} was not stopped (points)"
    end
  end

  # ── The stop of the previous VM ───────────────────────────────────────────

  describe "add-serialised-vm-stop, TB8" do
    @to_a Sim.route("j.example.com", "10.0.0.1:9")

    # A is live, and its row names it.
    defp on_a(opts \\ []) do
      dir = Binary.files!(Sim.domain("example.com") <> Keyword.get(opts, :config, ""))
      ctx = Cutover.start!()
      gw = Binary.start!(dir, gate: true)
      Cutover.seed!(ctx, "app", ctx.a, @domain)
      name = Cutover.reconciler!(ctx, render: Binary.render(gw))
      assert {:ok, :confirmed, _, [], {:socket, _, _, _}} = RouteReconciler.publish(name)
      {ctx, gw, name}
    end

    defp kept_by!(run, ctx, word) do
      assert run.a == :kept
      a = ctx.a

      assert {:ok,
              %{
                route: "pending",
                previous_vm: "kept",
                previous_vm_id: ^a,
                previous_vm_reason: ^word
              }} = run.result
    end

    test "a socket and an unchanged confirmation stop A" do
      {ctx, gw, _} = on_a()
      run = redeploy(ctx, gw)
      assert {:ok, :confirmed, _, [], {:socket, _, _, _}} = run.reply
      assert run.a == :stopped
      refute Map.has_key?(elem(run.result, 1), :route)

      # B is published before its deploy, while the row still names A.
      {ctx, gw, name} = on_a()
      Cutover.seed!(ctx, "app", ctx.b, @domain)
      assert {:ok, :confirmed, _, [], {:socket, _, _, _}} = RouteReconciler.publish(name)
      Cutover.seed!(ctx, "app", ctx.a, @domain)
      run = redeploy(ctx, gw, reconciler: name)
      assert {:ok, :confirmed, _, [], {:unchanged, _, _, _}} = run.reply
      assert run.a == :stopped
      refute Map.has_key?(elem(run.result, 1), :route)
    end

    test "a drop-in to A: `points` when the check has it, `veto` when it is live only" do
      {ctx, gw, _} = on_a()
      hand = Path.join(gw.dir, "gateway.d/hand.toml")
      File.write!(hand, @to_a)
      kept_by!(redeploy(ctx, gw), ctx, "points")

      {ctx, gw, _} = on_a()
      hand = Path.join(gw.dir, "gateway.d/hand.toml")

      later = fn ->
        File.write!(hand, @to_a)
        Binary.load!(gw)
      end

      kept_by!(redeploy(ctx, gw, after_publish: later), ctx, "veto")
    end

    test "a reload held at `reload:built` when the question is asked: `veto`" do
      {ctx, gw, _} = on_a()

      later = fn ->
        Binary.hold(gw, "reload:built")
        Binary.hangup(gw)
        Binary.await_held("reload:built")
      end

      run = redeploy(ctx, gw, after_publish: later)
      Binary.release(gw)
      kept_by!(run, ctx, "veto")
    end

    # TB5, its first case. Wrong: the decision without the samples of the base file.
    test "an install that has read an older base file: `base`, and A serves again" do
      {ctx, gw, _} = on_a(config: @to_a)
      toml = Path.join(gw.dir, "gateway.toml")
      test = self()

      install =
        spawn_link(fn ->
          result =
            Mjolnir.Gateway.Certs.ensure("u.example.com",
              cert: File.read!(Path.join(gw.dir, "static.crt")),
              key: File.read!(Path.join(gw.dir, "static.key")),
              domain: false,
              gateway_toml_path: toml,
              certs_dir: Path.join(gw.dir, "certs"),
              validate_pair: fn _, _ -> :ok end,
              cert_covers: fn _, _ -> :ok end,
              chown: fn _, _, _ -> :ok end,
              check: fn _ -> :ok end,
              reload: fn -> Binary.hangup(gw) end,
              after_read: fn ->
                send(test, :install_read)
                receive(do: (:release -> :ok))
              end
            )

          send(test, {:installed, result})
        end)

      assert_receive :install_read, 5_000
      File.write!(toml, String.replace(File.read!(toml), @to_a, ""))
      kept_by!(redeploy(ctx, gw), ctx, "base")

      to_a? = fn ->
        Enum.any?(Binary.answer(gw)["applied"]["hosts"], &(&1["fqdn"] == "j.example.com"))
      end

      refute to_a?.()
      send(install, :release)
      assert_receive {:installed, {:ok, :installed}}, 5_000
      Binary.eventually(to_a?)
      assert Process.alive?(ctx.vm_a)
    end
  end

  # ── C5h ───────────────────────────────────────────────────────────────────

  @node "ybndrfg8ejkmcpqxot1uwisza345h769ybndrfg8ejkmcpqxot1u"

  # A name of more than 253 bytes, over a suffix of its own.
  defp long do
    label = String.duplicate("l", 60)
    suffix = Enum.join([label, label, label, "example.org"], ".")
    {suffix, Enum.join([label, label], ".")}
  end

  defp mixed do
    {suffix, sub} = long()
    assert byte_size(sub <> "." <> suffix) > 253
    padded = "10.0.0.20:" <> String.duplicate("0", 1_025) <> "80"

    Sim.domain("example.com") <>
      Sim.domain("inner.example.com") <>
      Sim.domain("sites.test", "sites") <>
      Sim.domain(suffix) <>
      block("route", "inner.example.com", "deep", "backend", "10.0.0.21:80") <>
      block("route", suffix, sub, "backend", "10.0.0.22:80") <>
      Sim.route("both.example.com", "10.0.0.23:80") <>
      Sim.alias_of("both.example.com", @node) <>
      Sim.route("twice.example.com", "10.0.0.24:80") <>
      Sim.route("twice.example.com", "10.0.0.24:80") <>
      Sim.route("unixd.example.com", "unix:/tmp/mj-none.sock") <>
      "require_tls = true\n" <>
      Sim.route("padded.example.com", padded) <>
      Sim.route("mapped.example.com", "[::ffff:10.0.0.25]:80")
  end

  # The answer, once more through the checks that it went through, and the head.
  defp passes(gw, answer, previous, questions \\ []) do
    frame = Jason.encode!(answer) <> "\n"

    assert {:ok, %{head: head, answers: answers}} =
             Mjolnir.Gateway.Serving.ask(questions,
               serving: &if(&1 == :lstat, do: :socket, else: {:ok, frame, gw.pid}),
               unit_pids: fn -> {:ok, [gw.pid]} end,
               previous: previous
             )

    if questions != [], do: assert(answers == %{served_alone: true, points_to: false})
    head
  end

  defp block(kind, apex, sub, key, value),
    do: ~s([[#{kind}]]\napex = "#{apex}"\nsubdomain = "#{sub}"\n#{key} = "#{value}"\n)

  describe "C5h" do
    test "a mixed configuration: every answer passes, A is stopped, then a port 0 keeps it" do
      ctx = Cutover.start!()
      dir = Binary.files!(mixed())
      gw = Binary.start!(dir)
      live = Binary.answer(gw)["applied"]

      # The configuration is what the task says.
      assert Enum.any?(live["apexes"], &(&1["fallthrough"] == "sites"))
      assert Enum.any?(live["hosts"], &(byte_size(&1["fqdn"]) > 253))
      assert Enum.any?(live["hosts"], &(byte_size(&1["backend"]) > 1_024))
      assert Enum.any?(live["hosts"], &Map.has_key?(&1, "unix"))
      assert Enum.any?(live["hosts"], &(&1["kind"] == "alias" and not &1["serving"]))
      assert Enum.count(live["hosts"], &(&1["fqdn"] == "twice.example.com")) == 2

      Cutover.seed!(ctx, "app", ctx.a, @domain)
      name = Cutover.reconciler!(ctx, render: Binary.render(gw))

      log =
        capture_log(fn ->
          assert {:ok, :confirmed, _, [], {:socket, _, _, _}} = RouteReconciler.publish(name)

          # This redeploy's questions are forwarded, so that each is seen.
          {publication, asked} = recorded(gw, fn _ -> :ok end)
          {stop, before_stop} = recorded(gw, fn _ -> :ok end)

          run =
            redeploy(ctx, gw,
              render: Binary.render(gw) |> Keyword.merge(serving: publication),
              ops: Binary.asking(gw) |> Keyword.merge(serving: stop)
            )

          assert {:ok, :confirmed, _, [], {:socket, instance, generation, digest}} = run.reply
          assert run.a == :stopped
          refute Map.has_key?(elem(run.result, 1), :route)

          # A0, the note, and the round that confirmed. Each passes D7 and D16.
          assert [first, note | rounds] = asked.()
          first = passes(gw, first, nil)
          assert {first.started, first.finished} == {generation - 1, generation - 1}
          note = passes(gw, note, first)
          assert note == first
          last = passes(gw, List.last(rounds), note)
          assert {last.generation, last.finished, last.digest} == {generation, generation, digest}

          # One question before the stop, and it passes and lets A go.
          assert [veto] = before_stop.()
          evidence = %{instance: instance, generation: generation, digest: digest}
          questions = [served_alone: {@domain, "10.0.0.2", 3000}, points_to: Cutover.ip_a()]
          assert passes(gw, veto, evidence, questions) == last

          # The first question passes too: a second pass is unchanged.
          assert {:ok, :confirmed, _, [], {:unchanged, _, _, _}} = RouteReconciler.publish(name)
        end)

      refute log =~ "veto kept"
      refute log =~ "not confirmed"
      refute log =~ "outside a budget"

      # An unrelated route to port 0, as under `off`.
      File.write!(
        Path.join(dir, "gateway.d/hand.toml"),
        Sim.route("zero.example.com", "10.0.0.30:0")
      )

      for {mode, i} <- [{[], 1}, {[gateway_serving_query: :off], 2}] do
        id = Mjolnir.VmId.generate()
        {:ok, vm} = Mjolnir.Test.StandInVm.start(id, Cutover.ip_a())
        on_exit(fn -> Process.exit(vm, :kill) end)
        ctx = %{ctx | a: id, vm_a: vm, b: Mjolnir.VmId.generate()}
        Cutover.seed!(ctx, "app", ctx.a, @domain)

        run =
          redeploy(ctx, gw,
            render: Binary.render(gw) ++ mode,
            ops: Binary.asking(gw) ++ mode
          )

        if i == 1,
          do: assert({:ok, :confirmed, _, [], {:socket, _, _, _}} = run.reply),
          else: assert({:ok, :confirmed, %{}} = run.reply)

        assert run.a == :kept
        assert {:ok, %{route: "pending", route_detail: detail}} = run.result
        assert detail =~ "previous VM #{ctx.a} was not stopped (points) and may still be running"
      end

      # The answer has the port, and was accepted.
      assert Enum.any?(Binary.answer(gw)["applied"]["hosts"], &(&1["tcp"]["port"] == 0))
    end
  end

  describe "D2 and D9" do
    # The gateway writes a mapped address dotted. Its scope has to survive that.
    test "a mapped address keeps its scope from the file to the question" do
      for {scope, points} <- [{"%3", true}, {"", false}] do
        other = Sim.route("other.example.com", "[::ffff:10.0.0.30#{scope}]:80")
        gw = Binary.start!(Binary.files!(Sim.domain("example.com") <> other))

        assert {:ok, %{answers: answers}} =
                 Mjolnir.Gateway.Serving.ask([points_to: "10.0.0.1"], Binary.asking(gw))

        assert [%{"tcp" => tcp}] = Binary.answer(gw)["applied"]["hosts"]
        assert {scope, tcp["ip"], answers.points_to} == {scope, "10.0.0.30", points}
      end
    end
  end

  describe "C6" do
    test "a gateway without a socket is confirmed by the marker" do
      ctx = Cutover.start!()
      gw = Binary.start!(Binary.files!(Sim.domain("example.com")), socket: false)
      assert Binary.log(gw) =~ "serving socket was not created"
      refute File.exists?(gw.socket)
      Cutover.seed!(ctx, "app", ctx.a, @domain)

      log = capture_log(fn -> send(self(), {:run, redeploy(ctx, gw)}) end)
      assert_received {:run, run}
      assert log =~ "serving socket absent at #{gw.socket}; confirming by inference"
      assert {:ok, :confirmed, %{} = body} = run.reply
      assert body["digest"] == String.trim(File.read!(Path.join(gw.state, "applied-config")))
      assert run.a == :stopped
    end

    test "under off the socket in its place is not connected to" do
      ctx = Cutover.start!()
      gw = Binary.start!(Binary.files!(Sim.domain("example.com")))
      assert [%{"v" => 1}] = [Binary.answer(gw)]
      Cutover.seed!(ctx, "app", ctx.a, @domain)

      # The list is read before a connection, and the peer right after it.
      parent = self()

      seen = fn answer ->
        send(parent, :asked)
        answer
      end

      asked = [
        gateway_serving_query: :off,
        unit_pids: fn -> seen.({:ok, [gw.pid]}) end,
        peer_pid: fn _ -> seen.({:ok, gw.pid}) end
      ]

      run =
        redeploy(ctx, gw,
          render: Keyword.merge(Binary.render(gw), asked),
          ops: Keyword.merge(Binary.asking(gw), asked)
        )

      assert {:ok, :confirmed, %{}} = run.reply
      assert run.a == :stopped
      refute_received :asked
    end
  end
end
