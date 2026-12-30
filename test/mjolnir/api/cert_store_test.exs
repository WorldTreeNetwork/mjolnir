defmodule Mjolnir.API.CertStoreTest do
  @moduledoc """
  Certificates through the router for a name on the allow-list, and the old path
  for every other name (`add-one-certificate-store`, D1, D7, D8), against the
  simulated gateway. The names in brackets are the TC lines of the change.
  """

  use ExUnit.Case, async: false

  import ExUnit.CaptureLog

  alias Mjolnir.API.Certs
  alias Mjolnir.Gateway.{CertRequests, CertSupervisor, Config, Serving}
  alias Mjolnir.Test.CertSim, as: Sim
  alias Mjolnir.Test.{GatewaySim, OldCertPath}

  @shop "shop.example.com"
  @blog "blog.example.com"
  @other "other.example.com"
  @march ~U[2027-03-01 00:00:00Z]

  setup do
    # How long a message may take, which is no part of any test.
    patience = Application.fetch_env!(:ex_unit, :assert_receive_timeout)
    Application.put_env(:ex_unit, :assert_receive_timeout, 15_000)
    on_exit(fn -> Application.put_env(:ex_unit, :assert_receive_timeout, patience) end)

    Sim.take_over!()
    sim = Sim.start!()
    issued = Application.fetch_env(:mjolnir, :cert_issue_out_dir)
    Application.put_env(:mjolnir, :cert_issue_out_dir, Path.join(sim.dir, "issued"))

    on_exit(fn ->
      case issued do
        {:ok, value} -> Application.put_env(:mjolnir, :cert_issue_out_dir, value)
        :error -> Application.delete_env(:mjolnir, :cert_issue_out_dir)
      end
    end)

    {:ok, sim: sim}
  end

  # ── The stand ──────────────────────────────────────────────────────────────

  # The app at `@shop` and the site at `@blog`, with the store's effects on `sim`.
  defp stand(sim, allow, opts \\ [], fun) do
    OldCertPath.isolated(fn dir ->
      Sim.start_requests!(sim, allow, Keyword.merge([intervals: [reload_gap: 0]], opts))
      CertRequests.observe()
      Sim.clear(sim)
      stand_in(sim)
      fun.(dir)
    end)
  after
    Process.delete(:mjolnir_cert_store_ops)
    stop_supervised(CertRequests)
    CertRequests.forget()
  end

  defp stand_in(sim, more \\ %{}) do
    {read, advance} = Sim.clock()

    Process.put(
      :mjolnir_cert_store_ops,
      Map.merge(
        %{
          classify: classify(sim),
          ask: &Serving.ask(&1, &2 ++ Sim.serving(sim)),
          now: read,
          sleep: fn ms ->
            CertRequests.observe()
            advance.(ms)
          end
        },
        more
      )
    )

    {read, advance}
  end

  # What `config classify --json` prints, with the declaration of the simulation.
  defp classify(sim, changes \\ %{}) do
    test = self()

    fn host ->
      Config.classify_declared(host,
        runner: fn ["config", "classify", "--json", ^host, "--config", _] ->
          send(test, {:classified, host})

          declared =
            case Sim.get(sim, :base)[host] do
              {issuer, by} -> %{"issuer" => issuer, "declared_by" => by}
              nil -> nil
            end

          body = %{
            "version" => 1,
            "host" => host,
            "class" => "parked",
            "http01" => true,
            "declared" => declared
          }

          {:ok, Jason.encode!(Map.merge(body, changes)), "", 0}
        end
      )
    end
  end

  defp issue(host) do
    conn = OldCertPath.request(:post, "/api/certs/issue", %{fqdn: host})
    {conn.status, Jason.decode!(conn.resp_body)}
  end

  defp get(path) do
    conn = OldCertPath.request(:get, path)
    {conn.status, Jason.decode!(conn.resp_body)}
  end

  defp set_domain(host) do
    conn = OldCertPath.request(:put, "/api/apps/oldpath-app/domain", %{fqdn: host})
    {conn.status, Jason.decode!(conn.resp_body)}
  end

  defp our_app do
    {200, %{"apps" => apps}} = get("/api/apps")
    Enum.find(apps, &(&1["app_name"] == "oldpath-app"))
  end

  defp calls, do: Enum.reverse(Process.get(:old_path_calls))

  # The issuer: at the `n`th look after now it stores the certificate.
  defp store_at(sim, name, n) do
    seen = :counters.new(1, [])

    Sim.set(sim,
      before_answer: fn host ->
        if host == name do
          :counters.add(seen, 1, 1)
          if :counters.get(seen, 1) == n, do: Sim.store(sim, name)
        end
      end
    )
  end

  # The paths that `fun` and the process of the requests hand to `:file`.
  defp files_of(fun) do
    test = self()
    tracer = spawn_link(fn -> collect([]) end)
    pids = [test | List.wrap(Process.whereis(CertRequests))]
    for pid <- pids, do: :erlang.trace(pid, true, [:call, :set_on_spawn, {:tracer, tracer}])
    {:module, :file} = Code.ensure_loaded(:file)
    :erlang.trace_pattern({:file, :_, :_}, true, [])

    try do
      fun.()
    after
      for pid <- pids, do: :erlang.trace(pid, false, [:call, :set_on_spawn])
      :erlang.trace_pattern({:file, :_, :_}, false, [])
    end

    ref = :erlang.trace_delivered(:all)
    assert_receive {:trace_delivered, :all, ^ref}
    send(tracer, {:paths, test})
    assert_receive {:paths, paths}
    paths
  end

  defp collect(paths) do
    receive do
      {:trace, _, :call, {:file, _, args}} ->
        collect(for(a <- args, is_binary(a) or is_list(a), do: inspect(a)) ++ paths)

      {:paths, from} ->
        send(from, {:paths, paths})
    end
  end

  # ── A name that is not on the list ─────────────────────────────────────────

  describe "the old path" do
    # Every use of the gateway's socket is told to the test. What the question
    # raises stays in the bounded process and would look like no answer.
    setup do
      test = self()

      Application.put_env(:mjolnir, :gateway_serving, fn what ->
        send(test, {:asked, what})
        raise "asked"
      end)

      on_exit(fn -> Application.delete_env(:mjolnir, :gateway_serving) end)
    end

    # Each case on its own: its result, and what was asked and read in it.
    defp each_case(fun) do
      for {name, recorded} <- OldCertPath.recorded() do
        run = Map.fetch!(OldCertPath.cases(), name)
        read = files_of(fn -> send(self(), {:result, OldCertPath.isolated(run)}) end)
        assert_received {:result, now}
        assert {name, now} == {name, recorded}
        refute Enum.any?(read, &(&1 =~ "cert-requests")), name
        fun.(name, asked([]), read)
      end

      assert map_size(OldCertPath.cases()) == map_size(OldCertPath.recorded())
    end

    defp asked(all) do
      receive do
        {:asked, what} -> asked([what | all])
      after
        0 -> all
      end
    end

    test "with an empty list, every answer is that of 980bce60 [TC33, TC45]", %{sim: sim} do
      Sim.start_requests!(sim, "", serving: [])
      # That the process has no part in it.
      :sys.suspend(CertRequests)

      each_case(fn name, asked, read ->
        assert {name, asked} == {name, []}
        if name == "list", do: assert(Enum.any?(read, &(&1 =~ "gateway.toml")))
      end)

      :sys.resume(CertRequests)
      assert CertRequests.observe().state == :dormant
      assert asked([]) == []
      assert Sim.events(sim) == []
      refute File.exists?(sim.path)
    end

    # In the place of a process that is not there: a call to it is told.
    defp nobody! do
      test = self()

      pid =
        spawn_link(fn ->
          Process.register(self(), CertRequests)
          send(test, :nobody)
          tell(test)
        end)

      assert_receive :nobody
      pid
    end

    defp tell(test) do
      receive do
        :stop ->
          :ok

        message ->
          send(test, {:asked, message})
          tell(test)
      end
    end

    test "so it is when the process never comes up [TC33, TC45, TC60]", %{sim: sim} do
      Process.flag(:trap_exit, true)

      for options <- [[intervals: :none], [intervals: :none, serving: []]] do
        CertRequests.forget()

        capture_log(fn ->
          Sim.start_in_vain!(Sim.options(sim, "", options))
        end)

        assert Process.whereis(CertRequests) == nil
        pid = nobody!()
        each_case(fn name, asked, _read -> assert {name, asked} == {name, []} end)
        # An `http-01` apex over the name is no question to anybody here.
        Sim.set(sim, base: %{@shop => {"http-01", "domain"}})

        assert OldCertPath.isolated(OldCertPath.cases()["issue app"]) ==
                 OldCertPath.recorded()["issue app"]

        assert asked([]) == []
        assert Sim.events(sim) == []
        send(pid, :stop)
        wait_until(fn -> Process.whereis(CertRequests) == nil end)
      end
    end

    # The controller serves while its first look is out. Whatever would start the
    # one-shot is refused, and every other answer is the one of that release.
    test "but for an issue while the first look is out [TC45, TC62]", %{sim: sim} do
      {stat, shut} = gate(:stat, &File.stat/1)
      shut.(true)
      options = Sim.options(sim, "", serving: [], fs: [stat: stat], read_wait: 60_000)
      start_supervised!({CertSupervisor, [name: nil] ++ options})
      assert_receive {:stat, held}

      for {name, recorded} <- OldCertPath.recorded(), not String.starts_with?(name, "renew") do
        now = OldCertPath.isolated(Map.fetch!(OldCertPath.cases(), name))

        if recorded["calls"] == [] do
          assert {name, now} == {name, recorded}
        else
          assert {name, now["status"], now["calls"]} == {name, 503, []}

          assert now["body"] == %{
                   "error" => "certificate_requests_unresolved",
                   "reason" => "not_read",
                   "detail" => "the requests file has not been read, or cannot be"
                 }
        end
      end

      shut.(false)
      send(held, :go)
      assert CertRequests.claims(60_000) == %{}
      each_case(fn name, asked, _read -> assert {name, asked} == {name, []} end)
      assert Sim.events(sim) == []
    end

    test "and a name of the list is refused so while the first look is out [TC62]", %{sim: sim} do
      setting = Application.fetch_env!(:mjolnir, :cert_store_names)
      Application.put_env(:mjolnir, :cert_store_names, @shop)
      on_exit(fn -> Application.put_env(:mjolnir, :cert_store_names, setting) end)
      {stat, shut} = gate(:stat, &File.stat/1)
      shut.(true)
      options = Sim.options(sim, [@shop], fs: [stat: stat], read_wait: 60_000)
      start_supervised!({CertSupervisor, [name: nil] ++ options})
      assert_receive {:stat, held}

      OldCertPath.isolated(fn _ ->
        stand_in(sim)

        for name <- [@shop, @blog] do
          assert {503, %{"error" => "certificate_requests_unresolved"} = body} = issue(name)
          assert body["reason"] == "not_read"
        end

        assert calls() == []
        refute_received {:classified, _}
      end)

      shut.(false)
      send(held, :go)
      wait_until(fn -> CertRequests.unresolved() == nil end)
    end

    test "so it is while a restart looks at the path [TC62]", %{sim: sim} do
      {stat, shut} = gate(:stat, &File.stat/1)
      Sim.start_requests!(sim, "", serving: [], fs: [stat: stat], read_wait: 60_000)
      shut.(true)
      Process.exit(Process.whereis(CertRequests), :kill)
      assert_receive {:stat, held}
      each_case(fn name, asked, _read -> assert {name, asked} == {name, []} end)
      shut.(false)
      send(held, {:go, {:error, :enoent}})
      wait_until(fn -> Process.whereis(CertRequests) end)
      assert CertRequests.status().value == :dormant
      assert {200, _} = OldCertPath.isolated(fn _ -> issue(@shop) end)
    end

    test "with a list that holds other names, so are the calls and the bodies [TC32]", %{sim: sim} do
      Sim.start_requests!(sim, ["listed.example.com"])
      CertRequests.observe()
      Sim.clear(sim)
      test = self()

      Process.put(:mjolnir_cert_store_ops, %{
        ask: fn questions, _ ->
          send(test, {:asked, questions})
          {:ok, %{answers: %{names: %{"listed.example.com" => %{stored: nil}}}}}
        end,
        classify: fn _ -> flunk("classified") end,
        request: fn _, _ -> flunk("requested") end
      })

      :sys.suspend(CertRequests)

      each_case(fn name, asked, _read ->
        # The one question that a list with names adds, and to the inventory only.
        expected = if name == "list", do: [[names: ["listed.example.com"]]], else: []
        assert {name, asked} == {name, expected}
      end)

      :sys.resume(CertRequests)

      assert OldCertPath.recorded()["issue app"]["base"] =~
               "[[cert]]\nhost = \"shop.example.com\""

      assert Sim.events(sim) == []
      refute File.exists?(sim.path)
    end

    test "the renewal does not look at the list [TC32]", %{sim: sim} do
      stand(sim, [@shop], fn dir ->
        OldCertPath.block!(dir, @shop)

        assert {:ok, %{fqdn: @shop, status: :installed}} =
                 Certs.renew_due(now: ~U[2027-03-01 00:00:00Z])

        assert ["issue_cmd", @shop] in calls()
      end)
    end
  end

  # ── The refusal in the old path (C11) ──────────────────────────────────────

  describe "a claimed name" do
    test "off the list is refused by the one-shot issue [TC42, TC44]", %{sim: sim} do
      stand(sim, [@shop], fn _ ->
        {:ok, :added} = CertRequests.request(@shop, info())
        Sim.restart_requests!(sim, "", intervals: [reload_gap: 0])
        CertRequests.observe()
        before = File.read!(sim.path)

        assert {409, %{"error" => "name_has_certificate_request", "state" => "requested"} = body} =
                 issue(@shop)

        assert body["fqdn"] == @shop
        assert body["detail"] =~ "CertRequests.withdraw/1"
        assert {200, %{"status" => "installed"}} = issue(@blog)
        assert Enum.map(calls(), &hd/1) == ["issue_cmd", "ensure", "gateway reload"]
        assert File.read!(sim.path) == before

        # Today's check, and no word of the gateway.
        assert our_app()["cert_present"] == false
        refute is_map_key(our_app(), "cert_state")

        # The process goes on.
        Sim.clear(sim)

        assert %{state: :active, acknowledged: {:yes, _}, requested_count: 1} =
                 CertRequests.observe()

        assert Sim.count(sim, :ask) == 1

        Sim.set(sim, running: [@shop])
        assert CertRequests.withdraw(@shop, 500) == :pending
        assert {409, %{"state" => "withdrawing"}} = issue(@shop)
      end)
    end

    test "is left out of the renewal, and the next one is taken [TC45]", %{sim: sim} do
      now = ~U[2027-03-01 00:00:00Z]

      certs = [
        %{host: @shop, not_after: "Mar  2 12:00:00 2027 GMT"},
        %{host: @blog, not_after: "Mar  5 12:00:00 2027 GMT"}
      ]

      stand(sim, [@shop], fn _ ->
        ops = Map.put(Process.get(:mjolnir_cert_ops), :list_certs, fn -> {:ok, certs} end)
        Process.put(:mjolnir_cert_ops, ops)
        {:ok, :added} = CertRequests.request(@shop, info())

        log = capture_log(fn -> assert {:ok, %{fqdn: @blog}} = Certs.renew_due(now: now) end)
        assert [_, _] = String.split(log, "has a certificate request")
        assert log =~ ~r/\[error\] cert renew: #{@shop}/

        only = Map.put(ops, :list_certs, fn -> {:ok, [hd(certs)]} end)
        Process.put(:mjolnir_cert_ops, only)
        capture_log(fn -> assert {:ok, :none} = Certs.renew_due(now: now) end)
        capture_log(fn -> assert Certs.renew_due!(now: now) == :none end)

        # Without the process, from what it published.
        :ok = stop_supervised(CertRequests)
        assert {409, %{"state" => "requested"}} = issue_off_list(@shop)
        assert {200, _} = issue(@blog)
      end)
    end

    # The published list still names it, so the old path is entered by hand.
    defp issue_off_list(host) do
      assert {:error, {:name_has_certificate_request, state}} = Certs.issue(host)
      {409, %{"state" => Atom.to_string(state)}}
    end

    test "is released by a complete withdrawal [TC46]", %{sim: sim} do
      stand(sim, [@shop], fn _ ->
        {:ok, :added} = CertRequests.request(@shop, info())
        CertRequests.observe()
        Sim.store(sim, @shop)
        withdraw!(@shop)

        # On the list, the directory in the store refuses it until it is gone.
        assert {409, %{"error" => "name_has_stored_directory"}} = issue(@shop)
        Sim.set(sim, stored: %{}, attempts: %{})
        store_at(sim, @shop, 4)
        assert {200, %{"status" => "installed"}} = issue(@shop)
        withdraw!(@shop)
        assert calls() == []

        Sim.restart_requests!(sim, "")
        CertRequests.status()
        assert {200, %{"status" => "installed"}} = issue(@shop)
        assert ["issue_cmd", @shop] in calls()
      end)
    end

    test "outranked, its block is renewed after the withdrawal [TC50]", %{sim: sim} do
      now = ~U[2027-03-01 00:00:00Z]

      stand(sim, [@shop], fn dir ->
        {:ok, :added} = CertRequests.request(@shop, info())
        OldCertPath.block!(dir, @shop)
        Sim.set(sim, base: %{@shop => {"manual", "cert"}})
        assert CertRequests.observe().outranked == [@shop]
        assert capture_log(fn -> assert Certs.renew_due(now: now) == {:ok, :none} end) =~ @shop
        withdraw!(@shop)
        assert {:ok, %{fqdn: @shop}} = Certs.renew_due(now: now)
      end)
    end

    test "outranked and withdrawn, its next call follows the declaration [TC57]", %{sim: sim} do
      stand(sim, [@shop], fn _ ->
        hold!(sim)
        assert %{outranked: [], claimed: [{@shop, :withdrawing}]} = CertRequests.status()
        assert CertRequests.status().base_held == [{@shop, "http-01", "domain"}]
        before = File.read!(sim.path)
        Sim.clear(sim)

        # Not `name_has_stored_directory`: nothing is admitted for it.
        assert {202, %{"status" => "pending"}} = issue(@shop)
        Sim.store(sim, @shop)
        assert {200, %{"status" => "unchanged"}} = issue(@shop)
        assert File.read!(sim.path) == before
        assert CertRequests.list() == []
        assert Sim.count(sim, :reload) == 0
        assert calls() == []
      end)
    end

    defp refused_as_claimed!(host, state) do
      assert {409, %{"error" => "name_has_certificate_request", "state" => ^state}} = issue(host)
      assert calls() == []
    end

    test "is refused by the old path until the base configuration leaves it [TC58, TC59]",
         %{sim: sim} do
      base = %{@shop => {"http-01", "domain"}}

      for left <- [%{}, base, %{@shop => {"manual", "cert"}}] do
        Sim.set(sim, base: base, states: %{@shop => "running"}, running: [])
        File.write!(sim.path, ~s({"version":1,"names":[],"withdrawing":["#{@shop}"]}))

        stand(sim, "", fn dir ->
          for {base, running} <- [{base, []}, {%{}, [{@shop, "domain"}]}] do
            Sim.set(sim, base: base, running: running)
            assert CertRequests.observe().withdrawing == [{@shop, :turn_running}]
            assert CertRequests.withdraw(@shop, 50) == :pending
            refused_as_claimed!(@shop, "withdrawing")
          end

          Sim.set(sim, base: left, running: [], states: %{})
          CertRequests.observe()

          case left do
            ^base ->
              refused_as_claimed!(@shop, "withdrawing")

            left when left == %{} ->
              assert {200, %{"status" => "installed"}} = issue(@shop)
              assert ["issue_cmd", @shop] in calls()

            # The block that took the name over is renewed again.
            _ ->
              OldCertPath.block!(dir, @shop)
              assert {:ok, %{fqdn: @shop}} = Certs.renew_due(now: @march)
          end
        end)
      end
    end

    # What `real` does, unless the gate is shut. Then it waits for the test, which
    # sends `{:go, result}`, or `:go` for the result of `real`.
    defp gate(name, real) do
      test = self()
      shut = :atomics.new(1, [])

      fun = fn path ->
        if :atomics.get(shut, 1) == 1 do
          ref = Process.monitor(test)
          send(test, {name, self()})

          receive do
            :go -> real.(path)
            {:go, result} -> result
            {:DOWN, ^ref, _, _, _} -> {:error, :eio}
          end
        else
          real.(path)
        end
      end

      {fun, &:atomics.put(shut, 1, if(&1, do: 1, else: 0))}
    end

    test "is refused at each step from the idle answer to the last sync [TC58]", %{sim: sim} do
      base = %{@shop => {"http-01", "domain"}}
      File.write!(sim.path, ~s({"version":1,"names":[],"withdrawing":["#{@shop}"]}))
      {sync_dir, shut} = gate(:sync, fn _ -> :ok end)
      Sim.set(sim, base: base)
      test = self()

      stand(sim, "", [fs: [sync_dir: sync_dir]], fn _ ->
        before = File.read!(sim.path)

        # The answer says idle, and the order starts before the answer is used.
        for held? <- [false, true] do
          Sim.set(sim,
            states: %{},
            answer: fn idle ->
              Sim.set(sim, states: %{@shop => "running"})

              if held? do
                send(test, {:reply, self()})
                receive do: (:go -> :ok)
              end

              idle
            end
          )

          waiting = Task.async(fn -> CertRequests.withdraw(@shop) end)

          if held? do
            assert_receive {:reply, reply}
            refused_as_claimed!(@shop, "withdrawing")
            send(reply, :go)
          end

          assert Task.await(waiting) == :base_held
          Sim.set(sim, answer: nil)
          refused_as_claimed!(@shop, "withdrawing")
          assert File.read!(sim.path) == before
        end

        # The turn ends, the declaration is gone, and the last sync is held.
        Sim.set(sim, base: %{}, states: %{})
        shut.(true)

        log =
          capture_log(fn ->
            observing = Task.async(fn -> CertRequests.observe() end)
            assert_receive {:sync, held}
            assert Jason.decode!(File.read!(sim.path))["withdrawing"] == []
            assert CertRequests.claim(@shop) == :withdrawing
            refused_as_claimed!(@shop, "withdrawing")
            shut.(false)
            send(held, {:go, {:error, :eio}})
            assert Task.await(observing).withdrawing == [{@shop, :durability}]
            refused_as_claimed!(@shop, "withdrawing")
          end)

        assert log =~ "its directory not synced"
        CertRequests.observe()
        assert {200, %{"status" => "installed"}} = issue(@shop)
      end)
    end

    # A post for each name, and a run of the renewal with two blocks that are due.
    defp nothing_issued!(reason, names \\ [@shop, @blog]) do
      unresolved = {:unresolved, reason}
      reason = Atom.to_string(reason)
      before = calls()
      claims = Enum.map(names, &CertRequests.claim/1)

      for name <- names do
        assert {503, %{"error" => "certificate_requests_unresolved", "reason" => ^reason} = body} =
                 issue(name)

        assert Enum.sort(Map.keys(body)) == ["detail", "error", "reason"]
      end

      # Where there is no value, none is on its way.
      opts = [now: @march, first_wait: 0]

      for run <- [
            fn -> assert Certs.renew_due(opts) == {:error, unresolved} end,
            # The unit of the timer fails by this, and shows the reason.
            fn ->
              error = assert_raise RuntimeError, fn -> Certs.renew_due!(opts) end
              assert error.message == "cert renewal failed: #{inspect(unresolved)}"
            end
          ] do
        log = capture_log(run)
        assert [_, _] = String.split(log, "[error]")
        assert log =~ "cert renew: nothing is renewed, the certificate requests are unresolved"
      end

      assert calls() == before
      assert Enum.map(names, &CertRequests.claim/1) == claims
    end

    defp issued_again!(renewed) do
      assert CertRequests.status().value == :resolved
      assert {:ok, %{fqdn: ^renewed}} = Certs.renew_due(now: @march)
      assert {200, %{"status" => "installed"}} = issue(@blog)
    end

    test "or any other is refused until the file is read and synced [TC60]", %{sim: sim} do
      for warm? <- [true, false], last <- [:go, {:go, {:error, :eio}}] do
        OldCertPath.isolated(fn dir ->
          for name <- [@shop, @other], do: OldCertPath.block!(dir, name)

          # The file omits `@shop`, and the process before may have known of it.
          File.write!(sim.path, ~s({"version":1,"names":[{"name":"kept.example.com"}]}))

          if warm? do
            Sim.start_requests!(sim, "")
            assert CertRequests.status().value == :resolved
            stop_supervised!(CertRequests)
            claims = %{@shop => :withdrawing, "gone.example.com" => :requested}
            Sim.rewrite!(&%{&1 | claims: claims, releasing: [@shop]})
          else
            CertRequests.forget()
          end

          kept! = fn ->
            if warm? do
              value = Sim.value()
              assert value.claims[@shop] == :withdrawing
              assert value.claims["gone.example.com"] == :requested
              assert value.releasing == [@shop]
            end
          end

          {stat, shut_stat} = gate(:stat, &File.stat/1)
          bad = :atomics.new(1, [])

          real = fn _ -> if :atomics.get(bad, 1) == 1, do: {:error, :eio}, else: :ok end
          {sync, shut_sync} = gate(:sync, real)
          # The look before the process passes, and the process's own does not.
          looks = :counters.new(1, [])

          stat = fn path ->
            :counters.add(looks, 1, 1)
            shut_stat.(:counters.get(looks, 1) == 2)
            stat.(path)
          end

          shut_sync.(true)

          # The test holds the read for as long as its calls take, so the bound of a
          # read is no part of it: this one is as long as a test may be.
          capture_log(fn ->
            Sim.start_requests!(sim, "", fs: [stat: stat, sync_file: sync], read_wait: 60_000)
          end)

          assert_receive {:stat, held}
          nothing_issued!(:not_read)
          kept!.()
          send(held, :go)

          assert_receive {:sync, held}
          nothing_issued!(:not_durable)
          kept!.()

          if last != :go do
            send(held, last)
            # The gate goes, and each repair from here on fails as this one did.
            :atomics.put(bad, 1, 1)
            shut_sync.(false)
            assert %{durability: :owed} = CertRequests.observe()
            nothing_issued!(:not_durable)
            kept!.()
            if warm?, do: assert({@shop, :durability} in CertRequests.status().withdrawing)
            if warm?, do: assert(CertRequests.withdraw(@shop, 50) == :pending)
          end

          shut_sync.(false)
          :atomics.put(bad, 1, 0)
          if last == :go, do: send(held, :go), else: CertRequests.observe()
          issued_again!(@shop)
          stop_supervised!(CertRequests)
          CertRequests.forget()
        end)
      end
    end

    test "or any other is refused when the file is no list, or the look fails [TC60, TC62]",
         %{sim: sim} do
      Process.flag(:trap_exit, true)

      OldCertPath.isolated(fn dir ->
        for name <- [@shop, @other], do: OldCertPath.block!(dir, name)

        # No value at all, for a name of the list and for one off it.
        stand_in(sim)
        nothing_issued!(:not_read)
        assert {CertRequests.allow_list(), CertRequests.listed?(@shop)} == {[], false}

        capture_log(fn ->
          # The path is there, or may be, and the process does not come up.
          for {present?, stat} <- [
                {true, &File.stat/1},
                {false, fn _ -> {:error, :eacces} end}
              ] do
            if present?, do: File.write!(sim.path, "{}"), else: File.rm!(sim.path)
            CertRequests.forget()
            Sim.start_in_vain!(Sim.options(sim, "", intervals: :none, fs: [stat: stat]))
            nothing_issued!(:not_read)
          end

          File.write!(sim.path, "broken")

          for allow <- ["", @shop] do
            Sim.start_requests!(sim, allow)
            CertRequests.observe()
            nothing_issued!(:unreadable)
            stop_supervised!(CertRequests)
          end

          # A look that does not return.
          File.rm!(sim.path)
          CertRequests.forget()
          {stat, shut} = gate(:stat, &File.stat/1)
          shut.(true)
          Sim.start_requests!(sim, "", fs: [stat: stat], read_wait: 50)
          assert_receive {:stat, held}
          # Its own first look has logged its error.
          assert CertRequests.status().state == {:fault, "timeout"}
          nothing_issued!(:not_read)
          shut.(false)
          send(held, {:go, {:error, :eio}})
          assert CertRequests.observe().value == :dormant
        end)

        assert {200, _} = issue(@shop)
      end)
    end

    # `@shop` is on the list. `@blog` is claimed, or never had a request.
    test "or any other is refused when the record of the names is lost, or damaged [TC72]",
         %{sim: sim} do
      details = %{
        lost: "the record of the requested names was lost while the controller ran",
        unreadable: "the requests file is no valid list"
      }

      for reason <- [:lost, :unreadable], claimed <- [@blog, "gone.example.com"] do
        OldCertPath.isolated(fn dir ->
          for name <- [@shop, @other], do: OldCertPath.block!(dir, name)
          File.write!(sim.path, ~s({"version":1,"names":[{"name":"#{claimed}"}]}))
          Sim.start_requests!(sim, [@shop])
          assert %{value: :resolved, claimed: claims} = CertRequests.status()
          assert claims == [{claimed, :requested}]
          stop_supervised!(CertRequests)
          if reason == :lost, do: File.rm!(sim.path), else: File.write!(sim.path, "broken")
          left = File.read(sim.path)

          capture_log(fn ->
            Sim.start_requests!(sim, [@shop])
            stand_in(sim)
            CertRequests.observe()
            nothing_issued!(reason)

            for name <- [@shop, @blog],
                do: assert(elem(issue(name), 1)["detail"] == details[reason])

            refute_received {:classified, _}

            assert {:error, _} = CertRequests.request(@shop, info())
            assert {:error, _} = CertRequests.withdraw(claimed)

            assert %{state: {:fault, _}, value: {:unresolved, ^reason}, claimed: ^claims} =
                     CertRequests.status()
          end)

          assert File.read(sim.path) == left
          assert calls() == []
          stop_supervised!(CertRequests)
          CertRequests.forget()
          File.rm(sim.path)
        end)
      end
    end

    test "on the list, with no file and nothing published, writes the first one [TC72]",
         %{sim: sim} do
      stand(sim, [@shop], fn _ ->
        assert CertRequests.status().value == :resolved
        refute File.exists?(sim.path)
        store_at(sim, @shop, 4)
        assert {200, %{"status" => "installed"}} = issue(@shop)
        assert Sim.on_disk(sim) == [@shop]
      end)
    end

    test "that the file omits is new only after the sync [TC65]", %{sim: sim} do
      File.write!(sim.path, ~s({"version":1,"names":[]}))
      Sim.load(sim)
      good = :atomics.new(1, [])
      sync = fn _ -> if :atomics.get(good, 1) == 1, do: :ok, else: {:error, :eio} end

      capture_log(fn ->
        stand(sim, [@shop], [fs: [sync_file: sync]], fn _ ->
          before = File.read!(sim.path)
          nothing_issued!(:not_durable)
          CertRequests.observe()
          nothing_issued!(:not_durable)
          assert CertRequests.withdraw(@shop, 50) == {:error, :unresolved}
          assert %{value: {:unresolved, :not_durable}, requested: []} = CertRequests.status()
          assert File.read!(sim.path) == before

          :atomics.put(good, 1, 1)
          CertRequests.observe()
          store_at(sim, @shop, 4)
          assert {200, %{"status" => "installed"}} = issue(@shop)
          assert Sim.on_disk(sim) == [@shop]
          assert calls() == []
        end)
      end)
    end

    # The value is resolved between the choice of the path and the issue. The hooks
    # are those of the lookup on either path.
    test "on the list stays on its path when the value is resolved during the call", %{sim: sim} do
      setting = Application.fetch_env(:mjolnir, :cert_store_names)
      Application.put_env(:mjolnir, :cert_store_names, @shop)

      on_exit(fn ->
        with {:ok, value} <- setting,
             do: Application.put_env(:mjolnir, :cert_store_names, value),
             else: (:error -> Application.delete_env(:mjolnir, :cert_store_names))
      end)

      for before <- [:unresolved, :missing] do
        good = :atomics.new(1, [])
        sync = fn _ -> if :atomics.get(good, 1) == 1, do: :ok, else: {:error, :eio} end
        File.write!(sim.path, ~s({"version":1,"names":[]}))
        Sim.load(sim)

        capture_log(fn ->
          stand(sim, [@shop], [fs: [sync_file: sync]], fn _ ->
            if before == :missing, do: CertRequests.forget()
            assert CertRequests.unresolved()
            assert {503, %{"error" => "certificate_requests_unresolved"}} = issue(@shop)
            assert {404, %{"error" => "name_not_found"}} = issue("nobody.example.com")
            refute_received {:classified, _}

            flip = fn host ->
              assert CertRequests.unresolved()
              :atomics.put(good, 1, 1)
              CertRequests.observe()
              assert CertRequests.claim(@shop) == nil
              send(self(), :flipped)
              Certs.app_for_domain(host)
            end

            for key <- [:mjolnir_cert_store_ops, :mjolnir_cert_ops],
                do: Process.put(key, Map.put(Process.get(key), :app_for_domain, flip))

            assert {202, %{"status" => "pending"}} = issue(@shop)
            assert_received :flipped
            assert_received {:classified, @shop}
            assert Sim.on_disk(sim) == [@shop]
            assert calls() == []
          end)
        end)
      end
    end

    test "that is held follows the file on disk, and writes nothing [TC46]", %{sim: sim} do
      stand(sim, [@shop], fn _ ->
        hold!(sim)
        before = File.read!(sim.path)
        assert {202, %{"status" => "pending"}} = issue(@shop)
        Sim.store(sim, @shop)
        assert {200, %{"status" => "unchanged"}} = issue(@shop)

        # The apex is out of the file, and the gateway has not loaded that.
        stand_in(sim, %{classify: classify(sim, %{"declared" => nil})})
        assert issue(@shop) == {409, %{"error" => "certificate_withdrawal_in_progress"}}
        assert [_] = CertRequests.observe().base_held
        assert File.read!(sim.path) == before
        assert calls() == []
      end)
    end

    # `@shop` is requested, withdrawn, and declared by the base configuration.
    defp hold!(sim) do
      {:ok, :added} = CertRequests.request(@shop, info())
      Sim.set(sim, base: %{@shop => {"http-01", "domain"}}, directories: [@shop])
      assert CertRequests.observe().outranked == [@shop]
      withdraw!(@shop, :base_held)
      assert Sim.on_disk(sim) == []
    end

    test "during a withdrawal is refused on the list too [TC46]", %{sim: sim} do
      stand(sim, [@shop], fn _ ->
        {:ok, :added} = CertRequests.request(@shop, info())
        Sim.set(sim, running: [@shop])
        assert CertRequests.withdraw(@shop, 500) == :pending
        assert issue(@shop) == {409, %{"error" => "certificate_withdrawal_in_progress"}}
        assert Sim.on_disk(sim) == []
      end)
    end

    test "in the fault state, the names of the list are, and no other [TC49]", %{sim: sim} do
      capture_log(fn ->
        stand(sim, [@shop], fn dir ->
          File.write!(sim.path, "broken")
          CertRequests.observe()
          # The value stays resolved: this process knew the names [TC72].
          assert %{state: {:fault, "not JSON"}, value: :resolved} = CertRequests.status()
          assert {503, %{"error" => "certificate_requests_unreadable"}} = issue(@shop)
          assert {:error, {:name_has_certificate_request, :requested}} = Certs.issue(@shop)
          OldCertPath.block!(dir, @other)
          assert {:ok, %{fqdn: @other}} = Certs.renew_due(now: ~U[2027-03-01 00:00:00Z])
          assert {200, %{"status" => "installed"}} = issue(@blog)
          assert File.read!(sim.path) == "broken"
        end)
      end)
    end

    defp info, do: %{binding: "app", binding_ref: "oldpath-app", requested_by: "localhost"}

    defp withdraw!(name, result \\ :complete) do
      task = Task.async(fn -> CertRequests.withdraw(name) end)
      wait_until(fn -> CertRequests.claim(name) != :requested end)
      for _ <- 1..3, do: CertRequests.observe()
      assert Task.await(task) == result
    end

    defp wait_until(fun, left \\ 300) do
      cond do
        fun.() -> :ok
        left == 0 -> flunk("it did not happen")
        true -> Process.sleep(5) && wait_until(fun, left - 1)
      end
    end
  end

  # ── The request path ───────────────────────────────────────────────────────

  describe "issue for a listed name" do
    test "writes a request and waits until it is served [TC1, TC12, TC15]", %{sim: sim} do
      stand(sim, [@shop, @blog], fn dir ->
        before = snapshot(dir)
        store_at(sim, @shop, 4)

        assert issue(" Shop.Example.com. ") ==
                 {200,
                  %{
                    "fqdn" => @shop,
                    "status" => "installed",
                    "not_after" => Sim.expiry() |> DateTime.from_unix!() |> DateTime.to_iso8601()
                  }}

        assert [%{"name" => @shop} = row] = CertRequests.list()

        assert %{
                 "binding" => "app",
                 "binding_ref" => "oldpath-app",
                 "requested_by" => "localhost"
               } =
                 row

        # The loader ran once, and the one-shot, the base file and the
        # certificate directories were left alone.
        assert_received {:classified, @shop}
        refute_received {:classified, _}
        assert calls() == []
        assert snapshot(dir) == before
        assert File.ls!(sim.dir) == ["cert-requests.json"]

        assert {200, %{"status" => "unchanged", "not_after" => "2027" <> _}} = issue(@shop)

        # No key file is read, of a block or of the store.
        OldCertPath.block!(dir, @other)
        read = files_of(fn -> assert {200, _} = issue(@shop) end)
        assert Enum.any?(read, &(&1 =~ "cert-requests.json"))
        refute Enum.any?(read, &(&1 =~ ~r/key|\.pem/))

        store_at(sim, @blog, 4)
        assert {200, %{"status" => "installed"}} = issue(@blog)
        assert [_, %{"binding" => "site", "binding_ref" => "blog"}] = CertRequests.list()
      end)
    end

    defp snapshot(dir) do
      for path <- Path.wildcard(Path.join(dir, "**")), do: {path, File.read(path)}
    end

    test "is pending after 120 seconds, with the request in force [TC12]", %{sim: sim} do
      stand(sim, [@shop], fn _ ->
        {read, _} = stand_in(sim)
        started = read.()

        assert issue(@shop) ==
                 {202, %{"fqdn" => @shop, "status" => "pending", "not_after" => nil}}

        assert read.() - started == 120_000
        assert Sim.on_disk(sim) == [@shop]
        # One look a second, one before the write and one inside the admission.
        asked = Enum.count(Sim.events(sim), &(&1 == {:ask, @shop}))
        assert asked in 120..123
      end)
    end

    test "ends at the deadline when every look takes its second [TC12]", %{sim: sim} do
      stand(sim, [@shop], fn _ ->
        {:ok, :added} = CertRequests.request(@shop, info())
        {read, advance} = stand_in(sim)

        Process.put(
          :mjolnir_cert_store_ops,
          Map.put(Process.get(:mjolnir_cert_store_ops), :ask, fn _, opts ->
            assert opts[:deadline_ms] in 1..1_000
            # One is quicker, so that the last one has half a second left.
            advance.(if read.() == 1_000, do: 500, else: opts[:deadline_ms])
            {:unavailable, "deadline"}
          end)
        )

        capture_log(fn -> assert {202, %{"status" => "pending"}} = issue(@shop) end)
        # The look before the request is outside the wait.
        assert read.() == 121_000
      end)
    end

    test "what comes when the wait is over is not used [TC12]", %{sim: sim} do
      stand(sim, [@shop], fn _ ->
        {:ok, :added} = CertRequests.request(@shop, info())

        for {outcome, right} <- [stored: 200, failed: 500],
            {late, status} <- [{-1, right}, {0, 202}, {1, 202}] do
          Sim.set(sim, stored: %{}, attempts: %{})
          {read, advance} = stand_in(sim)
          real = Process.get(:mjolnir_cert_store_ops).ask
          looks = :counters.new(1, [])

          ask = fn questions, opts ->
            :counters.add(looks, 1, 1)

            # The second one is the last of the wait: the gateway has an outcome,
            # and the answer arrives `late` milliseconds after the deadline.
            if :counters.get(looks, 1) == 2 do
              if outcome == :stored,
                do: Sim.store(sim, @shop),
                else: Sim.fail(sim, @shop, "validation")

              answer = real.(questions, opts)
              advance.(120_000 + late - read.())
              answer
            else
              real.(questions, opts)
            end
          end

          Process.put(
            :mjolnir_cert_store_ops,
            Map.put(Process.get(:mjolnir_cert_store_ops), :ask, ask)
          )

          capture_log(fn ->
            assert {outcome, late, status} == {outcome, late, elem(issue(@shop), 0)}
          end)

          assert :counters.get(looks, 1) == 2
        end
      end)
    end

    test "the wait is counted on the clock of the machine", %{sim: sim} do
      stand(sim, [@shop], fn _ ->
        ops = Process.get(:mjolnir_cert_store_ops) |> Map.drop([:now, :sleep])
        Process.put(:mjolnir_cert_store_ops, Map.merge(ops, %{wait_ms: 80, poll_ms: 30}))
        {micros, {202, _}} = :timer.tc(fn -> issue(@shop) end)
        assert micros in 80_000..1_000_000
      end)
    end

    test "fails only on an attempt that is newer than the look [TC13, TC15]", %{sim: sim} do
      fail_at = fn n, kind ->
        seen = :counters.new(1, [])

        Sim.set(sim,
          before_answer: fn
            @shop ->
              :counters.add(seen, 1, 1)
              if :counters.get(seen, 1) == n, do: Sim.fail(sim, @shop, kind)

            _ ->
              :ok
          end
        )
      end

      stand(sim, [@shop], fn _ ->
        fail_at.(4, "validation")

        log =
          capture_log(fn ->
            assert issue(@shop) ==
                     {500, %{"error" => "cert_issue_failed", "reason" => "validation"}}
          end)

        assert log =~ "Cert issue failed for #{@shop}: validation"
        assert Sim.on_disk(sim) == [@shop]

        # The same failure, seen by the look of another call.
        Sim.set(sim, before_answer: nil)
        assert {202, _} = issue(@shop)

        # In another instance the numbers begin again.
        Sim.set(sim, seq: 7)
        seen = :counters.new(1, [])

        Sim.set(sim,
          before_answer: fn host ->
            if host == @shop, do: :counters.add(seen, 1, 1)

            if :counters.get(seen, 1) == 3 do
              Sim.set(sim, instance: Sim.hex(32), seq: 0)
              Sim.fail(sim, @shop, "timeout")
              Sim.set(sim, before_answer: nil)
            end
          end
        )

        capture_log(fn -> assert {500, %{"reason" => "timeout"}} = issue(@shop) end)

        # A turn that ended before an attempt has no number.
        Sim.set(sim, attempts: %{@shop => Sim.attempt(nil, "failed", "store")})
        assert {202, _} = issue(@shop)
      end)
    end

    test "a failure is not attributed without the look before it [TC13]", %{sim: sim} do
      stand(sim, [@shop], fn _ ->
        {:ok, :added} = CertRequests.request(@shop, info())
        CertRequests.status()
        looks = :counters.new(1, [])

        Sim.set(sim,
          answer: fn reply ->
            :counters.add(looks, 1, 1)
            if :counters.get(looks, 1) == 1, do: %{reply | "v" => 9}, else: reply
          end
        )

        Sim.fail(sim, @shop, "validation")
        log = capture_log(fn -> assert {202, %{"status" => "pending"}} = issue(@shop) end)
        assert log =~ "the gateway gave no answer: v"
      end)
    end

    test "`stored` in the issuer's part is not yet a certificate that is served [TC13]", %{
      sim: sim
    } do
      stand(sim, [@shop], fn _ ->
        Sim.set(sim, seq: 3, attempts: %{@shop => Sim.attempt(3, "stored", nil)})
        assert {202, _} = issue(@shop)
      end)
    end

    test "nor is one without a listener, or that covers it by another name [TC14]", %{sim: sim} do
      stand(sim, [@shop], fn _ ->
        {:ok, :added} = CertRequests.request(@shop, info())
        Sim.store(sim, @shop)
        Sim.set(sim, tls: false)
        assert {202, _} = issue(@shop)
        assert our_app()["cert_state"] == "absent"

        # A wildcard covers it, and the default certificate does not.
        until = Sim.expiry()

        for {change, state} <- [
              {[stored: %{"*.example.com" => until}], "served"},
              {[stored: %{}, combined: [[@shop]]], "served"},
              {[stored: %{@other => until}, combined: [], default: @other], "absent"}
            ] do
          Sim.set(sim, [tls: true] ++ change)
          assert {202, _} = issue(@shop)
          assert {200, %{"cert_state" => ^state}} = set_domain(@shop)
        end
      end)
    end

    # What is said of the host in an answer that cannot be right. The other
    # answers of the simulated gateway are left alone.
    @unusable [
      {"static, and exact", %{"source" => "static", "host" => nil}, %{}},
      {"of another name", %{"host" => "blog.example.com"}, %{}},
      {"another expiry", %{"not_after" => 1_900_000_000}, %{}},
      {"another certificate", %{"sha256" => String.duplicate("0", 64)}, %{}},
      {"without a listener", %{}, %{"tls" => false}},
      {"without the counts", %{}, %{"in_force" => %{"source" => "missing", "sha256" => nil}}},
      {"with an error word", %{}, %{"error" => "bad_request"}},
      {"valid for no time", %{}, %{"not_before" => Sim.expiry()}},
      {"requested with another issuer", %{},
       %{"declared" => %{"issuer" => "dns-01", "declared_by" => "request"}}}
    ]

    defp unusable(sim, served, more) do
      Sim.set(sim,
        answer: fn
          %{"host" => host} = reply ->
            right = %{
              "host" => @shop,
              "source" => "stored",
              "not_after" => Sim.expiry(),
              "sha256" => Sim.digest("#{@shop} stored")
            }

            exact? = not is_map_key(more, "tls")
            served = Map.merge(right, served)
            host = %{host | "served" => served, "covered" => exact?, "exact" => exact?}

            reply
            |> Map.put("host", host)
            |> Map.merge(Map.take(more, ["error"]))
            |> put_in(["listeners", "tls"], exact?)
            |> spoil(more)
            |> update_in(["requests", "in_force"], &(more["in_force"] || &1))

          reply ->
            reply
        end
      )
    end

    # In every copy of it that the answer has.
    defp spoil(reply, %{"declared" => declared}) do
      entry = %{hd(Sim.wanted_of(@shop)) | "state" => "due"}

      reply
      |> put_in(["host", "declared"], declared)
      |> Map.put("wanted", [Map.merge(entry, declared)])
      |> put_in(["requests", "in_force"], %{
        "source" => "file",
        "sha256" => Sim.hex(64),
        "count" => 1,
        "skipped" => 0,
        "over_limit" => 0
      })
    end

    defp spoil(reply, %{"not_before" => at}) do
      entry = %{Sim.certificate(@shop, "stored", Sim.expiry(), true) | "not_before" => at}
      %{reply | "certificates" => [entry]}
    end

    defp spoil(reply, _), do: reply

    test "an answer that contradicts itself admits nothing [TC55]", %{sim: sim} do
      stand(sim, [@shop], fn _ ->
        for {what, served, more} <- @unusable do
          unusable(sim, served, more)

          capture_log(fn ->
            assert {^what, {503, %{"error" => "certificate_store_unobserved"}}} =
                     {what, issue(@shop)}
          end)

          refute File.exists?(sim.path)
        end
      end)
    end

    test "nor is a certificate served on its word [TC13, TC14]", %{sim: sim} do
      stand(sim, [@shop], fn _ ->
        {:ok, :added} = CertRequests.request(@shop, info())
        Sim.store(sim, @shop)
        assert {200, _} = issue(@shop)

        for {what, served, more} <- @unusable do
          unusable(sim, served, more)

          capture_log(fn ->
            assert {^what, {202, %{"status" => "pending"}}} = {what, issue(@shop)}

            assert {200, %{"cert_present" => false, "cert_state" => "unknown"}} =
                     set_domain(@shop)
          end)
        end
      end)
    end

    test "an alias index that names no site is unreadable, and nothing is written", %{sim: sim} do
      stand(sim, [@shop, @blog], fn _ ->
        {:ok, :added} = CertRequests.request(@shop, info())
        CertRequests.observe()
        {before, pid} = {File.read!(sim.path), Process.whereis(CertRequests)}

        for text <- [
              ~s({"fp":"abc","site":7}),
              ~s({"fp":"abc","site":null}),
              ~s({"fp":"abc","site":["blog"]}),
              ~s({"fp":"abc","site":""}),
              "abc:" <> <<0xFF, 0xFE>>,
              "abc:"
            ] do
          File.write!(OldCertPath.alias_path(@blog), text)
          assert issue(@blog) == {503, %{"error" => "alias_index_unreadable"}}
          assert File.read!(sim.path) == before
        end

        assert Process.whereis(CertRequests) == pid
        refute_received {:classified, _}

        assert %{state: :active, claimed: [{@shop, :requested}], acknowledged: {:yes, _}} =
                 CertRequests.observe()

        # A site by the index's older form is one.
        File.write!(OldCertPath.alias_path(@blog), "abc:blog")
        assert {202, _} = issue(@blog)
      end)
    end

    test "a declaration of the base configuration decides [TC2, TC34, TC40]", %{sim: sim} do
      stand(sim, [@shop, @blog], fn _ ->
        for {name, base} <- [
              {@shop, {"manual", "cert"}},
              {@blog, {"manual", "cert"}},
              {@shop, {nil, "pin"}}
            ] do
          Sim.set(sim, base: %{name => base})
          assert {409, %{"error" => "name_managed_by_gateway", "detail" => detail}} = issue(name)
          assert detail =~ elem(base, 1)
          assert_received {:classified, ^name}
          refute_received {:classified, _}
        end

        for name <- [@shop, @blog], issuer <- ["http-01", "dns-01"] do
          Sim.set(sim, base: %{name => {issuer, "domain"}}, stored: %{})
          assert {202, _} = issue(name)
          Sim.store(sim, name)
          assert {200, %{"status" => "unchanged"}} = issue(name)
        end

        assert calls() == []
        assert Sim.count(sim, :reload) == 0
        refute File.exists?(sim.path)
      end)
    end

    test "the renewal of a listed name's block is not affected [TC34]", %{sim: sim} do
      stand(sim, [@shop], fn dir ->
        OldCertPath.block!(dir, @shop)
        Sim.set(sim, base: %{@shop => {"manual", "cert"}})
        assert {409, _} = issue(@shop)
        assert {:ok, %{fqdn: @shop}} = Certs.renew_due(now: ~U[2027-03-01 00:00:00Z])
      end)
    end

    test "a gateway that orders no requested name [TC4, TC21]", %{sim: sim} do
      stand(sim, [@shop], fn _ ->
        answers = [
          {classify(sim, %{"http01" => false}), "certificate_requests_unsupported"},
          {exits(2, ""), "certificate_requests_unsupported"},
          {exits(1, ""), "gateway_config_unreadable"},
          {exits(0, "parked\n"), "gateway_config_unreadable"},
          {classify(sim, %{"version" => 2}), "gateway_config_unreadable"},
          {classify(sim, %{"host" => "x"}), "gateway_config_unreadable"},
          {classify(sim, %{"declared" => %{"issuer" => "x", "declared_by" => "pin"}}),
           "gateway_config_unreadable"}
        ]

        for {classify, error} <- answers do
          stand_in(sim, %{classify: classify})
          assert {503, %{"error" => ^error}} = issue(@shop)
        end

        refute File.exists?(sim.path)
        assert Sim.events(sim) == []
      end)
    end

    defp exits(code, out),
      do: &Config.classify_declared(&1, runner: fn _ -> {:ok, out, "", code} end)

    test "with the gateway routes disabled no program is run" do
      assert Config.classify_declared(@shop) == {:error, :unsupported}
    end

    test "each refusal of an admission [TC15, TC53, TC55]", %{sim: sim} do
      stand(sim, [@shop], fn _ ->
        for {reason, status, error} <- [
              {:full, 503, "certificate_requests_full"},
              {:unreadable, 503, "certificate_requests_unreadable"},
              {:unwritable, 503, "certificate_requests_unwritable"},
              {:unconfirmed, 503, "certificate_requests_unwritable"},
              {:not_updated, 503, "certificate_requests_unwritable"},
              {:unresolved, 503, "certificate_requests_unresolved"},
              {:uncertain, 503, "certificate_requests_uncertain"},
              {:unknown, 503, "certificate_requests_uncertain"},
              {:not_listed, 503, "certificate_requests_unsupported"},
              {:store_unobserved, 503, "certificate_store_unobserved"},
              {:withdrawal_in_progress, 409, "certificate_withdrawal_in_progress"},
              {:stored_directory, 409, "name_has_stored_directory"},
              {{:old_path_files, "/x/shop"}, 409, "name_has_old_path_files"}
            ] do
          stand_in(sim, %{request: fn _, _ -> {:error, reason} end})
          assert {^status, %{"error" => ^error} = body} = issue(@shop)
          if match?({_, _}, reason), do: assert(body["detail"] =~ "/x/shop")

          # Only what is known of the file is said.
          case reason do
            :unwritable ->
              assert body["detail"] =~ "is not written"

            :unconfirmed ->
              assert body["detail"] =~ "was recorded, and the requests file could not"

            :not_updated ->
              assert body["detail"] =~ "was recorded, and the change to it could not"

            :uncertain ->
              assert body["detail"] =~ "the request is written"

            :unknown ->
              assert body["detail"] =~ "not known whether"

            _ ->
              refute (body["detail"] || "") =~ "written"
          end
        end
      end)
    end

    # One look at the file fails, the same bytes are there again, and the write
    # that confirms them fails before the rename.
    test "a request that is there is not said to be unwritten", %{sim: sim} do
      for fault <- [:error, :timeout] do
        File.rm(sim.path)
        Sim.load(sim)
        {stat, shut} = gate(:stat, &File.stat/1)
        bad = :atomics.new(1, [])
        sync = fn _ -> if :atomics.get(bad, 1) == 1, do: {:error, :eio}, else: :ok end
        opts = [read_wait: 300, fs: [stat: stat, sync_file: sync]]

        stand(sim, [@shop], opts, fn _ ->
          assert {202, %{"status" => "pending"}} = issue(@shop)
          assert %{value: :resolved, durability: :ok} = CertRequests.status()
          before = File.read!(sim.path)

          capture_log(fn ->
            shut.(true)
            looking = Task.async(fn -> CertRequests.observe() end)
            assert_receive {:stat, held}
            if fault == :error, do: send(held, {:go, {:error, :eio}})
            word = if fault == :error, do: "io", else: "timeout"
            assert Task.await(looking).state == {:fault, word}
            shut.(false)
            if fault == :timeout, do: send(held, {:go, {:error, :eio}})
            :atomics.put(bad, 1, 1)

            assert {503, body} = issue(@shop)
            assert body["error"] == "certificate_requests_unwritable"
            assert body["detail"] =~ "a request for this name was recorded"
            assert body["detail"] =~ "it may be in force"
            refute body["detail"] =~ "not written"
          end)

          assert %{requested: [@shop], claimed: [{@shop, :requested}]} = CertRequests.status()
          assert File.read!(sim.path) == before
          assert Sim.get(sim, :names) == [@shop]

          :atomics.put(bad, 1, 0)
          assert {202, %{"status" => "pending"}} = issue(@shop)
          assert Sim.on_disk(sim) == [@shop]
          assert calls() == []
        end)
      end
    end

    test "a writer lost before or after the rename is not said to have written", %{sim: sim} do
      for {step, on_disk?} <- [chown: false, sync_dir: true] do
        test = self()

        lost = fn ->
          send(test, {:lost_at, step})
          exit(:lost)
        end

        fs =
          case step do
            :chown -> [chown: fn _, _, _ -> lost.() end]
            :sync_dir -> [sync_dir: fn _ -> lost.() end]
          end

        File.rm(sim.path)
        Sim.load(sim)

        stand(sim, [@shop], [fs: fs], fn _ ->
          capture_log(fn ->
            assert {503, %{"error" => "certificate_requests_uncertain", "detail" => detail}} =
                     issue(@shop)

            assert detail =~ "not known whether"
            assert_received {:lost_at, ^step}
            assert File.exists?(sim.path) == on_disk?
          end)
        end)
      end
    end

    test "the refusals of the old path hold and write nothing [TC24]", %{sim: sim} do
      stand(sim, [@shop, @blog, @other], fn _ ->
        assert {400, %{"error" => "wildcard_not_supported"}} = issue("*.example.com")
        assert issue(@other) == {404, %{"error" => "name_not_found"}}

        for class <- ["local", "iroh"] do
          stand_in(sim, %{classify: classify(sim, %{"class" => class, "http01" => false})})
          assert issue(@blog) == {409, %{"error" => "host_routed_elsewhere"}}
        end

        stand_in(sim, %{classify: exits(1, "")})
        assert issue(@blog) == {503, %{"error" => "gateway_config_unreadable"}}

        File.write!(OldCertPath.alias_path(@blog), "not json")
        assert issue(@blog) == {503, %{"error" => "alias_index_unreadable"}}
        refute File.exists?(sim.path)
        assert calls() == []

        # An app host is not one that is routed elsewhere.
        stand_in(sim, %{classify: classify(sim, %{"class" => "local"})})
        assert {202, _} = issue(@shop)
      end)
    end

    test "another person's app is refused before anything else [TC24]", %{sim: sim} do
      stand(sim, [@shop, @blog], fn dir ->
        {owner, other} = {OldCertPath.person(7), OldCertPath.person(8)}
        OldCertPath.own!(owner)

        OldCertPath.signed_in(dir, fn ->
          # An alias of the same name opens no other way in.
          File.write!(OldCertPath.alias_path(@shop), ~s({"fp":"abc","site":"theirs"}))
          on_exit(fn -> File.rm(OldCertPath.alias_path(@shop)) end)
          assert %{status: 404} = issue_as(other, @shop)
          refute File.exists?(sim.path)
          refute_received {:classified, _}

          # A live alias has no owner here, as on the old path.
          assert %{status: 202} = issue_as(owner, @shop)
          assert %{status: 202} = issue_as(other, @blog)

          assert [%{"requested_by" => ^owner}, %{"requested_by" => ^other}] = CertRequests.list()
        end)
      end)
    end

    defp issue_as(user, host), do: OldCertPath.issue_as(OldCertPath.user_token(user), host)

    test "a token for sites requests nothing, for a listed name either [TC24]", %{sim: sim} do
      stand(sim, [@shop, @blog], fn dir ->
        OldCertPath.signed_in(dir, fn ->
          token = OldCertPath.sites_token(dir)

          for name <- [@shop, @blog] do
            conn = OldCertPath.issue_as(token, name)
            assert conn.status == 403
            assert %{"error" => "insufficient_scope"} = Jason.decode!(conn.resp_body)
            assert conn.assigns.claims["scope"] == "sites:publish"
          end

          refute File.exists?(sim.path)
          refute_received {:classified, _}
          assert Sim.events(sim) == []
          assert calls() == []
        end)
      end)
    end

    test "a one-shot that outlives a restart keeps its name out [TC54]", %{sim: sim} do
      stand(sim, "", fn _ ->
        test = self()
        out = Path.join([sim.dir, "issued", @shop])

        one_shot =
          spawn_link(fn ->
            Certs.issue(@shop,
              ops: %{
                issue_cmd: fn _ ->
                  File.mkdir_p!(out)
                  send(test, :ordering)
                  receive do: (:release -> :ok)
                  {:error, {:issue_failed, 1, "late"}}
                end
              }
            )

            send(test, :released)
          end)

        assert_receive :ordering
        Sim.restart_requests!(sim, [@shop])
        CertRequests.status()

        refused =
          {409,
           %{
             "error" => "name_has_old_path_files",
             "detail" => "certificate files exist at #{out}"
           }}

        assert issue(@shop) == refused
        send(one_shot, :release)
        assert_receive :released
        assert issue(@shop) == refused
        refute File.exists?(sim.path)
      end)
    end

    test "a request that passed its look before the withdrawal ended is asked again [TC55]", %{
      sim: sim
    } do
      stand(sim, [@shop], fn _ ->
        {:ok, :added} = CertRequests.request(@shop, info())
        CertRequests.observe()

        # Between the look and the admission the name is stored and withdrawn.
        stand_in(sim, %{
          request: fn name, info ->
            Sim.store(sim, name)
            withdraw!(name)
            CertRequests.request(name, info)
          end
        })

        assert {409, %{"error" => "name_has_stored_directory"}} = issue(@shop)
        assert Sim.on_disk(sim) == []
      end)
    end
  end

  # ── The projections ────────────────────────────────────────────────────────

  describe "cert_present and cert_state [TC18]" do
    test "for a listed name are the word of the gateway", %{sim: sim} do
      stand(sim, [@shop], fn _ ->
        for {changes, present, state} <- [
              {[], false, "absent"},
              {[stored: %{@shop => Sim.expiry()}], true, "served"},
              {[answer: :absent], false, "unknown"},
              {[answer: :foreign], false, "unknown"},
              {[answer: :broken], false, "unknown"},
              {[answer: :bad_request], false, "unknown"}
            ] do
          Sim.set(sim, changes)

          capture_log(fn ->
            assert %{"cert_present" => ^present, "cert_state" => ^state} = our_app()

            assert {200, %{"cert_present" => ^present, "cert_state" => ^state}} =
                     set_domain(@shop)
          end)
        end
      end)
    end

    test "are the word of the gateway also while the requests are unresolved", %{sim: sim} do
      File.write!(sim.path, "broken")

      capture_log(fn ->
        stand(sim, [@shop], fn dir ->
          # A block that says nothing about what is served.
          OldCertPath.block!(dir, @shop)
          assert CertRequests.unresolved() == :unreadable

          for {changes, present, state} <- [
                {[], false, "absent"},
                {[stored: %{@shop => Sim.expiry()}], true, "served"},
                {[answer: :absent], false, "unknown"},
                {[answer: :bad_request], false, "unknown"}
              ] do
            Sim.set(sim, changes)
            assert %{"cert_present" => ^present, "cert_state" => ^state} = our_app()

            assert {200, %{"cert_present" => ^present, "cert_state" => ^state}} =
                     set_domain(@shop)
          end

          # And a post is refused before the gateway or its loader is asked.
          Sim.set(sim, answer: nil)
          Sim.clear(sim)

          assert {503, %{"error" => "certificate_requests_unresolved", "reason" => "unreadable"}} =
                   issue(@shop)

          assert Sim.events(sim) == []
          refute_received {:classified, _}
          assert calls() == []
        end)
      end)
    end

    test "one question covers a listing, and none is asked without a listed domain", %{sim: sim} do
      stand(sim, [@shop], fn _ ->
        our_app()
        assert Sim.events(sim) == [{:ask, nil}]
      end)

      Sim.clear(sim)

      stand(sim, [@other], fn _ ->
        app = our_app()
        assert app["cert_present"] == false
        refute is_map_key(app, "cert_state")
        assert {200, body} = set_domain(@shop)
        refute is_map_key(body, "cert_state")
        assert Sim.events(sim) == []
      end)
    end
  end

  describe "GET /api/certs [TC19, TC38, TC39]" do
    test "adds a listed name from the store, unless a block has it", %{sim: sim} do
      stand(sim, [@shop, @blog, @other], fn dir ->
        {200, before} = get("/api/certs")
        assert before == %{"certs" => []}

        # 5 March 2027, 12:00 UTC: the day has one digit.
        until = 1_804_248_000
        Sim.set(sim, stored: %{@shop => until, @blog => until, "unlisted.example.com" => until})
        OldCertPath.block!(dir, @blog)

        assert {200, %{"certs" => [block, stored]} = body} = get("/api/certs")
        refute is_map_key(body, "partial")

        assert block == %{
                 "host" => @blog,
                 "issuer" => OldCertPath.block_issuer("C=US, O=Test CA, CN=Block R1"),
                 "not_after" => "Mar  5 12:00:00 2027 GMT",
                 "sans" => ["*.block.example.com", "block.example.com"]
               }

        assert stored == %{
                 "host" => @shop,
                 "issuer" => "C=US, O=Let's Encrypt, CN=R11",
                 "not_after" => "Mar  5 12:00:00 2027 GMT",
                 "sans" => [@shop]
               }

        # The issuer of a block is the text of this host's `openssl`.
        issuer = ["certs", Access.at!(0), "issuer"]
        listed = update_in(fixture("list.json"), issuer, &OldCertPath.block_issuer/1)
        assert %{"certs" => [block, stored]} == listed

        # Usable or not: the list is an inventory.
        Sim.set(sim, tls: false)
        assert {200, %{"certs" => [_, _]}} = get("/api/certs")
      end)
    end

    test "is partial without an answer, and not with an empty list", %{sim: sim} do
      stand(sim, [@shop], fn dir ->
        OldCertPath.block!(dir, @blog)

        for answer <- [:absent, :foreign, :broken, :bad_request] do
          Sim.set(sim, answer: answer)

          capture_log(fn ->
            assert {200, %{"certs" => [%{"host" => @blog}], "partial" => true}} =
                     get("/api/certs")
          end)
        end
      end)
    end

    test "today's filter holds for an entry of the store [TC19]", %{sim: sim} do
      stand(sim, [@shop, @blog, @other], fn _ ->
        Sim.set(sim, stored: Map.new([@shop, @blog, @other], &{&1, Sim.expiry()}))
        {certs, %{}} = Mjolnir.API.CertStore.extend([])

        visible = fn user, owned ->
          for c <- certs, Certs.include_cert?(c, %{user_id: user}, MapSet.new(owned)), do: c.host
        end

        assert visible.("localhost", []) == [@shop, @blog, @other]
        # Their own domain, and a live alias.
        assert visible.("someone", [@shop]) == [@shop, @blog]
        File.write!(OldCertPath.alias_path(@blog), "not json")
        assert visible.("someone", []) == []
      end)
    end
  end

  test "the fixtures of the client are the bodies of the router [TC38]", %{sim: sim} do
    stand(sim, [@shop], fn _ ->
      assert {202, pending} = issue(@shop)
      assert pending == fixture("issue_pending.json")
      Sim.set(sim, stored: %{@shop => 1_805_544_000})
      assert {200, unchanged} = issue(@shop)
      assert %{unchanged | "status" => "installed"} == fixture("issue.json")
      assert fixture("issue.json")["not_after"] == "2027-03-20T12:00:00Z"
      # The old path gives the same one.
      assert OldCertPath.recorded()["issue app"]["body"] == fixture("issue.json")
      Sim.set(sim, answer: :foreign)
      capture_log(fn -> assert our_app() == hd(fixture("apps_unknown.json")["apps"]) end)

      capture_log(fn ->
        assert {200, body} = set_domain(@shop)
        assert body == fixture("domain_unknown.json")
      end)
    end)
  end

  # They are in the client's crate, which is built without the rest of this tree.
  defp fixture(name) do
    Path.join("native/mjolnir_client/tests/fixtures", "cert_" <> name)
    |> File.read!()
    |> Jason.decode!()
  end

  # ── No answer ──────────────────────────────────────────────────────────────

  test "no answer, four ways, is said in the log and nowhere counted [TC28]", %{sim: sim} do
    stand(sim, [@shop], fn _ ->
      {:ok, :added} = CertRequests.request(@shop, info())

      for {answer, word} <- [
            absent: "absent",
            foreign: "peer",
            broken: "type",
            bad_request: "bad_request"
          ] do
        Sim.set(sim, answer: answer)

        log =
          capture_log(fn ->
            assert {202, %{"status" => "pending"}} = issue(@shop)
            assert our_app()["cert_state"] == "unknown"
          end)

        assert log =~ "the gateway gave no answer: #{word}"
        # Once for the look, once for the wait, once for the list.
        assert length(String.split(log, "Cert store: the gateway gave no answer")) == 4
      end
    end)
  end

  test "a gateway without the operation still confirms a publication [TC28]", %{sim: sim} do
    routes = GatewaySim.start!(Path.join(sim.dir, "routes"))
    Sim.set(sim, answer: :bad_request)
    [serving: certificates, unit_pids: pids] = Sim.serving(sim)
    [serving: publication, unit_pids: _] = GatewaySim.serving(routes)

    both = fn
      {:certificates, _, _} = question -> certificates.(question)
      question -> publication.(question)
    end

    assert Serving.ask([names: [@shop]], op: :certificates, serving: both, unit_pids: pids) ==
             :bad_request

    level = Logger.level()
    on_exit(fn -> Logger.configure(level: level) end)
    Logger.configure(level: :info)

    log =
      capture_log(fn ->
        assert {:ok, _, _} =
                 routes
                 |> GatewaySim.opts()
                 |> Keyword.merge(
                   serving: both,
                   registry_entries: [],
                   apexes: ["example.com"],
                   protected_hosts: MapSet.new()
                 )
                 |> Mjolnir.Gateway.Publisher.render()
      end)

    assert log =~ "confirmed by socket"
    refute log =~ "inference"
  end
end
