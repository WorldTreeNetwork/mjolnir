defmodule Mjolnir.Gateway.CertRequestsTest do
  @moduledoc """
  The process that owns `cert-requests.json` (`add-one-certificate-store`, D1, D4,
  D7, D9), against the simulated gateway. The names in brackets are the TC lines
  of the change.
  """

  use ExUnit.Case, async: false

  import ExUnit.CaptureLog
  require Logger

  alias Mjolnir.API.Certs
  alias Mjolnir.Gateway.{CertRequests, CertSupervisor}
  alias Mjolnir.Test.CertSim, as: Sim

  @a "a.example.com"
  @b "b.example.com"
  @c "c.example.com"
  @info %{binding: "app", binding_ref: "shop", requested_by: "localhost"}

  setup do
    # How long a message may take, which is no part of any test.
    patience = Application.fetch_env!(:ex_unit, :assert_receive_timeout)
    Application.put_env(:ex_unit, :assert_receive_timeout, 15_000)
    on_exit(fn -> Application.put_env(:ex_unit, :assert_receive_timeout, patience) end)

    before =
      for key <- [:gateway_certs_dir, :cert_issue_out_dir],
          do: {key, Application.fetch_env(:mjolnir, key)}

    Sim.take_over!()
    sim = Sim.start!()
    Application.put_env(:mjolnir, :gateway_certs_dir, Path.join(sim.dir, "installed"))
    Application.put_env(:mjolnir, :cert_issue_out_dir, Path.join(sim.dir, "issued"))

    on_exit(fn ->
      for {key, value} <- before do
        case value do
          {:ok, value} -> Application.put_env(:mjolnir, key, value)
          :error -> Application.delete_env(:mjolnir, key)
        end
      end
    end)

    {:ok, sim: sim}
  end

  defp request(name, info \\ @info), do: CertRequests.request(name, info)
  defp names(n), do: for(i <- 1..n, do: "n#{i}.example.com")
  defp bytes(sim), do: File.read!(sim.path)
  defp doc(sim), do: sim |> bytes() |> Jason.decode!()

  # A file as this process writes it.
  defp file(names, withdrawing \\ []) do
    Jason.encode!(%{
      "version" => 1,
      "write" => Sim.hex(32),
      "names" => Enum.map(names, &row/1),
      "withdrawing" => withdrawing
    }) <> "\n"
  end

  defp row(name) do
    %{
      "name" => name,
      "binding" => "app",
      "binding_ref" => "shop",
      "requested_by" => "localhost",
      "requested_unix" => 1_798_000_000
    }
  end

  defp put_file!(sim, bytes) do
    File.write!(sim.path, bytes)
    Sim.load(sim)
  end

  # The first look and the reload that a start owes are behind us.
  defp settled!(sim, allow, opts \\ []) do
    Sim.start_requests!(sim, allow, opts)
    CertRequests.observe()
    Sim.clear(sim)
  end

  defp log_info! do
    level = Logger.level()
    on_exit(fn -> Logger.configure(level: level) end)
    Logger.configure(level: :info)
  end

  # A reload that is owed is made at once.
  defp reload_now, do: [intervals: [reload_gap: 0]]

  defp clocked do
    {read, advance} = Sim.clock()
    {[clock: read], advance}
  end

  describe "the allow-list [TC31]" do
    test "unset and empty give the empty list" do
      for raw <- [nil, "", "  ", ",", []],
          do: assert(CertRequests.parse_allow_list(raw) == {[], []})
    end

    test "commas and whitespace separate, and names are normalized" do
      raw = " Shop.Example.com, blog.example.com.\n\tc.example.com,,shop.example.com"

      assert CertRequests.parse_allow_list(raw) ==
               {["shop.example.com", "blog.example.com", "c.example.com"], []}
    end

    test "a wildcard, a pattern and a slash do not count, and the names beside them do" do
      bad = ["*.example.com", "a*.example.com", "a.example.com/x", "~a", "a..com"]
      assert CertRequests.parse_allow_list([@a | bad] ++ [@b]) == {[@a, @b], bad}
    end

    test "entry 17 is ignored" do
      all = names(17)
      assert CertRequests.parse_allow_list(all) == {Enum.take(all, 16), ["n17.example.com"]}
    end

    test "ignored entries are logged as errors and the start names the list", %{sim: sim} do
      log_info!()
      log = capture_log(fn -> Sim.start_requests!(sim, "*.example.com, #{@a}") end)
      assert log =~ ~r/\[error\].*"\*\.example\.com" is ignored/
      assert log =~ "active, MJOLNIR_CERT_STORE_NAMES holds [#{@a}]"
      assert CertRequests.status().allow_list == [@a]
    end

    test "status reports the list of the running process and not the setting", %{sim: sim} do
      before = Application.get_env(:mjolnir, :cert_store_names)
      on_exit(fn -> Application.put_env(:mjolnir, :cert_store_names, before) end)
      Application.put_env(:mjolnir, :cert_store_names, @a)
      options = sim |> Sim.options([]) |> Keyword.delete(:allow)
      start_supervised!({CertRequests, options})
      Application.put_env(:mjolnir, :cert_store_names, @b)
      assert CertRequests.status().allow_list == [@a]
      assert CertRequests.listed?(@a)
      refute CertRequests.listed?(@b)

      stop_supervised!(CertRequests)
      start_supervised!({CertRequests, options})
      assert CertRequests.allow_list() == [@b]
    end
  end

  describe "the setting" do
    test "reaches the process as it was written in the environment" do
      key = "MJOLNIR_CERT_STORE_NAMES"
      saved = System.get_env(key)
      on_exit(fn -> System.put_env(%{key => saved}) end)

      read = fn value ->
        System.put_env(%{key => value})
        Config.Reader.read!("config/runtime.exs", env: :test)[:mjolnir] || []
      end

      assert read.("a.example.com, b.example.com")[:cert_store_names] ==
               "a.example.com, b.example.com"

      refute Keyword.has_key?(read.(nil), :cert_store_names)
      assert Application.fetch_env!(:mjolnir, :cert_store_names) == ""
    end

    test "a name is normalized as the old path does it" do
      Sim.start_requests!(Sim.start!(), "")
      ops = %{issue_cmd: fn name -> {:ok, %{cert: "", key: "", not_after: name}} end}
      ops = Map.put(ops, :ensure, fn _, _, _, _ -> {:ok, :installed} end)

      for name <- [" Shop.Example.COM ", "shop.example.com..", "shop.example.com. "] do
        {:ok, %{fqdn: fqdn}} = Certs.issue(name, ops: ops)
        assert CertRequests.normalize(name) == fqdn
      end
    end
  end

  describe "dormancy" do
    test "without a list and a file nothing is asked, written or reloaded [TC33]", %{sim: sim} do
      Sim.start_requests!(sim, "")
      assert CertRequests.observe().state == :dormant
      assert request(@a) == {:error, :not_listed}
      assert CertRequests.withdraw(@a) == {:error, :not_requested}
      assert Sim.events(sim) == []
      refute File.exists?(sim.path)
    end

    test "a list and no file is an agreement with a gateway that found none", %{sim: sim} do
      Sim.start_requests!(sim, [@a])
      assert %{state: :active, acknowledged: {:yes, _}} = CertRequests.observe()
      assert Sim.count(sim, :reload) == 0
      refute File.exists?(sim.path)
    end

    test "an empty list with a file is not dormant", %{sim: sim} do
      put_file!(sim, file([@a]))
      Sim.start_requests!(sim, "")
      assert %{state: :active, acknowledged: {:yes, _}, requested: [@a]} = CertRequests.observe()
    end
  end

  # A first look that fails tells nothing, and the controller has to start.
  describe "a start whose look at the file fails" do
    # The file system says each of `results` once, and then the last for good.
    defp stat_says(results) do
      {:ok, pid} = Agent.start_link(fn -> {results, 0} end)

      stat = fn _ ->
        Agent.get_and_update(pid, fn
          {[last], n} -> {last, {[last], n + 1}}
          {[next | rest], n} -> {next, {rest, n + 1}}
        end)
      end

      {stat, fn -> Agent.get(pid, &elem(&1, 1)) end}
    end

    test "is dormant when there turns out to be no file" do
      for errors <- [1, 2], answer <- [nil, :absent] do
        sim = Sim.start!(answer: answer)
        failed = List.duplicate({:error, :eio}, errors)
        {stat, looks} = stat_says(failed ++ [{:error, :enoent}])

        capture_log(fn ->
          Sim.start_requests!(sim, "",
            fs: [stat: stat],
            timers: true,
            intervals: [period: 20, again: 20, poll: 20, reload_gap: 0]
          )

          wait_until(fn -> CertRequests.status().state == :dormant end)
        end)

        assert %{timer: nil, next: nil} = :sys.get_state(CertRequests)
        # Many periods later nothing was looked at, asked or reloaded.
        Process.sleep(150)
        assert looks.() == errors + 1
        assert Sim.events(sim) == []
        refute File.exists?(sim.path)
        assert CertRequests.withdraw(@a) == {:error, :not_requested}
        stop_supervised!(CertRequests)
        CertRequests.forget()
      end
    end

    test "leaves no timer when a call finds it out", %{sim: sim} do
      {stat, looks} = stat_says([{:error, :eio}, {:error, :eio}, {:error, :enoent}])

      capture_log(fn ->
        Sim.start_requests!(sim, "", fs: [stat: stat], timers: true, intervals: [period: 100])
        assert CertRequests.status().state == {:fault, "io"}
        assert CertRequests.withdraw(@a) == {:error, :not_requested}
      end)

      assert %{mode: :dormant, timer: nil} = :sys.get_state(CertRequests)
      Process.sleep(200)
      assert looks.() == 3
      assert Sim.events(sim) == []
    end

    test "is not dormant when there was a file [TC69]", %{sim: sim} do
      # One that was never understood: the gateway may hold what it was before.
      File.write!(sim.path, "names: []")

      capture_log(fn ->
        Sim.start_requests!(sim, "")
        # It has read the file.
        assert CertRequests.status().state == {:fault, "not JSON"}
      end)

      File.rm!(sim.path)

      capture_log(fn ->
        assert %{state: {:fault, _}, value: {:unresolved, :lost}} = CertRequests.observe()
      end)
    end

    test "is not dormant when the process before it had a file [TC69]", %{sim: sim} do
      put_file!(sim, file([@a]))
      settled!(sim, "", reload_now())
      stop_supervised!(CertRequests)
      File.rm!(sim.path)

      # The gateway goes on ordering until it has read that the file is gone.
      capture_log(fn ->
        Sim.start_requests!(sim, "", reload_now())

        assert %{value: {:unresolved, :lost}, claimed: [{@a, :requested}]} =
                 CertRequests.observe()
      end)
    end

    test "writes a held file again that is gone after the failure", %{sim: sim} do
      put_file!(sim, file([@a]))
      {:ok, pid} = Agent.start_link(fn -> nil end)
      stat = fn path -> Agent.get(pid, & &1) || File.stat(path) end
      settled!(sim, "", fs: [stat: stat])

      capture_log(fn ->
        Agent.update(pid, fn _ -> {:error, :eio} end)
        assert CertRequests.observe().state == {:fault, "io"}
        Agent.update(pid, fn _ -> nil end)
        File.rm!(sim.path)
        assert %{state: :active, requested: [@a]} = CertRequests.observe()
      end)

      assert Sim.on_disk(sim) == [@a]
    end

    # A system call that returns when the test says so.
    defp hanging(to \\ self()) do
      fn _ ->
        ref = Process.monitor(to)
        send(to, {:stuck, self()})

        receive do
          {:returns, result} -> result
          # The test is over, and the reader must not stay for the next one.
          {:DOWN, ^ref, _, _, _} -> {:error, :eio}
        end
      end
    end

    defp lost!(pid) do
      ref = Process.monitor(pid)
      Process.exit(pid, :kill)
      assert_receive {:DOWN, ^ref, _, _, _}
      wait_until(fn -> Process.whereis(CertRequests) not in [nil, pid] end)
      Process.whereis(CertRequests)
    end

    test "starts without an answer of the file system, with one reader for all looks", %{sim: sim} do
      opts = [fs: [stat: hanging()], read_wait: 30]

      log =
        capture_log(fn ->
          pid = Sim.start_requests!(sim, "", opts)
          assert CertRequests.claim(@a) == {:unresolved, :not_read}
          for _ <- 1..5, do: assert(CertRequests.observe().state == {:fault, "timeout"})
          assert Process.info(pid, :monitors) == {:monitors, []}
          lost!(pid)
          assert CertRequests.observe().state == {:fault, "timeout"}
        end)

      assert log =~ "cannot be used (timeout)"
      assert_received {:stuck, reader}
      refute_received {:stuck, _}
      assert Process.alive?(reader)

      # Its answer is an old one. The next look is made anew.
      ref = Process.monitor(reader)
      send(reader, {:returns, {:error, :eio}})
      assert_receive {:DOWN, ^ref, _, _, _}
      # This one is in time, however long that takes here.
      :sys.replace_state(CertRequests, &%{&1 | read_wait: 15_000})
      look = Task.async(fn -> CertRequests.observe() end)
      assert_receive {:stuck, next}
      send(next, {:returns, {:error, :enoent}})
      assert Task.await(look).state == :dormant
      assert Process.info(Process.whereis(CertRequests), :message_queue_len) |> elem(1) == 0
      assert Sim.events(sim) == []
    end

    test "waits five seconds for the file system", %{sim: sim} do
      Sim.start_requests!(sim, "")
      assert :sys.get_state(CertRequests).read_wait == 5_000
    end

    test "answers a caller that waits less than the start takes", %{sim: sim} do
      caller =
        Task.async(fn ->
          assert_receive {:stuck, reader}
          answer = CertRequests.withdraw(@a, 5)
          assert CertRequests.claim(@a) == {:unresolved, :not_read}
          send(reader, {:returns, {:error, :enoent}})
          answer
        end)

      Sim.start_requests!(sim, "", fs: [stat: hanging(caller.pid)], read_wait: 10_000)
      assert Task.await(caller) == {:error, :unreadable}
      assert CertRequests.withdraw(@a, 15_000) == {:error, :not_requested}
    end

    test "says that it is not known when nothing was published and nobody answers" do
      silent = spawn_link(fn -> Process.sleep(:infinity) end)
      Process.register(silent, CertRequests)
      assert CertRequests.claims(0) == {:unresolved, :not_read}
      {micros, answer} = :timer.tc(fn -> CertRequests.withdraw(@a, 50) end)
      assert answer == {:error, :unknown}
      assert micros >= 50_000
      Process.unregister(CertRequests)
    end
  end

  describe "the supervisor" do
    # In the place of the controller's: its options, and a child after this one.
    defp controller!(opts) do
      children = [{CertSupervisor, [name: nil] ++ opts}, {Agent, fn -> :up end}]
      children = Enum.map(children, &Supervisor.child_spec(&1, []))
      start_supervised!(%{id: :top, start: {Supervisor, :start_link, [children, top()]}})
    end

    # The controller does not wait for the process.
    defp up!, do: wait_until(fn -> Process.whereis(CertRequests) end)

    defp top, do: [strategy: :one_for_one]

    defp ids(top), do: for({id, pid, _, _} <- Supervisor.which_children(top), do: {id, pid})

    test "ends a crash loop of the process below the controller", %{sim: sim} do
      put_file!(sim, file([@a]))
      top = controller!(Sim.options(sim, ""))
      up!()
      CertRequests.status()
      [{Agent, agent}, {CertSupervisor, own}] = ids(top)
      ref = Process.monitor(own)

      capture_log(fn ->
        for _ <- 1..3, do: lost!(Process.whereis(CertRequests))
        assert CertRequests.status().value == :resolved
        Process.exit(Process.whereis(CertRequests), :kill)
        assert_receive {:DOWN, ^ref, _, _, :shutdown}
      end)

      # Neither the controller nor the child beside it was restarted.
      assert ids(top) == [{Agent, agent}]
      assert Process.alive?(agent)
      assert CertRequests.claim(@a) == :requested
      assert CertRequests.withdraw(@a) == {:error, :unreadable}
    end

    test "lets the controller start without the process", %{sim: sim} do
      log =
        capture_log(fn ->
          # `init` raises on these.
          top = controller!(Sim.options(sim, "", intervals: :none))
          assert {Agent, _} = List.keyfind(ids(top), Agent, 0)
          # Then it can be started again by hand.
          wait_until(fn -> match?([{Agent, _}], ids(top)) end)
        end)

      assert log =~ "the certificate requests did not start"
      assert Process.whereis(CertRequests) == nil
    end

    # Its name is taken, so it ends before it starts the process.
    defp nameless!(sim, opts) do
      taken = :"taken_#{System.unique_integer([:positive])}"
      Process.register(self(), taken)
      result = CertSupervisor.start_link([name: taken] ++ Sim.options(sim, "", opts))
      Process.unregister(taken)
      assert Process.whereis(CertRequests) == nil
      result
    end

    test "publishes the first value also when it fails before the process", %{sim: sim} do
      opts = [now: ~U[2027-03-01 00:00:00Z], ops: renewal()]

      for {stat, wait, value} <- [{&File.stat/1, 60_000, nil}, {hanging(), 50, :not_read}] do
        CertRequests.forget()

        capture_log(fn ->
          assert nameless!(sim, read_wait: wait, fs: [stat: stat]) == :ignore
          CertRequests.claims(60_000)
          assert CertRequests.unresolved() == value

          if value,
            do: assert(Certs.renew_due(opts) == {:error, {:unresolved, value}}),
            else: assert({:ok, %{fqdn: @b}} = Certs.renew_due(opts))
        end)
      end

      assert_received {:issued, @b}
      refute_received {:issued, _}
    end

    test "looks once, and not again where there is a value", %{sim: sim} do
      Process.flag(:trap_exit, true)
      {stat, looks} = stat_says([{:error, :enoent}])

      capture_log(fn ->
        # The process was tried, and it did not look again.
        Sim.start_in_vain!(Sim.options(sim, "", intervals: :none, fs: [stat: stat]))
        assert looks.() == 1
        assert nameless!(sim, fs: [stat: stat]) == :ignore
        assert looks.() == 1
      end)

      assert CertRequests.unresolved() == nil
    end

    test "lost during the look, leaves the value of that one look", %{sim: sim} do
      Process.flag(:trap_exit, true)
      options = Sim.options(sim, "", fs: [stat: hanging()])
      {:ok, own} = CertSupervisor.start_link([name: nil] ++ options)
      assert_receive {:stuck, reader}
      Process.exit(own, :kill)
      assert_receive {:EXIT, ^own, :killed}
      assert CertRequests.unresolved() == :not_read
      send(reader, {:returns, {:error, :enoent}})
      assert CertRequests.claims(60_000) == %{}
      assert Process.whereis(CertRequests) == nil
      refute_received {:stuck, _}
      assert {:ok, %{fqdn: @b}} = Certs.issue(@b, ops: renewal())
    end

    # The process that waits for this reader, and publishes what it says.
    defp look_of(reader) do
      {:monitored_by, [look]} = Process.info(reader, :monitored_by)
      look
    end

    # Held after its reader has answered, and before it publishes.
    defp held_answer(reader, result) do
      look = look_of(reader)
      :erlang.suspend_process(look)
      ref = Process.monitor(reader)
      send(reader, {:returns, result})
      assert_receive {:DOWN, ^ref, _, _, _}
      look
    end

    defp let_go!(look) do
      ref = Process.monitor(look)
      :erlang.resume_process(look)
      assert_receive {:DOWN, ^ref, _, _, :normal}
    end

    defp starter(own) do
      {Task, pid, _, _} = List.keyfind(Supervisor.which_children(own), Task, 0)
      pid
    end

    # The sequence of the review (round 7).
    test "lost during the look and started again, is not undone by that look", %{sim: sim} do
      renew = [now: ~U[2027-03-01 00:00:00Z], ops: renewal()]
      options = [name: nil] ++ Sim.options(sim, "", fs: [stat: hanging()])
      top = controller!(options)
      assert_receive {:stuck, reader}
      :ok = Supervisor.terminate_child(top, CertSupervisor)
      old = held_answer(reader, {:error, :eio})

      child = Supervisor.child_spec({CertSupervisor, options}, [])
      assert {:ok, _} = Supervisor.start_child(top, child)
      assert_receive {:stuck, reader}
      send(reader, {:returns, {:error, :enoent}})
      up!()
      assert %{state: :dormant, value: :dormant} = CertRequests.status()

      let_go!(old)
      assert %{state: :dormant, value: :dormant} = CertRequests.status()
      assert CertRequests.unresolved() == nil
      assert {:ok, %{fqdn: @b}} = Certs.issue(@b, renew)
      assert {:ok, %{fqdn: @b}} = Certs.renew_due(renew)
      refute_received {:stuck, _}
    end

    test "of two looks publishes the later one, in either order", %{sim: sim} do
      options = Sim.options(sim, "", fs: [stat: hanging()])

      # The first would permit every name, and then refuse it.
      for {first, second, unresolved} <- [
            {:enoent, :eio, :not_read},
            {:eio, :enoent, nil}
          ],
          first_ends_first? <- [true, false] do
        CertRequests.forget()
        {old, _} = CertRequests.look_first(options)
        assert_receive {:stuck, reader}
        assert held_answer(reader, {:error, first}) == old
        {new, _} = CertRequests.look_first(options)
        assert_receive {:stuck, reader}
        ref = Process.monitor(new)

        if first_ends_first? do
          let_go!(old)
          # It is as if it had not answered.
          assert CertRequests.in_force() == nil
        end

        send(reader, {:returns, {:error, second}})
        assert_receive {:DOWN, ^ref, _, _, :normal}
        assert CertRequests.unresolved() == unresolved
        unless first_ends_first?, do: let_go!(old)
        assert CertRequests.unresolved() == unresolved
        assert CertRequests.in_force()
      end
    end

    test "a look that is out when the process comes up says nothing any more", %{sim: sim} do
      options = Sim.options(sim, "", fs: [stat: hanging()])
      {look, _} = CertRequests.look_first(options)
      assert_receive {:stuck, reader}
      assert held_answer(reader, {:error, :eio}) == look

      test = self()

      spawn_link(fn ->
        {:ok, pid} = CertRequests.start_link(options)
        send(test, {:up, pid})
        Process.sleep(:infinity)
      end)

      assert_receive {:stuck, reader}
      send(reader, {:returns, {:error, :enoent}})
      assert_receive {:up, pid}
      let_go!(look)
      assert %{state: :dormant, value: :dormant} = CertRequests.status()

      # And none begins beside it, not even where there is no value.
      CertRequests.forget()
      {look, _} = CertRequests.look_first(options)
      ref = Process.monitor(look)
      assert_receive {:DOWN, ^ref, _, _, _}
      assert {:error, {:already_started, ^pid}} = CertRequests.start_link(options)
      refute_received {:stuck, _}
      GenServer.stop(pid)
    end

    test "a look gives way to a process that has none before it", %{sim: sim} do
      options = Sim.options(sim, "", fs: [stat: hanging()])
      {look, marked} = CertRequests.look_first(options)
      assert_receive {:stuck, reader}
      assert held_answer(reader, {:error, :eio}) == look
      # The process is there without a look before it.
      {:ok, state, _} = CertRequests.init(marked)
      let_go!(look)
      assert CertRequests.in_force() == nil
      assert state.mode == :active
    end

    # All of them wait for one reader, and then they publish at once.
    @tag :capture_log
    test "gives each look a number of its own, and shows the value of one", %{sim: sim} do
      for first? <- [true, true, true, false, false] do
        # As in a new VM: all of them also want to make the cell, and one is at it.
        CertRequests.forget()
        maker = spawn_link(fn -> receive do: (:go -> :ok) end)

        if first? do
          Process.register(maker, CertRequests.Cell)
          :persistent_term.erase({CertRequests, :cell})
        end

        reader = spawn_link(fn -> receive do: (:go -> :ok) end)
        Process.register(reader, CertRequests.Reader)
        options = Sim.options(sim, "", fs: [stat: fn _ -> {:error, :enoent} end])
        go = self()

        starts =
          for _ <- 1..200 do
            Task.async(fn ->
              send(go, {:ready, self()})
              receive do: (:go -> CertRequests.look_first(options))
            end)
          end

        for task <- starts, do: assert_receive({:ready, pid} when pid == task.pid)
        for task <- starts, do: send(task.pid, :go)
        looks = Task.await_many(starts, 60_000)

        if first? do
          Process.sleep(50)
          assert :persistent_term.get({CertRequests, :cell}, nil) == nil
        end

        send(maker, :go)
        numbers = fn -> for {_, opts} <- looks, do: :atomics.get(opts[:looked], 1) end
        wait_until(fn -> 0 not in numbers.() end)
        assert numbers.() == Enum.uniq(numbers.())
        refs = for {look, _} <- looks, do: Process.monitor(look)
        send(reader, :go)
        for ref <- refs, do: assert_receive({:DOWN, ^ref, _, _, _})
        assert {_, number} = CertRequests.in_force()
        assert number == Enum.max(numbers.())
        # The others have left nothing.
        left = for {{{CertRequests, :published}, n}, _} <- :persistent_term.get(), do: n
        assert Enum.filter(left, &(&1 in numbers.())) == [number]
      end
    end

    # What the start could ask or wait for: whoever has names, files or logs.
    defp all_held(fun) do
      held =
        [:global_name_server, :file_server_2, :logger, Mjolnir.VMRegistry.PIDPartition0] ++
          [Mjolnir.Deploy.Registry, Mjolnir.StateStore]

      held = for name <- held, pid = Process.whereis(name), do: pid
      assert length(held) == 6
      for pid <- held, do: :erlang.suspend_process(pid)

      try do
        fun.()
      after
        for pid <- held, do: :erlang.resume_process(pid)
      end
    end

    test "starts what comes after it while all it could wait for is held", %{sim: sim} do
      options = Sim.options(sim, "", fs: [stat: hanging()], read_wait: 60_000)
      # The reader of an earlier look, and with it the look of this one.
      reader = spawn_link(fn -> receive do: (:go -> :ok) end)
      Process.register(reader, CertRequests.Reader)
      children = [{CertSupervisor, [name: nil] ++ options}, {Agent, fn -> :up end}]
      children = Enum.map(children, &Supervisor.child_spec(&1, []))
      test = self()

      above =
        spawn_link(fn ->
          receive do: (:go -> :ok)
          {:ok, top} = Supervisor.start_link(children, top())
          send(test, {:started, top})
          receive do: (:stop -> Supervisor.stop(top))
          send(test, :stopped)
        end)

      top =
        all_held(fn ->
          send(above, :go)
          assert_receive {:started, top}, 5_000
          assert {Agent, _} = List.keyfind(ids(top), Agent, 0)
          assert CertRequests.in_force() == nil
          top
        end)

      send(reader, :go)
      assert_receive {:stuck, reader}
      send(reader, {:returns, {:error, :enoent}})
      up!()
      assert CertRequests.status().value == :dormant
      assert {CertSupervisor, _} = List.keyfind(ids(top), CertSupervisor, 0)
      send(above, :stop)
      assert_receive :stopped
    end

    # So it waits for no process, whichever it is, but for its own supervisor to be
    # there, which is as with every supervisor.
    test "asks nobody on its way, and hears from its supervisor alone", %{sim: sim} do
      options = [name: nil] ++ Sim.options(sim, "", fs: [stat: hanging()])
      test = self()
      tracer = spawn_link(fn -> collect_sent({%{}, []}, nil) end)

      above =
        spawn_link(fn ->
          receive do: (:go -> :ok)
          flags = [:send, :receive, :set_on_spawn]
          :erlang.trace(self(), true, [{:tracer, tracer} | flags])
          {:ok, own} = CertSupervisor.start_link(options)
          :erlang.trace(self(), false, flags)
          send(test, {:started, own})
          Process.sleep(:infinity)
        end)

      send(tracer, {:of, above})
      send(above, :go)
      assert_receive {:started, own}
      assert_receive {:stuck, _}
      ref = :erlang.trace_delivered(:all)
      assert_receive {:trace_delivered, :all, ^ref}
      send(tracer, {:sent, self()})
      assert_receive {:sent, {sent, heard}}
      assert [{:ack, ^own, _}] = heard
      assert Map.get(sent, above, []) == []
      # The supervisor tells the one who started it that it is there.
      assert Map.fetch!(sent, own) == [above]
      Process.unlink(above)
      Process.exit(above, :kill)
    end

    defp collect_sent({sent, heard} = all, of) do
      receive do
        {:trace, from, :send, _, to} ->
          collect_sent({Map.update(sent, from, [to], &[to | &1]), heard}, of)

        {:trace, ^of, :receive, message} ->
          collect_sent({sent, [message | heard]}, of)

        {:trace, _, _, _} ->
          collect_sent(all, of)

        {:of, of} ->
          collect_sent(all, of)

        {:sent, to} ->
          send(to, {:sent, all})
      end
    end

    # A look that has not begun when a later one is over finds the value there.
    test "a look that comes to run last does not look", %{sim: sim} do
      options = Sim.options(sim, "", fs: [stat: fn _ -> {:error, :enoent} end])
      {first, _} = CertRequests.look_first(options)
      wait_until(fn -> CertRequests.in_force() end)
      ref = Process.monitor(first)
      assert_receive {:DOWN, ^ref, _, _, _}
      before = CertRequests.in_force()
      {late, _} = CertRequests.look_first(Sim.options(sim, "", fs: [stat: hanging()]))
      ref = Process.monitor(late)
      assert_receive {:DOWN, ^ref, _, _, _}
      refute_received {:stuck, _}
      assert CertRequests.in_force() == before
    end

    test "goes on when the task that waits for the look is lost", %{sim: sim} do
      top = controller!(Sim.options(sim, "", fs: [stat: hanging()]))
      assert_receive {:stuck, reader}
      {CertSupervisor, own} = List.keyfind(ids(top), CertSupervisor, 0)

      # Also when it is told to end, and nobody else is.
      for reason <- [:kill, :shutdown, {:shutdown, :gone}] do
        Process.exit(last = starter(own), reason)
        wait_until(fn -> starter(own) not in [last, :restarting] end)
      end

      send(reader, {:returns, {:error, :enoent}})
      up!()
      assert CertRequests.status().value == :dormant
      assert List.keyfind(ids(top), CertSupervisor, 0) == {CertSupervisor, own}
      refute_received {:stuck, _}
    end

    test "ends when that task is lost again and again, and can be started by hand", %{sim: sim} do
      options = Sim.options(sim, "", fs: [stat: hanging()])
      top = controller!(options)
      assert_receive {:stuck, reader}
      {CertSupervisor, own} = List.keyfind(ids(top), CertSupervisor, 0)

      capture_log(fn ->
        for _ <- 1..3 do
          Process.exit(last = starter(own), :kill)
          wait_until(fn -> starter(own) not in [last, :restarting] end)
        end

        Process.exit(starter(own), :kill)
        wait_until(fn -> match?([{Agent, _}], ids(top)) end)
      end)

      send(reader, {:returns, {:error, :enoent}})
      assert CertRequests.claims(60_000) == %{}
      child = Supervisor.child_spec({CertSupervisor, [name: nil] ++ options}, [])
      assert {:ok, _} = Supervisor.start_child(top, child)
      # There is a value, so the process looks.
      assert_receive {:stuck, reader}
      send(reader, {:returns, {:error, :enoent}})
      up!()
      assert CertRequests.status().value == :dormant
    end

    # The look before the start is lost without a word. So the process looks, and
    # the task is lost when it has asked for the process.
    test "looks for a look that was lost, and again before a restart", %{sim: sim} do
      top = controller!(Sim.options(sim, "", fs: [stat: hanging()]))
      assert_receive {:stuck, reader}
      {CertSupervisor, own} = List.keyfind(ids(top), CertSupervisor, 0)
      task = starter(own)
      Process.exit(look_of(reader), :kill)
      wait_until(fn -> match?({:monitored_by, [^own]}, Process.info(reader, :monitored_by)) end)
      Process.exit(task, :kill)
      send(reader, {:returns, {:error, :eio}})
      assert_receive {:stuck, reader}
      send(reader, {:returns, {:error, :enoent}})
      up!()
      assert CertRequests.status().value == :dormant

      # The next task finds the process there.
      wait_until(fn -> starter(own) not in [task, :restarting] end)
      wait_until(fn -> within?(starter(own), Process, :sleep) end)
      assert List.keyfind(ids(top), CertSupervisor, 0) == {CertSupervisor, own}
      refute_received {:stuck, _}

      pid = Process.whereis(CertRequests)
      Process.exit(pid, :kill)
      assert_receive {:stuck, reader}
      assert Process.whereis(CertRequests) == nil
      send(reader, {:returns, {:error, :enoent}})
      up!()
    end

    test "looks again before each restart of the process", %{sim: sim} do
      gate = gated()
      stat = fn path -> with :ok <- gate(gate, path), do: File.stat(path) end
      controller!(Sim.options(sim, "", fs: [stat: stat], read_wait: 30_000))
      up!()
      assert CertRequests.status().value == :dormant
      shut(gate)
      Process.exit(Process.whereis(CertRequests), :kill)
      assert_receive {:gate, held}
      # The process has a look of its own. This is the one before it.
      assert Process.whereis(CertRequests) == nil
      open(gate)
      send(held, {:go, {:error, :enoent}})
      wait_until(fn -> Process.whereis(CertRequests) end)
    end

    test "publishes unresolved when that look raises, and nothing else is there", %{sim: sim} do
      log =
        capture_log(fn ->
          assert nameless!(sim, read_wait: :none) == :ignore
          wait_until(fn -> CertRequests.in_force() end)
        end)

      assert log =~ "the look before the start failed"
      value = :persistent_term.get(CertRequests.in_force())
      assert value.state == {:unresolved, :not_read}
    end

    test "starts the controller while the look is held", %{sim: sim} do
      # That it returns says so: the look ends after this.
      top = controller!(Sim.options(sim, "", fs: [stat: hanging()], read_wait: 60_000))
      assert_receive {:stuck, reader}
      assert {Agent, _} = List.keyfind(ids(top), Agent, 0)
      refute CertRequests.in_force()
      opts = [now: ~U[2027-03-01 00:00:00Z], ops: renewal()]
      assert Certs.issue(@b, opts) == refused(:not_read)
      refute_received {:issued, _}
      send(reader, {:returns, {:error, :enoent}})
      up!()
    end

    test "comes up behind a look that hangs, with one reader", %{sim: sim} do
      capture_log(fn ->
        controller!(Sim.options(sim, "", fs: [stat: hanging()], read_wait: 50))
        assert_receive {:stuck, reader}
        up!()
        assert CertRequests.observe().state == {:fault, "timeout"}
        assert Process.whereis(CertRequests.Reader) == reader
        lost!(Process.whereis(CertRequests))
        assert CertRequests.observe().state == {:fault, "timeout"}
        opts = [now: ~U[2027-03-01 00:00:00Z], ops: renewal()]
        assert Certs.issue(@b, opts) == refused(:not_read)
      end)

      refute_received {:stuck, _}
      refute_received {:issued, _}
    end
  end

  # The nightly renewal is a call into the node and may come at any time.
  describe "a renewal during the start [TC45]" do
    defp renewal(test \\ self()) do
      %{
        list_certs: fn ->
          {:ok,
           [
             %{host: @b, not_after: "Mar  2 12:00:00 2027 GMT"},
             %{host: @c, not_after: "Mar  5 12:00:00 2027 GMT"}
           ]}
        end,
        issue_cmd: fn host ->
          send(test, {:issued, host})
          {:ok, %{cert: "C", key: "K", not_after: "2027-06-01T00:00:00Z"}}
        end,
        ensure: fn _, _, _, _ -> {:ok, :installed} end
      }
    end

    defp files_of(fun) do
      test = self()
      {:module, :file} = Code.ensure_loaded(:file)
      :erlang.trace(test, true, [:call, {:tracer, tracer = spawn_link(fn -> collect([]) end)}])
      :erlang.trace_pattern({:file, :_, :_}, true, [])
      result = fun.()
      :erlang.trace(test, false, [:call])
      :erlang.trace_pattern({:file, :_, :_}, false, [])
      ref = :erlang.trace_delivered(test)
      assert_receive {:trace_delivered, ^test, ^ref}
      send(tracer, {:calls, test})
      assert_receive {:calls, calls}
      {result, calls}
    end

    defp collect(calls) do
      receive do
        {:trace, _, :call, call} -> collect([call | calls])
        {:calls, from} -> send(from, {:calls, calls})
      end
    end

    defmodule OfThisNode do
      def log(%{msg: {:string, line}}, %{config: %{test: test}}),
        do: send(test, {:logged, IO.chardata_to_string(line)})

      def log(_, _), do: :ok
    end

    test "before the claims are known issues nothing, and reads no file" do
      opts = [now: ~U[2027-03-01 00:00:00Z], ops: renewal(), first_wait: 60]

      for {call, result} <- [
            {fn -> Certs.renew_due(opts) end, {:error, {:unresolved, :not_read}}},
            {fn -> catch_error(Certs.renew_due!(opts)) end, failed(:not_read)},
            {fn -> Certs.issue(@b, opts) end, refused(:not_read)},
            {fn -> CertRequests.listed?(@b) end, false},
            {fn -> CertRequests.allow_list() end, []}
          ] do
        capture_log(fn -> assert files_of(call) == {result, []} end)
      end

      refute_received {:issued, _}
    end

    defp failed(reason),
      do: %RuntimeError{message: "cert renewal failed: {:unresolved, #{inspect(reason)}}"}

    # The timer calls by `rpc`: the caller's group leader is on a node that halts
    # after the answer, and the handler of a release drops what belongs to one.
    # What `fun` returns, and the lines that were logged on this node.
    defp called_from_afar(fun) do
      # NEW_PID_EXT: the node as an atom, then the id, the serial and the creation.
      remote = :erlang.binary_to_term(<<131, 88, 119, 9, "gone@gone", 1::32, 0::32, 1::32>>)
      assert node(remote) == :gone@gone

      filters = [remote_gl: {&:logger_filters.remote_gl/2, :stop}]
      config = %{config: %{test: self()}, filters: filters, filter_default: :log}

      on_exit(fn ->
        :logger.remove_handler(:of_this_node)
        Logger.delete_module_level(Certs)
      end)

      # The tests run at `:warning`.
      :ok = Logger.put_module_level(Certs, :all)
      :ok = :logger.add_handler(:of_this_node, OfThisNode, config)

      {result, _} =
        with_log(fn ->
          Task.async(fn ->
            Process.group_leader(self(), remote)
            Logger.error("lost before")
            result = fun.()
            # The run leaves the caller as it was.
            Logger.error("lost after")
            result
          end)
          |> Task.await()
        end)

      :ok = :logger.remove_handler(:of_this_node)
      {result, logged()}
    end

    defp logged do
      receive do
        {:logged, line} -> [line | logged()]
      after
        0 -> []
      end
    end

    test "logs on this node what a caller on another one would lose" do
      opts = [now: ~U[2027-03-01 00:00:00Z], ops: renewal(), first_wait: 0]

      assert {{:error, {:unresolved, :not_read}}, ["cert renew: nothing is renewed" <> _]} =
               called_from_afar(fn -> Certs.renew_due(opts) end)
    end

    test "logs on this node that a claimed block is left out", %{sim: sim} do
      File.write!(sim.path, file([@b, @c]))
      capture_log(fn -> Sim.start_requests!(sim, "") && CertRequests.status() end)
      opts = [now: ~U[2027-03-01 00:00:00Z], ops: renewal()]

      assert called_from_afar(fn -> Certs.renew_due(opts) end) ==
               {{:ok, :none},
                [
                  "cert renew: #{@b} has a certificate request, its [[cert]] is not renewed",
                  "cert renew: #{@c} has a certificate request, its [[cert]] is not renewed",
                  "cert renew: none due"
                ]}
    end

    test "logs on this node that none is due", %{sim: sim} do
      Sim.start_requests!(sim, "")
      opts = [now: ~U[2020-03-01 00:00:00Z], ops: renewal()]

      assert called_from_afar(fn -> Certs.renew_due!(opts) end) ==
               {:none, ["cert renew: none due"]}
    end

    test "logs on this node what the issue and the install log, and how it ends", %{sim: sim} do
      Sim.start_requests!(sim, "")
      ops = renewal()

      says = fn line, result ->
        Logger.error(line)
        result
      end

      ops = %{
        ops
        | issue_cmd: &says.("the one-shot", ops.issue_cmd.(&1)),
          ensure: fn _, _, _, _ -> says.("the install", {:error, :eacces}) end
      }

      opts = [now: ~U[2027-03-01 00:00:00Z], ops: ops]

      assert called_from_afar(fn -> Certs.renew_due(opts) end) ==
               {{:error, {:ensure_failed, :eacces}},
                ["cert renew: issuing #{@b}", "the one-shot", "the install"]}

      unreadable = %{app_for_domain: fn _ -> nil end, read_alias: fn _ -> {:error, :eio} end}
      opts = [now: ~U[2027-03-01 00:00:00Z], ops: Map.merge(ops, unreadable)]

      assert called_from_afar(fn -> Certs.renew_due(opts) end) ==
               {{:error, :alias_index_unreadable},
                ["cert renew: alias index unreadable for #{@b}"]}
    end

    test "leaves the logger's metadata of its caller as it was, also when it raises" do
      fails = %{renewal() | list_certs: fn -> raise "no list" end}

      for metadata <- [%{}, %{request_id: "r"}, %{gl: Process.group_leader()}] do
        :logger.set_process_metadata(metadata)
        assert_raise RuntimeError, "no list", fn -> Certs.renew_due(ops: fails) end
        assert :logger.get_process_metadata() == metadata
      end
    end

    # A clock on which time passes only when the run waits, or when a test calls
    # its second function. What is due by then happens before that returns: each
    # of `events` is `{at, fun}`.
    defp timeline(events \\ []) do
      {:ok, time} = Agent.start_link(fn -> {0, Enum.sort_by(events, &elem(&1, 0))} end)

      sleep = fn ms ->
        due =
          Agent.get_and_update(time, fn {now, events} ->
            {due, rest} = Enum.split_while(events, &(elem(&1, 0) <= now + ms))
            {due, {now + ms, rest}}
          end)

        for {_, happen} <- due, do: happen.()
      end

      {fn -> Agent.get(time, &elem(&1, 0)) end, sleep}
    end

    defp time({now, _}), do: now.()

    # On this one no bound is ever reached.
    defp stopped, do: {fn -> 0 end, fn _ -> Process.sleep(1) end}

    # The look that `reader` is for ends, and has published.
    defp answered(reader, result \\ {:error, :enoent}) do
      ref = reader |> look_of() |> Process.monitor()
      send(reader, {:returns, result})
      assert_receive {:DOWN, ^ref, _, _, :normal}
      assert CertRequests.in_force()
    end

    # A look that is out, without a supervisor.
    defp look!(sim) do
      {_, _} = CertRequests.look_first(Sim.options(sim, "", fs: [stat: hanging()]))
      assert_receive {:stuck, reader}
      reader
    end

    # Whether `pid` is in a function of `module`, or in that `function`.
    defp within?(pid, module, function) do
      {:current_stacktrace, stack} = Process.info(pid, :current_stacktrace)
      Enum.any?(stack, fn {m, f, _, _} -> m == module and function == f end)
    end

    # The unit of the controller is started before the application is ready, so
    # the call comes while the first look is held. This one goes by the clock of
    # the machine.
    test "waits for the first look, and renews when there is no file", %{sim: sim} do
      renew = [now: ~U[2027-03-01 00:00:00Z], ops: renewal()]

      log =
        capture_log(fn ->
          controller!(Sim.options(sim, "", fs: [stat: hanging()], read_wait: 60_000))
          assert_receive {:stuck, reader}
          assert CertRequests.claim(@b) == {:unresolved, :not_read}
          # The API does not wait.
          assert Certs.issue(@b, renew) == refused(:not_read)
          run = Task.async(fn -> Certs.renew_due(renew) end)
          wait_until(fn -> within?(run.pid, CertRequests, :await_first) end)
          answered(reader)
          assert {:ok, %{fqdn: @b}} = Task.await(run, 15_000)
        end)

      refute log =~ "nothing is renewed"
      assert_received {:issued, @b}
      refute_received {:issued, _}
    end

    test "ends when the first look takes too long, and not before", %{sim: sim} do
      log =
        capture_log(fn ->
          controller!(Sim.options(sim, "", fs: [stat: hanging()], read_wait: 100))
          renew = [now: ~U[2027-03-01 00:00:00Z], ops: renewal(), clock: stopped()]
          assert Certs.renew_due(renew) == {:error, {:unresolved, :not_read}}
          # Its own bound cannot have ended it, and there is a value.
          assert CertRequests.in_force()
          assert_received {:stuck, _}
        end)

      assert [_, _] = String.split(log, "nothing is renewed")
      refute_received {:issued, _}
    end

    # As at a start: the registry comes after the look, by `fun`.
    defp without_registry(fun) do
      # A task that fails takes the test with it, and then nothing below is run.
      on_exit(&registry!/0)
      :ok = Supervisor.terminate_child(Mjolnir.Deploy.Supervisor, Mjolnir.Deploy.Registry)
      fun.()
    after
      registry!()
    end

    defp registry! do
      case Supervisor.restart_child(Mjolnir.Deploy.Supervisor, Mjolnir.Deploy.Registry) do
        {:ok, _} -> :ok
        {:error, :running} -> :ok
      end
    end

    # The registry has its name while it still reads its records.
    defmodule SlowRegistry do
      use GenServer

      def init(test) do
        send(test, {:loading, self()})
        receive do: (:loaded -> {:ok, nil})
      end

      def handle_call(:list, _, state), do: {:reply, [], state}
    end

    # The sequence of the review (round 6): the registry begins to load while the
    # look is out, and is asked when it is not ready yet.
    test "renews when a slow look and a slow registry meet", %{sim: sim} do
      registry = [SlowRegistry, self(), [name: Mjolnir.Deploy.Registry, timeout: 60_000]]
      options = Sim.options(sim, "", fs: [stat: hanging()], read_wait: 60_000)

      children = [
        Supervisor.child_spec({CertSupervisor, [name: nil] ++ options}, []),
        %{id: :registry, start: {GenServer, :start_link, registry}}
      ]

      without_registry(fn ->
        test = self()

        above =
          spawn_link(fn ->
            {:ok, top} = Supervisor.start_link(children, top())
            send(test, :started)
            receive do: (:stop -> Supervisor.stop(top))
            send(test, :stopped)
          end)

        assert_receive {:stuck, reader}

        run =
          Task.async(fn ->
            Certs.renew_due(
              now: ~U[2027-03-01 00:00:00Z],
              ops: renewal(test),
              clock: stopped()
            )
          end)

        # The look has not ended, and does not hold it up.
        assert_receive {:loading, registry}
        wait_until(fn -> within?(run.pid, CertRequests, :await_first) end)
        answered(reader)

        wait_until(fn ->
          Process.info(registry, :message_queue_len) == {:message_queue_len, 1}
        end)

        refute_received {:issued, _}
        refute_received :started
        send(registry, :loaded)
        assert {:ok, %{fqdn: @b}} = Task.await(run, 15_000)
        assert_receive :started
        send(above, :stop)
        assert_receive :stopped
      end)

      assert_received {:issued, @b}
      refute_received {:issued, _}
    end

    # The bound is on what the run waits, and not on what it does.
    test "does not count the listing of the blocks as waiting", %{sim: sim} do
      Sim.start_requests!(sim, "")

      without_registry(fn ->
        clock = timeline([{1_100, &registry!/0}])
        opts = [ops: listing_for(clock, 700), clock: clock, first_wait: 500]
        assert {:ok, %{fqdn: @b}} = Certs.renew_due([now: ~U[2027-03-01 00:00:00Z]] ++ opts)
        assert time(clock) == 1_100
      end)
    end

    defp listing_for({_, sleep}, ms) do
      real = renewal()

      %{
        real
        | list_certs: fn ->
            sleep.(ms)
            real.list_certs.()
          end
      }
    end

    test "waits for a registry that comes after the look", %{sim: sim} do
      without_registry(fn ->
        reader = look!(sim)
        clock = timeline([{500, fn -> answered(reader) end}, {900, &registry!/0}])
        opts = [now: ~U[2027-03-01 00:00:00Z], ops: listing_for(clock, 150), clock: clock]
        assert {:ok, %{fqdn: @b}} = Certs.renew_due(opts)
        assert time(clock) == 900
      end)

      assert_received {:issued, @b}
      refute_received {:issued, _}
    end

    test "that comes after the look waits for the registry too", %{sim: sim} do
      Sim.start_requests!(sim, "")

      without_registry(fn ->
        clock = timeline([{200, &registry!/0}])
        opts = [now: ~U[2027-03-01 00:00:00Z], ops: renewal(), clock: clock]
        assert {:ok, %{fqdn: @b}} = Certs.renew_due(opts)
        assert time(clock) == 200
      end)
    end

    test "ends without the registry as it did before, at the bound", %{sim: sim} do
      Sim.start_requests!(sim, "")
      now = ~U[2027-03-01 00:00:00Z]
      late = ~U[2020-03-01 00:00:00Z]

      without_registry(fn ->
        clock = timeline()
        opts = [now: now, ops: renewal(), first_wait: 300, clock: clock]
        reason = catch_exit(Certs.renew_due(opts))
        assert {:noproc, {GenServer, :call, [Mjolnir.Deploy.Registry, :list, _]}} = reason
        assert time(clock) == 300

        # Without a host to renew it is not called, and nothing waits for it.
        clock = timeline()
        assert Certs.renew_due(now: late, ops: renewal(), clock: clock) == {:ok, :none}
        assert time(clock) == 0

        # Nor does any other caller, and the bound would be ten seconds.
        {micros, _} = :timer.tc(fn -> catch_exit(Certs.app_for_domain(@b)) end)
        assert micros < 10_000_000
      end)

      refute_received {:issued, _}
    end

    test "waits once for the look and the registry together", %{sim: sim} do
      without_registry(fn ->
        reader = look!(sim)
        clock = timeline([{700, fn -> answered(reader) end}])
        opts = [now: ~U[2027-03-01 00:00:00Z], ops: renewal(), first_wait: 1_000, clock: clock]
        assert {:noproc, _} = catch_exit(Certs.renew_due(opts))
        assert time(clock) == 1_000
      end)

      refute_received {:issued, _}
    end

    # The timer calls it without options.
    test "waits ten seconds for a value that does not come" do
      for {opts, bound} <- [{[], 10_000}, {[first_wait: 300], 300}] do
        clock = timeline()
        opts = [now: ~U[2027-03-01 00:00:00Z], ops: renewal(), clock: clock] ++ opts
        unresolved = {:error, {:unresolved, :not_read}}
        log = capture_log(fn -> assert Certs.renew_due(opts) == unresolved end)
        assert time(clock) == bound
        assert [_, _] = String.split(log, "nothing is renewed")
      end

      refute_received {:issued, _}
    end

    test "goes by the clock of the machine" do
      {now, sleep} = CertRequests.clock()
      before = now.()
      sleep.(20)
      assert now.() - before >= 20
      before = now.()
      assert CertRequests.claims(30) == {:unresolved, :not_read}
      assert now.() - before >= 30
    end

    test "does not wait once there is a value, whatever it says", %{sim: sim} do
      clock = timeline()
      opts = [now: ~U[2027-03-01 00:00:00Z], ops: renewal(), clock: clock]
      # Unresolved, and the look of the process after it is held.
      File.write!(sim.path, file([]))
      looks = :counters.new(1, [])
      hang = hanging()

      stat = fn path ->
        :counters.add(looks, 1, 1)
        if :counters.get(looks, 1) == 2, do: hang.(path), else: File.stat(path)
      end

      Sim.start_requests!(sim, "", fs: [stat: stat])
      assert_receive {:stuck, reader}

      log =
        capture_log(fn ->
          assert Certs.renew_due(opts) == {:error, {:unresolved, :not_read}}
        end)

      assert log =~ "nothing is renewed"
      send(reader, {:returns, File.stat(sim.path)})
      assert CertRequests.status().value == :resolved
      assert {:ok, %{fqdn: @b}} = Certs.renew_due(opts)

      # A process that is lost leaves its value to the run.
      stop_supervised!(CertRequests)
      assert {:ok, %{fqdn: @b}} = Certs.renew_due(opts)
      assert time(clock) == 0
    end

    # The claims change while the blocks are listed, and again while the host that
    # was chosen is looked up.
    test "chooses once, by the claims after the listing", %{sim: sim} do
      File.write!(sim.path, file([@b]))
      capture_log(fn -> Sim.start_requests!(sim, "") end)
      CertRequests.status()
      key = CertRequests.in_force()
      before = Sim.value()
      assert before.claims == %{@b => :requested}
      stop_supervised!(CertRequests)
      ops = renewal()

      :persistent_term.put(key, %{before | claims: %{@c => :requested}})

      listing = fn ->
        :persistent_term.put(key, before)
        ops.list_certs.()
      end

      looked_up = fn _ ->
        :persistent_term.put(key, %{before | claims: %{}})
        nil
      end

      ops =
        Map.merge(ops, %{
          list_certs: listing,
          app_for_domain: looked_up,
          read_alias: fn _ -> :not_found end
        })

      log =
        capture_log(fn ->
          assert %{fqdn: @c} = Certs.renew_due!(now: ~U[2027-03-01 00:00:00Z], ops: ops)
        end)

      assert log =~ "#{@b} has a certificate request"
      refute log =~ "#{@c} has a certificate request"
      assert_received {:issued, @c}
      refute_received {:issued, _}
    end

    defmodule AskedRegistry do
      use GenServer
      def init(test), do: {:ok, test}

      def handle_call(:list, _, test) do
        send(test, :asked)
        {:reply, [], test}
      end
    end

    # The release before listed the blocks and asked the registry (steer 46).
    test "is later by what the look takes longer than the listing", %{sim: sim} do
      test = self()
      # The look, the listing, and when the registry is asked.
      times = [
        {1, 500, 500},
        {499, 500, 500},
        {500, 500, 500},
        {501, 500, 501},
        {907, 500, 907},
        {2, 1, 2}
      ]

      without_registry(fn ->
        start_supervised!(%{
          id: :asked,
          start: {GenServer, :start_link, [AskedRegistry, test, [name: Mjolnir.Deploy.Registry]]}
        })

        for {look, listing, asked_at} <- times do
          CertRequests.forget()
          reader = look!(sim)
          clock = timeline([{look, fn -> answered(reader) end}])
          ops = listing_for(clock, listing)

          listed = fn ->
            send(test, {:listing, time(clock)})
            ops.list_certs.()
          end

          issued = fn host ->
            assert_received :asked
            send(test, {:asked_at, time(clock)})
            ops.issue_cmd.(host)
          end

          opts = [now: ~U[2027-03-01 00:00:00Z], clock: clock]
          opts = [ops: %{ops | list_certs: listed, issue_cmd: issued}] ++ opts
          assert {:ok, %{fqdn: @b}} = Certs.renew_due(opts)
          assert_received {:listing, 0}
          assert_received {:asked_at, ^asked_at}
        end

        stop_supervised!(:asked)
      end)
    end

    # The log of a block that is left out comes while the run chooses.
    defmodule SlowChoice do
      def log(%{msg: {:string, line}}, %{config: %{sleep: sleep}}) do
        if IO.chardata_to_string(line) =~ "has a certificate request", do: sleep.(5_000)
      end

      def log(_, _), do: :ok
    end

    test "does not count the choice of the block as waiting", %{sim: sim} do
      File.write!(sim.path, file([@b]))
      capture_log(fn -> Sim.start_requests!(sim, "") && CertRequests.status() end)
      key = CertRequests.in_force()
      value = :persistent_term.get(key)
      assert value.claims == %{@b => :requested}
      stop_supervised!(CertRequests)
      CertRequests.forget()

      without_registry(fn ->
        reader = look!(sim)

        published = fn ->
          answered(reader)
          :persistent_term.put(CertRequests.in_force(), value)
        end

        # 400 of the 1,000 are for the look, and 600 for the registry.
        clock = {_, sleep} = timeline([{400, published}, {5_900, &registry!/0}])
        on_exit(fn -> :logger.remove_handler(:slow_choice) end)
        :ok = :logger.add_handler(:slow_choice, SlowChoice, %{config: %{sleep: sleep}})
        opts = [now: ~U[2027-03-01 00:00:00Z], ops: renewal(), first_wait: 1_000, clock: clock]
        capture_log(fn -> assert {:ok, %{fqdn: @c}} = Certs.renew_due(opts) end)
        assert time(clock) == 5_900
      end)
    end

    test "reads the claims once", %{sim: sim} do
      Sim.start_requests!(sim, "")
      CertRequests.status()
      tracer = spawn_link(fn -> collect([]) end)
      {:module, _} = Code.ensure_loaded(CertRequests)
      :erlang.trace_pattern({CertRequests, :claims, :_}, true, [])
      :erlang.trace(self(), true, [:call, {:tracer, tracer}])
      opts = [now: ~U[2027-03-01 00:00:00Z], ops: renewal()]
      assert {:ok, %{fqdn: @b}} = Certs.renew_due(opts)
      :erlang.trace(self(), false, [:call])
      :erlang.trace_pattern({CertRequests, :claims, :_}, false, [])
      test = self()
      ref = :erlang.trace_delivered(test)
      assert_receive {:trace_delivered, ^test, ^ref}
      send(tracer, {:calls, test})
      assert_receive {:calls, [{CertRequests, :claims, [_, _]}]}
    end

    test "a listing that fails ends it at once" do
      clock = timeline()
      opts = [clock: clock, ops: %{renewal() | list_certs: fn -> {:error, :unreadable} end}]
      assert Certs.renew_due(opts) == {:error, :unreadable}
      assert time(clock) == 0
    end

    defp refused(reason) do
      detail =
        case reason do
          :not_read -> "the requests file has not been read, or cannot be"
          :unreadable -> "the requests file is no valid list"
          :not_durable -> "the requests file could not be synced to the disk"
          :lost -> "the record of the requested names was lost while the controller ran"
        end

      body = %{error: "certificate_requests_unresolved", reason: reason, detail: detail}
      {:error, {:refused, 503, body}}
    end

    test "reads no requests file and asks no process without a list and a file", %{sim: sim} do
      Sim.start_requests!(sim, "")
      # It has published, and does no more from here on.
      :sys.suspend(CertRequests)
      now = ~U[2027-03-01 00:00:00Z]

      # The one call is that of the release before: the winner's alias.
      assert {{:ok, %{fqdn: @b}}, [{:file, :read_file, [alias_path, _]}]} =
               files_of(fn -> Certs.renew_due(now: now, ops: renewal()) end)

      assert alias_path =~ "/aliases/"
      assert_received {:issued, @b}
      refute File.exists?(sim.path)
      # The tracer does see one.
      assert {_, [_ | _]} = files_of(fn -> File.stat(sim.path) end)
    end

    test "leaves a claimed block out and takes the next", %{sim: sim} do
      File.write!(sim.path, file([@b]))
      # The first question to the gateway does not come back.
      Sim.set(sim, answer: :slow)
      capture_log(fn -> Sim.start_requests!(sim, "") end)
      wait_until(fn -> CertRequests.claim(@b) == :requested end)
      ops = renewal()

      log =
        capture_log(fn ->
          assert {:ok, %{fqdn: @c}} =
                   Certs.renew_due(now: ~U[2027-03-01 00:00:00Z], ops: ops)

          assert {:error, {:name_has_certificate_request, :requested}} =
                   Certs.issue(@b, ops: ops)
        end)

      assert log =~ "#{@b} has a certificate request"
      assert_received {:issued, @c}
      refute_received {:issued, _}
    end

    test "once it is published, no file is read, also while the process restarts", %{sim: sim} do
      Sim.start_requests!(sim, [@a])
      {:ok, :added} = request(@a)
      stop_supervised!(CertRequests)
      File.write!(sim.path, file([@b]))
      assert {CertRequests.claim(@a), CertRequests.claim(@b)} == {:requested, nil}
    end
  end

  describe "a request" do
    test "writes one row and the next answer acknowledges it [TC1]", %{sim: sim} do
      settled!(sim, [@a])
      assert request(@a) == {:ok, :added}

      assert %{"version" => 1, "write" => write, "withdrawing" => [], "names" => [row]} = doc(sim)
      assert write =~ ~r/\A[0-9a-f]{32}\z/

      assert %{"name" => @a, "binding" => "app", "binding_ref" => "shop"} = row
      assert row["requested_by"] == "localhost"
      assert is_integer(row["requested_unix"])
      assert File.stat!(sim.path).mode |> Bitwise.band(0o777) == 0o640
      assert Path.wildcard(sim.path <> ".*") == []

      assert %{acknowledged: {:yes, _}, durability: :ok} = CertRequests.observe()
      assert Sim.count(sim, :reload) == 1
      assert CertRequests.claim(@a) == :requested
    end

    test "fifty at once are fifty rows, in the order of admission [TC3]", %{sim: sim} do
      all = names(50)
      settled!(sim, all, allow_max: 50, rows_max: 50)

      order =
        all
        |> Enum.map(&Task.async(fn -> request(&1) end))
        |> Enum.map(&Task.await/1)

      assert Enum.uniq(order) == [{:ok, :added}]
      assert Enum.sort(Sim.on_disk(sim)) == Enum.sort(all)
      assert Enum.map(CertRequests.list(), & &1["name"]) == Sim.on_disk(sim)

      # Order of admission, seen without a race.
      asked = for {:ask, name} when is_binary(name) <- Sim.events(sim), do: name
      assert asked == Sim.on_disk(sim)
    end

    test "the same again changes no byte and observes [TC8]", %{sim: sim} do
      all = names(16)
      settled!(sim, all)
      for name <- all, do: {:ok, :added} = request(name)
      CertRequests.observe()
      before = bytes(sim)
      Sim.clear(sim)
      assert request("n3.example.com") == {:ok, :present}
      CertRequests.status()
      assert bytes(sim) == before
      assert Sim.events(sim) == [{:ask, nil}]
    end

    test "another binding or caller updates the row and orders nothing [TC27]", %{sim: sim} do
      settled!(sim, [@a, @b], reload_now())
      request(@a)
      request(@b)
      [first, _] = CertRequests.list()
      other = %{binding: "site", binding_ref: "blog", requested_by: "someone"}
      assert request(@a, other) == {:ok, :updated}
      assert Sim.on_disk(sim) == [@a, @b]
      [row, _] = CertRequests.list()

      assert row ==
               Map.merge(first, %{
                 "binding" => "site",
                 "binding_ref" => "blog",
                 "requested_by" => "someone"
               })

      assert %{acknowledged: {:yes, _}, withdrawing: []} = CertRequests.observe()
    end

    test "only the names of the list are taken", %{sim: sim} do
      settled!(sim, [@a])
      assert request(@b) == {:error, :not_listed}
      refute File.exists?(sim.path)
    end
  end

  test "another binding keeps the name in the list, so nothing is ordered [TC27]", %{sim: sim} do
    settled!(sim, [@a], reload_now())
    {:ok, :added} = request(@a)
    CertRequests.observe()
    assert Sim.count(sim, :order) == 1
    {:ok, :updated} = request(@a, %{binding: "site", binding_ref: "blog", requested_by: "x"})
    assert {:yes, _} = CertRequests.observe().acknowledged
    assert Sim.get(sim, :sha256) == Sim.digest(bytes(sim))
    assert Sim.count(sim, :order) == 1
  end

  test "a binding that is no text is not written, and the process goes on", %{sim: sim} do
    settled!(sim, [@a, @b])
    {:ok, :added} = request(@a)
    CertRequests.observe()
    {before, pid} = {bytes(sim), Process.whereis(CertRequests)}

    for ref <- [7, %{"x" => 1}, <<0xFF, "x">>, {:a, 1}], name <- [@a, @b] do
      log =
        capture_log(fn ->
          # The one is there with its old binding, and the other is not there.
          error = if name == @a, do: :not_updated, else: :unwritable
          assert request(name, %{@info | binding_ref: ref}) == {:error, error}
        end)

      assert log =~ "could not be read back"
      assert bytes(sim) == before
      assert CertRequests.status().claimed == [{@a, :requested}]
      assert %{state: :active, acknowledged: {:yes, _}} = CertRequests.observe()
    end

    assert Process.whereis(CertRequests) == pid
  end

  test "the gateway's group gets the file [TC1]", %{sim: sim} do
    test = self()

    chown = fn tmp, uid, gid ->
      send(test, {:chown, Path.dirname(tmp), uid, gid})
      :ok
    end

    settled!(sim, [@a], fs: [chown: chown])
    {:ok, :added} = request(@a)
    dir = sim.dir
    assert_received {:chown, ^dir, 0, 988}
    assert Bitwise.band(File.stat!(sim.path).mode, 0o777) == 0o640

    # What stands there when no test does.
    {:ok, state, _} = CertRequests.init(path: sim.path, allow: [@a])
    assert state.fs.chown == (&:file.change_owner/3)
  end

  describe "a full file [TC4, TC22, TC52]" do
    test "found with more rows than may be written, it is a fault [TC22]", %{sim: sim} do
      over = file(names(9), for(i <- 1..8, do: "w#{i}.example.com"))
      exact = file(names(9), for(i <- 1..7, do: "w#{i}.example.com"))

      # At the start.
      File.write!(sim.path, over)
      log = capture_log(fn -> Sim.start_requests!(sim, [@a]) && CertRequests.status() end)
      assert log =~ "more than 16 rows"
      assert request(@a) == {:error, :unreadable}
      assert CertRequests.withdraw("n1.example.com") == {:error, :unreadable}
      assert bytes(sim) == over

      # In the place of the file of a running process.
      File.write!(sim.path, exact)
      Sim.restart_requests!(sim, [@a])
      assert %{state: :active, requested_count: 9} = CertRequests.status()
      File.write!(sim.path, over)
      capture_log(fn -> assert {:fault, "more than 16 rows"} = CertRequests.observe().state end)
      assert bytes(sim) == over
      # The claims of before stand.
      assert length(CertRequests.status().claimed) == 17
    end

    test "row 17 is refused and the bytes stay", %{sim: sim} do
      settled!(sim, names(16))
      for name <- names(16), do: {:ok, :added} = request(name)
      before = bytes(sim)
      Sim.restart_requests!(sim, [@a | names(15)])
      assert request(@a) == {:error, :full}
      assert request("n1.example.com") == {:ok, :present}
      assert bytes(sim) == before
    end

    test "names being withdrawn count", %{sim: sim} do
      put_file!(sim, file(names(14), [@b, @c]))
      # The turns of both go on, so neither withdrawal ends.
      Sim.set(sim, running: [@b, @c])
      Sim.start_requests!(sim, [@a])
      CertRequests.observe()
      before = bytes(sim)
      assert request(@a) == {:error, :full}
      assert bytes(sim) == before

      Sim.set(sim, running: [@c])
      CertRequests.observe()
      assert [{@c, _}] = CertRequests.status().withdrawing
      assert request(@a) == {:ok, :added}
    end

    test "a write over one MiB is refused, whatever the gateway would say", %{sim: sim} do
      settled!(sim, [@a])
      request(@a)
      before = bytes(sim)
      big = String.duplicate("x", 1024 * 1024)
      assert request(@a, %{@info | binding_ref: big}) == {:error, :full}
      assert bytes(sim) == before
      assert [%{"binding_ref" => "shop"}] = CertRequests.list()
    end
  end

  describe "admission of a new name" do
    test "files of the old path refuse it before anything is asked [TC53]", %{sim: sim} do
      settled!(sim, ["a-b.example.com", @a, @b])

      for {parent, make} <- [
            {"installed", &File.mkdir_p!/1},
            {"issued", &File.mkdir_p!/1},
            {"installed", &File.write!(&1, "a file")},
            {"issued", &File.ln_s!("/nowhere", &1)}
          ] do
        dir = Path.join([sim.dir, parent, @a])
        File.mkdir_p!(Path.dirname(dir))
        make.(dir)
        assert request(@a) == {:error, {:old_path_files, dir}}
        File.rm_rf!(dir)
      end

      # Two names with one slug are both refused.
      shared = Path.join([sim.dir, "installed", "a-b.example.com"])
      assert Mjolnir.Gateway.Certs.slugify("a--b.example.com") == Path.basename(shared)
      File.mkdir_p!(shared)
      assert request("a-b.example.com") == {:error, {:old_path_files, shared}}

      assert Sim.events(sim) == []
      refute File.exists?(sim.path)

      # A name that is in the file is not looked at again.
      {:ok, :added} = request(@b)
      File.mkdir_p!(Path.join([sim.dir, "installed", @b]))
      assert request(@b) == {:ok, :present}
    end

    test "a place that cannot be examined refuses it [TC53]", %{sim: sim} do
      settled!(sim, [@a])
      File.write!(Path.join(sim.dir, "issued"), "not a directory")
      assert {:error, {:old_path_files, _}} = request(@a)
    end

    test "a directory in the store refuses it, with a certificate and without [TC55]", %{sim: sim} do
      settled!(sim, [@a, @b])
      Sim.set(sim, directories: [@a])
      Sim.store(sim, @b)
      assert request(@a) == {:error, :stored_directory}
      assert request(@b) == {:error, :stored_directory}
      refute File.exists?(sim.path)
      Sim.set(sim, directories: [])
      assert request(@a) == {:ok, :added}
    end

    test "no answer refuses a new name and not one that is in the file [TC55]", %{sim: sim} do
      settled!(sim, [@a, @b])
      {:ok, :added} = request(@b)
      before = bytes(sim)

      for answer <- [:absent, :foreign, :broken, :bad_request] do
        Sim.set(sim, answer: answer)

        capture_log(fn ->
          assert request(@a) == {:error, :store_unobserved}
          assert request(@b) == {:ok, :present}
        end)

        assert bytes(sim) == before
      end
    end
  end

  describe "the reload" do
    test "the process is killed between the rename and the reload [TC5]", %{sim: sim} do
      {test, armed} = {self(), :atomics.new(1, [])}

      rename = fn from, to ->
        result = File.rename(from, to)

        if :atomics.exchange(armed, 1, 0) == 1 do
          send(test, :renamed)
          Process.sleep(:infinity)
        end

        result
      end

      Sim.start_requests!(sim, [@a], timers: true, intervals: [poll: 10], fs: [rename: rename])
      wait_until(fn -> match?({:yes, _}, CertRequests.status().acknowledged) end)
      Sim.clear(sim)
      :atomics.put(armed, 1, 1)
      caller = Task.async(fn -> request(@a) end)
      assert_receive :renamed
      assert Sim.on_disk(sim) == [@a]
      assert Sim.count(sim, :reload) == 0

      writer = Process.whereis(CertRequests)
      Process.exit(writer, :kill)
      assert Task.await(caller) == {:error, :unknown}

      # Nobody calls it.
      wait_until(fn -> Sim.get(sim, :names) == [@a] end)
      wait_until(fn -> Process.whereis(CertRequests) not in [nil, writer] end)

      assert %{claimed: [{@a, :requested}], durability: :ok} = CertRequests.status()
      wait_until(fn -> match?({:yes, _}, CertRequests.status().acknowledged) end)
      assert Sim.count(sim, :reload) == 1
    end

    test "the interval counts the reads and the reload in it", %{sim: sim} do
      {clock, advance} = clocked()

      # A read takes a second and a reload three.
      Sim.set(sim, before_answer: fn _ -> advance.(1_000) end)

      reload = fn ->
        advance.(3_000)
        Sim.signal(sim)
      end

      Sim.start_requests!(sim, [@a], clock ++ [reload: reload])
      [clock: read] = clock
      next = fn -> :sys.get_state(CertRequests).next end
      CertRequests.observe()

      at = read.()
      CertRequests.observe()
      assert read.() == at + 1_000
      assert next.() == at + 60_000

      # After a reload that took longer than the pause, at once.
      advance.(60_000)
      Sim.hold(sim, file([]))
      Sim.clear(sim)
      CertRequests.observe()
      assert Sim.count(sim, :reload) == 1
      assert next.() == read.()

      # An owed one comes when its ten seconds end, whatever the read took.
      Sim.set(sim, reloads: :dropped)
      Sim.hold(sim, file([]))
      :sys.replace_state(CertRequests, &%{&1 | intervals: %{&1.intervals | poll: 60_000}})
      reloaded = :sys.get_state(CertRequests).reloaded_at
      CertRequests.observe()
      assert next.() == reloaded + 10_000
    end

    test "a timer that comes late does not move the ones after it", %{sim: sim} do
      {clock, advance} = clocked()
      Sim.start_requests!(sim, [@a], clock ++ [timers: true])
      CertRequests.observe()
      CertRequests.observe()
      %{next: next, timer: {_, ref}} = :sys.get_state(CertRequests)
      advance.(next + 700)
      send(CertRequests, {:observe, ref})
      assert :sys.get_state(CertRequests).next == next + 60_000
    end

    test "a process that died before it reloads at its next start [TC5]", %{sim: sim} do
      File.write!(sim.path, file([@a]))
      Sim.start_requests!(sim, [@a])
      CertRequests.observe()
      assert %{acknowledged: {:yes, _}, durability: :ok} = CertRequests.observe()
      assert Sim.count(sim, :reload) == 1
      assert Sim.get(sim, :names) == [@a]
    end

    test "it does so without being asked [TC5]", %{sim: sim} do
      File.write!(sim.path, file([@a]))
      Sim.start_requests!(sim, [@a], timers: true, intervals: [poll: 10])
      wait_until(fn -> Sim.get(sim, :names) == [@a] end)
      wait_until(fn -> match?({:yes, _}, CertRequests.status().acknowledged) end)
    end

    test "a refused one is tried again, ten times at ten seconds, then at five minutes [TC6]",
         %{sim: sim} do
      {clock, advance} = clocked()
      settled!(sim, [@a], clock)
      Sim.set(sim, reloads: :refused)
      {:ok, :added} = request(@a)
      CertRequests.observe()
      assert Sim.count(sim, :reload) == 1

      for n <- 2..10 do
        advance.(9_999)
        CertRequests.observe()
        assert Sim.count(sim, :reload) == n - 1
        advance.(1)
        CertRequests.observe()
        assert Sim.count(sim, :reload) == n

        assert {:no, %{last_read: "refused", last_kind: "io"}} =
                 CertRequests.status().acknowledged
      end

      advance.(299_999)
      CertRequests.observe()
      assert Sim.count(sim, :reload) == 10
      advance.(1)
      Sim.set(sim, reloads: :auto)
      CertRequests.observe()
      assert Sim.count(sim, :reload) == 11
      assert {:yes, _} = CertRequests.observe().acknowledged
    end

    test "without an answer there is one per change and one at the start [TC11]", %{sim: sim} do
      {clock, advance} = clocked()
      Sim.set(sim, answer: :foreign)
      put_file!(sim, file([@a, @b]))
      Sim.start_requests!(sim, [@a], clock)

      hour = fn ->
        for _ <- 1..60 do
          advance.(60_000)
          CertRequests.observe()
        end
      end

      log = capture_log(hour)
      assert Sim.count(sim, :reload) == 1
      assert Sim.count(sim, :ask) >= 60
      assert CertRequests.status().acknowledged == {:unknown, "peer"}
      # Said once and not sixty times.
      assert length(String.split(log, "in force is unknown")) <= 2

      request(@a, %{@info | binding_ref: "other"})
      hour.()
      assert Sim.count(sim, :reload) == 2
    end

    test "two changes inside ten seconds owe one when they end [TC35]", %{sim: sim} do
      {clock, advance} = clocked()
      settled!(sim, [@a, @b, @c], clock)
      # One that is lost, so that every later one is this process's own doing.
      {:ok, :added} = request(@a)
      CertRequests.observe()
      assert Sim.count(sim, :reload) == 1

      {:ok, :added} = request(@b)
      {:ok, :added} = request(@c)
      CertRequests.observe()
      assert {:no, _} = CertRequests.status().acknowledged
      assert Sim.count(sim, :reload) == 1

      advance.(10_000)
      CertRequests.observe()
      assert Sim.count(sim, :reload) == 2
      assert {:yes, _} = CertRequests.observe().acknowledged
      assert Sim.get(sim, :sha256) == Sim.digest(bytes(sim))
    end

    test "an agreement that is lost later is won again [TC35]", %{sim: sim} do
      {clock, advance} = clocked()
      settled!(sim, [@a], clock)
      old = file([])
      {:ok, :added} = request(@a)
      assert {:yes, _} = CertRequests.observe().acknowledged

      for lose <- [
            fn -> Sim.hold(sim, old) end,
            fn ->
              Sim.set(sim, source: "none", sha256: nil, names: [], last: {"refused", "io"})
            end
          ] do
        advance.(60_000)
        lose.()
        Sim.clear(sim)
        assert {:no, _} = CertRequests.observe().acknowledged
        assert Sim.count(sim, :reload) == 1
        assert {:yes, _} = CertRequests.observe().acknowledged
      end
    end

    test "the socket goes and comes back with the old list during a withdrawal [TC35]", %{
      sim: sim
    } do
      {clock, advance} = clocked()
      settled!(sim, [@a], clock)
      {:ok, :added} = request(@a)
      CertRequests.observe()
      advance.(60_000)
      Sim.set(sim, reloads: :dropped)
      assert CertRequests.withdraw(@a, 500) == :pending
      Sim.set(sim, answer: :foreign)
      advance.(60_000)
      CertRequests.observe()
      Sim.set(sim, answer: nil, reloads: :auto)
      Sim.clear(sim)
      advance.(60_000)
      CertRequests.observe()
      assert Sim.count(sim, :reload) == 1
      CertRequests.observe()
      assert CertRequests.claim(@a) == nil
    end

    test "the process observes by itself", %{sim: sim} do
      Sim.start_requests!(sim, [@a],
        timers: true,
        intervals: [again: 20, period: 20, poll: 10, reload_gap: 1]
      )

      {:ok, :added} = request(@a)
      wait_until(fn -> match?({:yes, _}, CertRequests.status().acknowledged) end)
      Sim.hold(sim, file([]))
      wait_until(fn -> Sim.get(sim, :names) == [@a] end)
    end

    test "the periods are those of the contract", %{sim: sim} do
      {clock, advance} = clocked()
      Sim.start_requests!(sim, [@a], clock ++ [timers: false])
      next = fn -> :sys.get_state(CertRequests).next end

      # An agreement that is new, and one that has lasted.
      {:ok, :added} = request(@a)
      CertRequests.observe()
      CertRequests.observe()
      now = 5_000_000
      advance.(now)
      Sim.set(sim, reloads: :dropped)
      Sim.hold(sim, file([]))
      CertRequests.observe()
      assert next.() - now == 1_000
      Sim.load(sim)
      CertRequests.observe()
      assert next.() - now == 5_000
      CertRequests.observe()
      assert next.() - now == 60_000
    end
  end

  defp wait_until(fun, left \\ 1_500)
  defp wait_until(_, 0), do: flunk("it did not happen")

  defp wait_until(fun, left) do
    unless fun.() do
      Process.sleep(10)
      wait_until(fun, left - 1)
    end
  end

  describe "a write that fails" do
    # Each of these files says `:ok` until `broken` holds its name.
    defp breaking(broken, sim) do
      check = fn what, real ->
        fn path ->
          Agent.update(broken, &%{&1 | calls: [{what, path == sim.path} | &1.calls]})
          if what in Agent.get(broken, & &1.now), do: {:error, :eio}, else: real.(path)
        end
      end

      sync = fn _ -> :ok end

      [
        fs: [
          chown: fn _, 0, 988 -> :ok end,
          sync_file: check.(:sync_file, sync),
          sync_dir: check.(:sync_dir, sync)
        ]
      ]
    end

    defp broken do
      {:ok, pid} = Agent.start_link(fn -> %{now: [], calls: []} end)
      pid
    end

    defp break(pid, what), do: Agent.update(pid, &%{&1 | now: List.wrap(what), calls: []})

    test "before the rename leaves the file and the list as they were [TC10]", %{sim: sim} do
      broken = broken()
      settled!(sim, [@a, @b], breaking(broken, sim))
      {:ok, :added} = request(@a)
      before = bytes(sim)
      break(broken, :sync_file)

      log = capture_log(fn -> assert request(@b) == {:error, :unwritable} end)
      assert log =~ "cannot be written"
      assert bytes(sim) == before
      assert Enum.map(CertRequests.list(), & &1["name"]) == [@a]
      assert CertRequests.claim(@b) == nil
      assert Path.wildcard(sim.path <> ".*") == []

      # A withdrawal that was not written is none.
      capture_log(fn -> assert CertRequests.withdraw(@a, 15_000) == {:error, :unwritable} end)
      assert bytes(sim) == before
      assert %{withdrawing: [], claimed: [{@a, :requested}]} = CertRequests.status()
    end

    test "after the rename is uncertain, and the same request repairs it [TC36]", %{sim: sim} do
      broken = broken()
      settled!(sim, [@a], breaking(broken, sim))
      break(broken, :sync_dir)

      capture_log(fn -> assert request(@a) == {:error, :uncertain} end)
      assert Sim.on_disk(sim) == [@a]
      assert %{durability: :owed, requested: [@a]} = CertRequests.status()
      # Reconciliation went on: the gateway has the list.
      assert Sim.get(sim, :names) == [@a]

      written = bytes(sim)
      # Retries that fail again change no byte.
      for _ <- 1..3, do: assert(request(@a) == {:error, :uncertain})
      assert bytes(sim) == written
      # The observation that each of them owed is behind us.
      CertRequests.status()
      break(broken, [])
      assert request(@a) == {:ok, :present}
      assert CertRequests.status().durability == :ok
      assert bytes(sim) == written
    end

    test "a withdrawal whose sync fails is uncertain and not pending [TC36, TC48]", %{sim: sim} do
      broken = broken()
      settled!(sim, [@a], breaking(broken, sim) ++ reload_now())
      {:ok, :added} = request(@a)
      CertRequests.observe()
      Sim.set(sim, running: [@a])
      break(broken, :sync_dir)

      # Told at once, and the same call again is told the same.
      for _ <- 1..3 do
        capture_log(fn ->
          {micros, answer} = :timer.tc(fn -> CertRequests.withdraw(@a, 5_000) end)
          assert answer == {:error, :uncertain}
          assert micros < 2_000_000
        end)
      end

      assert doc(sim)["withdrawing"] == [@a]
      assert %{durability: :owed, claimed: [{@a, :withdrawing}]} = CertRequests.status()

      # Nor is it pending for a caller that the process does not get to.
      :sys.suspend(CertRequests)
      assert CertRequests.withdraw(@a, 20) == {:error, :unknown}
      :sys.resume(CertRequests)
      # The call it did not get to, and its observation, are behind us.
      assert CertRequests.status().durability == :owed
      assert CertRequests.status().durability == :owed

      # Synced, it is durable: pending, also when the process is lost or busy.
      break(broken, [])
      assert CertRequests.withdraw(@a, 500) == :pending
      assert CertRequests.status().durability == :ok
      :sys.suspend(CertRequests)
      assert CertRequests.withdraw(@a, 20) == :pending
      :sys.resume(CertRequests)

      # A restart does not know whether the file it finds was synced.
      break(broken, :sync_dir)

      capture_log(fn ->
        Sim.restart_requests!(sim, [@a], breaking(broken, sim) ++ reload_now())
        assert CertRequests.withdraw(@a, 5_000) == {:error, :uncertain}
      end)

      break(broken, [])
      assert CertRequests.withdraw(@a, 500) == :pending
      Sim.set(sim, running: [])
      CertRequests.observe()
      assert CertRequests.claim(@a) == nil
    end

    test "a sync that another write owes does not undo a withdrawal", %{sim: sim} do
      broken = broken()
      settled!(sim, [@a, @b], breaking(broken, sim) ++ reload_now())
      {:ok, :added} = request(@a)
      CertRequests.observe()
      Sim.set(sim, running: [@a])
      assert CertRequests.withdraw(@a, 500) == :pending
      break(broken, :sync_dir)

      capture_log(fn ->
        assert request(@b) == {:error, :uncertain}
        assert CertRequests.withdraw(@a, 500) == :pending
      end)
    end

    test "of a row that is there does not say that the row is not", %{sim: sim} do
      broken = broken()
      [fs: fs] = breaking(broken, sim)
      {stat, stop} = faulty()
      settled!(sim, [@a, @b], fs: [stat: stat] ++ fs)
      {:ok, :added} = request(@a)
      CertRequests.observe()
      before = bytes(sim)
      other = %{@info | binding_ref: "blog"}

      break(broken, :sync_file)
      capture_log(fn -> assert request(@a, other) == {:error, :not_updated} end)
      # Nothing is owed by a change that was not made.
      assert request(@a) == {:ok, :present}

      stop.(true)
      capture_log(fn -> assert {:fault, "io"} = CertRequests.observe().state end)
      stop.(false)

      capture_log(fn ->
        assert request(@a) == {:error, :unconfirmed}
        assert request(@a, other) == {:error, :not_updated}
        # That one is new, and it is not written.
        assert request(@b) == {:error, :unwritable}
        assert %{requested: [@a], claimed: [{@a, :requested}]} = CertRequests.status()
        # Its withdrawal is not written, and is no withdrawal.
        assert CertRequests.withdraw(@a, 15_000) == {:error, :unwritable}
        assert CertRequests.claim(@a) == :requested
      end)

      assert bytes(sim) == before
      break(broken, [])
      assert request(@a) == {:ok, :present}

      # The same with a withdrawal that is in the file.
      Sim.set(sim, running: [@a])
      assert CertRequests.withdraw(@a, 500) == :pending
      break(broken, :sync_file)
      stop.(true)
      capture_log(fn -> CertRequests.observe() end)
      stop.(false)
      capture_log(fn -> assert CertRequests.withdraw(@a, 15_000) == {:error, :unconfirmed} end)
      assert %{claimed: [{@a, :withdrawing}]} = CertRequests.status()
      assert doc(sim)["withdrawing"] == [@a]
    end

    # A file system that says of the file what it is, or fails to.
    defp faulty do
      bad = :atomics.new(1, [])

      stat = fn path ->
        if :atomics.get(bad, 1) == 1, do: {:error, :eio}, else: File.stat(path)
      end

      {stat, &:atomics.put(bad, 1, if(&1, do: 1, else: 0))}
    end

    test "a row that is in no file is not called written", %{sim: sim} do
      broken = broken()
      settled!(sim, [@a], breaking(broken, sim))
      {:ok, :added} = request(@a)
      CertRequests.status()
      File.rm!(sim.path)
      break(broken, :sync_file)
      capture_log(fn -> assert request(@a) == {:error, :unconfirmed} end)
      refute File.exists?(sim.path)
    end

    test "a process lost before or after the rename leaves it unknown", %{sim: sim} do
      for {step, on_disk?} <- [chown: false, sync_dir: true] do
        File.rm(sim.path)
        Sim.load(sim)
        test = self()

        gate = fn ->
          send(test, {:at, step})
          Process.sleep(:infinity)
        end

        fs =
          case step do
            :chown -> [chown: fn _, _, _ -> gate.() end]
            :sync_dir -> [sync_dir: fn _ -> gate.() end]
          end

        # Not restarted, so that the file is as the lost process left it.
        CertRequests.forget()
        options = Sim.options(sim, [@a], fs: fs)
        {:ok, pid} = GenServer.start(CertRequests, options, name: CertRequests)
        caller = Task.async(fn -> request(@a) end)
        assert_receive {:at, ^step}, 1_000
        Process.exit(pid, :kill)
        assert Task.await(caller) == {:error, :unknown}
        assert File.exists?(sim.path) == on_disk?
      end
    end

    test "after the rename is repaired by the next observation too [TC36]", %{sim: sim} do
      broken = broken()
      settled!(sim, [@a], breaking(broken, sim))
      break(broken, :sync_dir)
      capture_log(fn -> request(@a) end)
      # The observation that the request makes by itself is over.
      CertRequests.status()
      break(broken, [])
      assert CertRequests.observe().durability == :ok
      assert {:sync_dir, false} in Agent.get(broken, & &1.calls)
      assert {:sync_file, true} in Agent.get(broken, & &1.calls)
    end

    test "a file found at the start is synced before it counts as durable", %{sim: sim} do
      broken = broken()
      put_file!(sim, file([], [@a]))
      break(broken, :sync_dir)
      Sim.start_requests!(sim, "", breaking(broken, sim))
      assert %{durability: :owed, withdrawing: [{@a, :durability}]} = CertRequests.observe()
      break(broken, [])
      CertRequests.observe()
      assert %{claimed: [], durability: :ok} = CertRequests.status()
    end

    test "a write between the last rewrite and its sync ends the withdrawal [TC36, TC48]", %{
      sim: sim
    } do
      log_info!()
      broken = broken()
      settled!(sim, [@a, @b], breaking(broken, sim) ++ reload_now())
      {:ok, :added} = request(@a)
      CertRequests.observe()
      Sim.set(sim, running: [@a])
      waiting = Task.async(fn -> CertRequests.withdraw(@a, 5_000) end)
      wait_until(fn -> CertRequests.claim(@a) == :withdrawing end)
      CertRequests.observe()

      # The name goes out of the file, and the directory is not synced.
      break(broken, :sync_dir)
      Sim.set(sim, running: [])
      capture_log(fn -> CertRequests.observe() end)
      assert doc(sim)["withdrawing"] == []
      assert %{durability: :owed, claimed: [{@a, :withdrawing}]} = CertRequests.status()

      # The next writer call syncs it, before any observation.
      break(broken, [])
      log = capture_log(fn -> assert request(@b) == {:ok, :added} end)
      assert length(String.split(log, "withdrawal of #{@a} is complete")) == 2
      assert Task.await(waiting) == :complete
      assert %{durability: :ok, claimed: [{@b, :requested}]} = CertRequests.status()

      again = capture_log(fn -> for _ <- 1..3, do: CertRequests.observe() end)
      refute again =~ "is complete"
      assert request(@a) == {:ok, :added}
    end

    test "a withdrawn name that an edit puts back is not released", %{sim: sim} do
      broken = broken()
      put_file!(sim, file([], [@a]))
      Sim.start_requests!(sim, "", breaking(broken, sim))
      :sys.replace_state(CertRequests, &%{&1 | releasing: [@a], durability: :owed})
      File.write!(sim.path, file([@a]))
      log_info!()
      log = capture_log(fn -> CertRequests.observe() end)
      refute log =~ "is complete"
      assert CertRequests.claim(@a) == :requested
    end

    test "the last rewrite of a withdrawal fails, and the claim stays [TC48]", %{sim: sim} do
      broken = broken()
      put_file!(sim, file([], [@a]))
      Sim.set(sim, running: [@a])
      Sim.start_requests!(sim, "", breaking(broken, sim))
      CertRequests.observe()
      before = bytes(sim)

      Sim.set(sim, running: [])
      break(broken, :sync_file)
      for _ <- 1..3, do: capture_log(fn -> CertRequests.observe() end)
      assert CertRequests.claim(@a) == :withdrawing
      assert bytes(sim) == before

      break(broken, [])
      CertRequests.observe()
      assert CertRequests.claim(@a) == nil
    end

    test "a last rewrite without its directory sync is not the end either", %{sim: sim} do
      broken = broken()
      # Durable up to the final rewrite: its sync is the second one of the run.
      calls = :counters.new(1, [])
      put_file!(sim, file([], [@a]))

      sync_dir = fn _ ->
        :counters.add(calls, 1, 1)
        if :counters.get(calls, 1) == 1, do: :ok, else: Agent.get(broken, &reply(&1.now))
      end

      break(broken, :sync_dir)
      Sim.start_requests!(sim, "", fs: [sync_dir: sync_dir])
      capture_log(fn -> CertRequests.observe() end)
      assert doc(sim)["withdrawing"] == []

      assert %{claimed: [{@a, :withdrawing}], withdrawing: [{@a, :durability}]} =
               CertRequests.status()

      Agent.update(broken, &%{&1 | now: []})
      CertRequests.observe()
      assert CertRequests.claim(@a) == nil
    end

    defp reply([]), do: :ok
    defp reply(_), do: {:error, :eio}
  end

  # The file is without the name and a crash of the host could bring back the one
  # with it. The process that knew so is lost.
  describe "a process lost before the end of a withdrawal is durable [TC48]" do
    # The process that resolved the value knows the name, the next one does not
    # know what else there may be.
    defp still_claimed!(claim \\ {:unresolved, :not_durable}) do
      assert CertRequests.claim(@a) == claim
      status = CertRequests.status()
      assert {@a, :withdrawing} in status.claimed
      assert [{@a, _}] = status.withdrawing
      assert status.durability == :owed
      assert CertRequests.withdraw(@a, 500) == :pending
      assert request(@a) == {:error, :withdrawal_in_progress}

      expected =
        with {:unresolved, reason} <- claim,
             do: refused(reason),
             else: (_ -> {:error, {:name_has_certificate_request, claim}})

      assert Certs.issue(@a, ops: renewal()) == expected
      refute_received {:issued, _}
    end

    defp released! do
      assert %{durability: :ok, withdrawing: [], claimed: []} = CertRequests.status()
      assert {:ok, _} = Certs.issue(@a, ops: renewal())
      assert_received {:issued, @a}
      assert CertRequests.withdraw(@a, 15_000) == {:error, :not_requested}
    end

    # Durable up to the last rewrite, and that one is renamed and not synced.
    defp unsynced!(sim, broken, opts \\ []) do
      put_file!(sim, file(opts[:names] || [], [opts[:leaving] || @a]))
      calls = :counters.new(1, [])

      sync_dir = fn _ ->
        :counters.add(calls, 1, 1)
        if :counters.get(calls, 1) == 1, do: :ok, else: Agent.get(broken, &reply(&1.now))
      end

      break(broken, :sync_dir)
      fs = [sync_dir: sync_dir] ++ Keyword.get(opts, :fs, [])
      pid = Sim.start_requests!(sim, opts[:allow] || [@a], fs: fs)
      CertRequests.observe()
      assert doc(sim)["withdrawing"] == []
      pid
    end

    test "leaves the claim to the next one, until a sync works", %{sim: sim} do
      broken = broken()

      capture_log(fn ->
        pid = unsynced!(sim, broken)
        still_claimed!(:withdrawing)
        # Each of them tries the sync, and it fails.
        pid = lost!(pid)
        CertRequests.observe()
        still_claimed!()
        lost!(pid)
        CertRequests.observe()
        still_claimed!()
      end)

      Agent.update(broken, &%{&1 | now: []})
      CertRequests.observe()
      released!()
    end

    test "also when it is lost inside that sync", %{sim: sim} do
      put_file!(sim, file([], [@a]))
      test = self()
      calls = :counters.new(1, [])

      sync_dir = fn _ ->
        :counters.add(calls, 1, 1)

        case :counters.get(calls, 1) do
          1 ->
            :ok

          2 ->
            send(test, {:lost, self()})
            Process.sleep(:infinity)

          _ ->
            if :persistent_term.get(test, true), do: {:error, :eio}, else: :ok
        end
      end

      on_exit(fn -> :persistent_term.erase(test) end)

      capture_log(fn ->
        Sim.start_requests!(sim, [@a], fs: [sync_dir: sync_dir])
        assert_receive {:lost, pid}
        assert doc(sim)["withdrawing"] == []
        lost!(pid)
        CertRequests.observe()
        still_claimed!()
      end)

      :persistent_term.put(test, false)
      CertRequests.observe()
      released!()
    end

    test "with a file that cannot be read, or is gone, in between [TC69]", %{sim: sim} do
      broken = broken()

      # Neither the file as it was nor its absence ends this, and no sync does.
      still_lost! = fn ->
        assert %{state: {:fault, _}, claimed: [{@a, :withdrawing}]} = CertRequests.status()
        assert %{state: {:unresolved, :lost}, releasing: [@a]} = Sim.value()
        assert CertRequests.withdraw(@a, 15_000) == {:error, :unreadable}
        assert request(@a) == {:error, :unreadable}
        assert Certs.issue(@a, ops: renewal()) == refused(:lost)
        refute_received {:issued, _}
      end

      capture_log(fn ->
        pid = unsynced!(sim, broken)
        good = bytes(sim)
        File.write!(sim.path, "names: []")
        pid = lost!(pid)
        assert %{state: {:fault, _}, claimed: [{@a, :withdrawing}]} = CertRequests.observe()
        assert CertRequests.claim(@a) == {:unresolved, :unreadable}
        File.write!(sim.path, good)
        CertRequests.observe()
        still_lost!.()
        assert bytes(sim) == good

        Agent.update(broken, &%{&1 | now: []})
        File.rm!(sim.path)
        lost!(pid)
        CertRequests.observe()
        still_lost!.()
        Sim.load(sim)
        CertRequests.observe()
        still_lost!.()
        refute File.exists?(sim.path)
      end)
    end
  end

  describe "a file that cannot be used" do
    @unusable [
      {"not JSON", "names: []"},
      {"another version", ~s({"version":2,"names":[]})},
      {"a row without a name", ~s({"version":1,"names":[{"binding":"app"}]})},
      {"a name that is none", ~s({"version":1,"names":[{"name":"a/b"}]})},
      {"a key twice", ~s({"version":1,"names":[],"names":[]})},
      {"a name twice",
       ~s({"version":1,"names":[{"name":"a.example.com"},{"name":"a.example.com"}]})},
      {"a name in both lists",
       ~s({"version":1,"names":[{"name":"a.example.com"}],"withdrawing":["a.example.com"]})}
    ]

    test "refuses every call and keeps its bytes [TC9, TC51]", %{sim: sim} do
      for {label, text} <- @unusable do
        File.write!(sim.path, text)
        log = capture_log(fn -> Sim.start_requests!(sim, [@a]) && CertRequests.status() end)
        assert log =~ "cannot be used", label
        assert request(@a) == {:error, :unreadable}, label
        assert CertRequests.withdraw(@a) == {:error, :unreadable}, label
        assert {:fault, _} = CertRequests.observe().state
        assert bytes(sim) == text, label
        assert Sim.events(sim) == [], label
        stop_supervised!(CertRequests)
        CertRequests.forget()
      end
    end

    test "that is over one MiB, or no file at all, is not read", %{sim: sim} do
      File.write!(sim.path, file([@a]) <> String.duplicate(" ", 1024 * 1024))
      capture_log(fn -> Sim.start_requests!(sim, [@a]) end)
      assert CertRequests.status().state == {:fault, "too large"}
      File.rm!(sim.path)
      File.mkdir!(sim.path)
      capture_log(fn -> Sim.restart_requests!(sim, [@a]) end)
      assert CertRequests.status().state == {:fault, "not a regular file"}
    end

    @corpus "native/mjolnir_gateway/tests/fixtures/cert-requests"

    # The gateway skips a row it does not understand and keeps the last of two
    # values of a key. This process takes none of these files: it would write
    # them again without what the gateway did not see.
    @stricter ~w(a-key-twice a-name-twice members-of-a-later-version rows-that-are-no-names
                 text-that-is-no-canonical-name)

    test "is each file that the gateway refuses, and those it takes in part", %{sim: sim} do
      %{"files" => expected} = "#{@corpus}.expected.json" |> File.read!() |> Jason.decode!()
      assert Enum.sort(Enum.map(expected, & &1["file"])) == Enum.sort(File.ls!(@corpus))

      ours =
        for %{"file" => file} = gateway <- expected do
          File.cp!(Path.join(@corpus, file), sim.path)
          capture_log(fn -> Sim.start_requests!(sim, "", rows_max: 1_000) end)
          %{state: state, requested: names, claimed: claimed} = CertRequests.status()

          if file == "written-by-the-controller.json",
            do: assert(claimed == [{@a, :requested}, {@b, :withdrawing}, {@c, :requested}])

          stop_supervised!(CertRequests)
          CertRequests.forget()
          file = Path.rootname(file)

          case {state, gateway} do
            {{:fault, _}, %{"refused" => _}} -> {:both, file}
            {{:fault, _}, %{"names" => _}} -> {:stricter, file}
            {:active, %{"names" => ^names, "skipped" => 0}} -> {:taken, file}
            _ -> flunk("#{file}: here #{inspect({state, names})}, there #{inspect(gateway)}")
          end
        end
        |> Enum.group_by(&elem(&1, 0), &elem(&1, 1))

      assert Enum.sort(ours.stricter) == @stricter
      assert "written-by-the-controller" in ours.taken
      assert length(ours.both) >= 17
    end

    # Measured on the gateway: `config check --requests`.
    test "has the gateway's bounds of depth and of numbers", %{sim: sim} do
      nested = fn n -> String.duplicate("[", n) <> String.duplicate("]", n) end

      for {later, taken?} <- [
            {nested.(126), true},
            {nested.(127), false},
            {String.duplicate(~s({"a":), 126) <> "1" <> String.duplicate("}", 126), true},
            {String.duplicate(~s({"a":), 127) <> "1" <> String.duplicate("}", 127), false},
            {String.duplicate("9", 308), true},
            {String.duplicate("9", 309), false},
            {"-" <> String.duplicate("9", 309), false},
            {"1e999", false}
          ] do
        File.write!(sim.path, ~s({"version":1,"names":[{"name":"#{@b}"}],"later":#{later}}))
        capture_log(fn -> Sim.start_requests!(sim, "") end)
        assert {later, CertRequests.status().state == :active} == {later, taken?}
        stop_supervised!(CertRequests)
        CertRequests.forget()
      end
    end

    test "knows no claim at the start, and joins the allow-list to the last set later [TC49]",
         %{sim: sim} do
      File.write!(sim.path, "broken")
      capture_log(fn -> Sim.start_requests!(sim, [@a]) end)

      assert %{claimed: [], value: {:unresolved, :unreadable}, state: {:fault, "not JSON"}} =
               CertRequests.status()

      for name <- [@a, @b], do: assert(CertRequests.claim(name) == {:unresolved, :unreadable})

      File.write!(sim.path, file([@b], [@c]))
      Sim.set(sim, reloads: :dropped)
      capture_log(fn -> Sim.restart_requests!(sim, [@a]) && CertRequests.status() end)
      File.write!(sim.path, "broken")
      capture_log(fn -> CertRequests.observe() end)

      assert CertRequests.status().claimed ==
               [{@a, :requested}, {@b, :requested}, {@c, :withdrawing}]

      assert CertRequests.claim("other.example.com") == nil

      # Repaired by hand: the claims are those of the file again.
      capture_log(fn ->
        File.write!(sim.path, file([@b]))
        CertRequests.observe()
      end)

      assert CertRequests.status().claimed == [{@b, :requested}]
    end

    test "a field this controller does not know lives through a rewrite [TC9]", %{sim: sim} do
      later =
        Jason.encode!(%{
          "version" => 1,
          "names" => [Map.put(row(@b), "later", %{"x" => 1})],
          "of_the_file" => [1, 2]
        })

      put_file!(sim, later)
      Sim.start_requests!(sim, [@a])
      {:ok, :added} = request(@a)
      assert %{"of_the_file" => [1, 2], "names" => [old, _]} = doc(sim)
      assert old == Map.put(row(@b), "later", %{"x" => 1})
    end
  end

  describe "the file under the running process [TC37, TC51]" do
    test "gone, it is written again with other bytes", %{sim: sim} do
      settled!(sim, [@a])
      {:ok, :added} = request(@a)
      CertRequests.observe()
      before = bytes(sim)
      File.rm!(sim.path)
      log = capture_log(fn -> CertRequests.observe() end)
      assert log =~ ~r/\[error\].*is gone/
      assert Sim.on_disk(sim) == [@a]
      refute bytes(sim) == before
    end

    test "replaced by a copy of an earlier write, it is taken over and written again", %{sim: sim} do
      {clock, advance} = clocked()
      settled!(sim, [@a, @b], clock)
      {:ok, :added} = request(@a)
      earlier = bytes(sim)
      {:ok, :added} = request(@b)
      advance.(60_000)
      CertRequests.observe()
      advance.(60_000)

      # The gateway holds exactly the bytes put in place.
      put_file!(sim, earlier)
      Sim.set(sim, reloads: :dropped)
      log = capture_log(fn -> assert {:no, _} = CertRequests.observe().acknowledged end)
      assert log =~ ~r/\[warning\].*taken over/
      refute bytes(sim) == earlier
      assert Sim.on_disk(sim) == [@a]
      assert Enum.map(CertRequests.list(), & &1["name"]) == [@a]
      # That is what it does with an edit, and no end of a withdrawal.
      refute log =~ "withdrawal"
      assert CertRequests.status().withdrawing == []
    end

    test "taken over with a write that fails, nothing is judged on it", %{sim: sim} do
      fail = :atomics.new(1, [])

      settled!(sim, [@a],
        fs: [
          rename: fn from, to ->
            if :atomics.exchange(fail, 1, 0) == 1,
              do: {:error, :eio},
              else: File.rename(from, to)
          end
        ],
        intervals: [reload_gap: 0]
      )

      by_hand = file([], [@a])
      put_file!(sim, by_hand)
      :atomics.put(fail, 1, 1)
      capture_log(fn -> CertRequests.observe() end)
      # The gateway reports these very bytes, and that proves nothing yet.
      assert Sim.get(sim, :sha256) == Sim.digest(by_hand)
      assert CertRequests.claim(@a) == :withdrawing
      # The write failed once and would work now.
      CertRequests.observe()
      CertRequests.observe()
      assert CertRequests.claim(@a) == nil
    end

    test "turned into something else, nothing is written", %{sim: sim} do
      settled!(sim, [@a, @b])
      {:ok, :added} = request(@a)
      File.write!(sim.path, "{")
      capture_log(fn -> assert request(@b) == {:error, :unreadable} end)
      assert {:fault, _} = CertRequests.observe().state
      assert bytes(sim) == "{"
    end
  end

  describe "a withdrawal" do
    test "is one durable move, and complete on the evidence [TC41]", %{sim: sim} do
      settled!(sim, [@a, @b], reload_now())
      {:ok, :added} = request(@a)
      {:ok, :added} = request(@b)
      CertRequests.observe()
      Sim.store(sim, @a)
      log_info!()

      # The move is on disk before the gateway is told.
      parent = self()

      Sim.set(sim,
        before_answer: fn _ -> send(parent, {:file, doc(sim)}) end
      )

      log = capture_log(fn -> assert withdraw_and_observe(@a) == :complete end)
      assert_received {:file, %{"names" => [%{"name" => @b}], "withdrawing" => [@a]}}
      assert log =~ "withdrawal of #{@a} is complete"
      assert %{"names" => [%{"name" => @b}], "withdrawing" => []} = doc(sim)
      assert CertRequests.claim(@a) == nil

      # It is undeclared and its certificate goes on being served.
      reply = Sim.reply(sim, @a)
      assert %{"declared" => nil, "covered" => true} = reply["host"]
      assert request(@a) == {:error, :stored_directory}
    end

    # The caller waits while the test observes.
    defp withdraw_and_observe(name, wait \\ 5_000) do
      task = Task.async(fn -> CertRequests.withdraw(name, wait) end)
      wait_until(fn -> CertRequests.claim(name) != :requested end)
      for _ <- 1..3, do: CertRequests.observe()
      Task.await(task)
    end

    test "refuses a request until it is complete [TC46]", %{sim: sim} do
      settled!(sim, [@a], reload_now())
      {:ok, :added} = request(@a)
      CertRequests.observe()
      Sim.set(sim, running: [@a])
      assert withdraw_and_observe(@a, 500) == :pending
      before = bytes(sim)
      assert request(@a) == {:error, :withdrawal_in_progress}
      assert bytes(sim) == before
      Sim.set(sim, running: [])
      CertRequests.observe()
      assert request(@a) == {:ok, :added}
    end

    test "of a name that is not requested is none", %{sim: sim} do
      settled!(sim, [@a])
      assert CertRequests.withdraw(@a) == {:error, :not_requested}
    end

    test "a lost reload is made again [TC7]", %{sim: sim} do
      {clock, advance} = clocked()
      settled!(sim, [@a], clock)
      {:ok, :added} = request(@a)
      CertRequests.observe()
      advance.(60_000)
      Sim.set(sim, reloads: :dropped)
      Sim.clear(sim)
      assert CertRequests.withdraw(@a, 500) == :pending
      assert Sim.count(sim, :reload) == 1
      assert [{@a, :agreement}] = CertRequests.status().withdrawing
      Sim.set(sim, reloads: :auto)
      advance.(10_000)
      CertRequests.observe()
      assert Sim.count(sim, :reload) == 2
      CertRequests.observe()
      assert CertRequests.status().withdrawing == []
    end

    test "is not completed by a delayed reload of other bytes [TC47]", %{sim: sim} do
      without = file([@b])
      with_it = file([@b, @a])
      put_file!(sim, with_it)
      Sim.set(sim, reloads: :dropped)
      Sim.start_requests!(sim, [@a])
      CertRequests.observe()

      Sim.hold(sim, without)
      assert CertRequests.withdraw(@a, 500) == :pending
      written = bytes(sim)
      assert Enum.map(doc(sim)["names"], & &1["name"]) == [@b]
      refute Sim.digest(written) == Sim.digest(without)

      for held <- [without, with_it, without] do
        Sim.hold(sim, held)
        status = CertRequests.observe()
        assert {:no, _} = status.acknowledged
        assert status.withdrawing == [{@a, :agreement}]
        assert request(@a) == {:error, :withdrawal_in_progress}
      end

      # A restart between the write and the evidence.
      Sim.restart_requests!(sim, [@a])
      CertRequests.status()
      assert CertRequests.claim(@a) == :withdrawing
      CertRequests.observe()
      assert request(@a) == {:error, :withdrawal_in_progress}
      Sim.hold(sim, written)
      CertRequests.observe()
      assert CertRequests.claim(@a) == nil
    end

    defp backwards, do: %{Sim.certificate(@c, "stored", 5, true) | "not_before" => 5}

    test "a stranger's row that keeps the count does not complete it [TC48]", %{sim: sim} do
      settled!(sim, [@a, @b], reload_now())
      {:ok, :added} = request(@a)
      {:ok, :added} = request(@b)
      CertRequests.observe()
      # B is declared by the base configuration, so one more row fits the count.
      Sim.set(sim, running: [@a], base: %{@b => {"http-01", "domain"}})
      assert CertRequests.withdraw(@a, 500) == :pending

      stranger = fn reply ->
        Map.update!(reply, "wanted", fn wanted ->
          for %{"name" => name} = row <- wanted do
            if name == @a, do: %{row | "name" => @c, "state" => "due"}, else: row
          end
        end)
      end

      Sim.set(sim, answer: stranger)
      capture_log(fn -> CertRequests.observe() end)
      assert CertRequests.status().withdrawing == [{@a, {:answer, "contradiction"}}]
      Sim.set(sim, answer: nil)
      assert CertRequests.observe().withdrawing == [{@a, :turn_running}]
    end

    test "an answer that is not whole does not complete it [TC48]", %{sim: sim} do
      settled!(sim, [@a, @b], reload_now())
      {:ok, :added} = request(@a)
      {:ok, :added} = request(@b)
      CertRequests.observe()
      Sim.set(sim, running: [@a])
      assert CertRequests.withdraw(@a, 500) == :pending
      assert CertRequests.observe().withdrawing == [{@a, :turn_running}]

      # Each has the digest of the file, and A's order is still open.
      without_a = fn reply ->
        Map.update!(reply, "wanted", &Enum.reject(&1, fn w -> w["name"] == @a end))
      end

      renamed = fn reply ->
        update_in(without_a.(reply), ["wanted", Access.all(), "name"], fn _ -> @c end)
      end

      # An idle row that a request declares, in the place of A's, and in that of B's
      # as well: the count is right, and the name is not in the file.
      idle = &%{hd(without_a.(&1)["wanted"]) | "name" => @c}
      requested_by_nobody = &Map.update!(without_a.(&1), "wanted", fn w -> [idle.(&1) | w] end)
      backwards = &Map.put(without_a.(&1), "certificates", [backwards()])

      counted = fn key, n -> &put_in(without_a.(&1), ["requests", "in_force", key], n) end

      for {answer, word} <- [
            {fn _ -> Sim.reply(sim, @b) end, "host"},
            {fn _ -> Sim.reply(sim, @a) end, "host"},
            {&Map.put(&1, "error", "bad_request"), "error"},
            {fn _ -> %{"v" => 1, "error" => "bad_request", "host" => nil} end, "error"},
            {fn _ -> %{"v" => 1.0, "error" => "bad_request"} end, "error"},
            {requested_by_nobody, "contradiction"},
            {backwards, "contradiction"},
            {&%{&1 | "wanted" => []}, "contradiction"},
            {renamed, "contradiction"},
            {counted.("count", 0), "contradiction"},
            {counted.("skipped", 1), "contradiction"},
            {counted.("over_limit", 1), "contradiction"}
          ] do
        Sim.set(sim, answer: answer)
        capture_log(fn -> CertRequests.observe() end)
        assert CertRequests.status().withdrawing == [{@a, {:answer, word}}]
        assert CertRequests.status().acknowledged == {:unknown, word}
        assert doc(sim)["withdrawing"] == [@a]
      end

      Sim.set(sim, answer: nil)
      assert CertRequests.observe().withdrawing == [{@a, :turn_running}]
    end

    test "is pending at the deadline, whatever the process does then, and goes on", %{sim: sim} do
      Sim.start_requests!(sim, [@a],
        timers: true,
        intervals: [reload_gap: 0, poll: 10, again: 10, period: 10],
        # The question ends when the test says so.
        serving: [deadline_ms: 60_000] ++ Sim.serving(sim)
      )

      {:ok, :added} = request(@a)
      wait_until(fn -> match?({:yes, _}, CertRequests.status().acknowledged) end)
      wait = hanging()
      # The first question after the write. One that is out before it goes on.
      ask = fn host -> if CertRequests.claim(@a) == :withdrawing, do: wait.(host) end
      Sim.set(sim, before_answer: ask)
      first = Task.async(fn -> CertRequests.withdraw(@a, 60_000) end)
      assert_receive {:stuck, asking}

      # The write is durable, and the process answers nobody.
      assert CertRequests.withdraw(@a, 100) == :pending
      assert Task.yield(first, 0) == nil

      # The evidence comes later, by the observations of the process.
      Sim.set(sim, before_answer: nil)
      send(asking, {:returns, :ok})
      wait_until(fn -> CertRequests.claim(@a) == nil end)
      assert doc(sim)["withdrawing"] == []
      assert Task.await(first) == :complete
    end

    test "that is not durable at the deadline is unknown, and is still made", %{sim: sim} do
      gate = gated()
      settled!(sim, [@a], reload_now() ++ [fs: [sync_dir: &gate(gate, &1)]])
      {:ok, :added} = request(@a)
      CertRequests.observe()
      shut(gate)
      # The process is in the write for as long as the caller waits.
      assert CertRequests.withdraw(@a, 100) == {:error, :unknown}
      assert_receive {:gate, held}
      assert CertRequests.claim(@a) == :requested
      open(gate)
      send(held, {:go, :ok})
      for _ <- 1..3, do: CertRequests.observe()
      assert CertRequests.claim(@a) == nil
      assert CertRequests.withdraw(@a, 15_000) == {:error, :not_requested}
    end

    test "does not say `complete` to one who waited until the deadline", %{sim: sim} do
      Sim.start_requests!(sim, [@a],
        timers: true,
        intervals: [reload_gap: 0, poll: 10, again: 10, period: 10]
      )

      {:ok, :added} = request(@a)
      wait_until(fn -> match?({:yes, _}, CertRequests.status().acknowledged) end)
      Sim.set(sim, before_answer: fn _ -> Process.sleep(300) end)
      # Both reads that it takes are longer than this together.
      deadline = System.monotonic_time(:millisecond) + 450
      waited = GenServer.call(CertRequests, {:withdraw, @a, deadline}, 5_000)
      assert waited == :pending
      wait_until(fn -> CertRequests.claim(@a) == nil end)
    end

    test "that the process does not get to is unknown, and is still made", %{sim: sim} do
      settled!(sim, [@a], reload_now())
      {:ok, :added} = request(@a)
      CertRequests.observe()
      :sys.suspend(CertRequests)
      times = for _ <- 1..5, do: :timer.tc(fn -> CertRequests.withdraw(@a, 20) end)
      assert Enum.all?(times, &(elem(&1, 1) == {:error, :unknown}))
      # No time is added to the wait. The quickest one has the least noise.
      {quickest, _} = Enum.min(times)
      assert quickest in 20_000..60_000
      :sys.resume(CertRequests)
      for _ <- 1..3, do: CertRequests.observe()
      assert CertRequests.claim(@a) == nil
    end

    # The public call and the clock of the machine. The process does not answer.
    @tag :full_wait
    test "of no given wait is thirty seconds for the caller [TC47]", %{sim: sim} do
      settled!(sim, [@a], reload_now())
      {:ok, :added} = request(@a)
      CertRequests.observe()
      :sys.suspend(CertRequests)
      {micros, answer} = :timer.tc(fn -> CertRequests.withdraw(@a) end)
      assert answer == {:error, :unknown}
      assert micros in 30_000_000..30_500_000
      :sys.resume(CertRequests)
    end

    test "waits thirty seconds, and ends by itself after a restart [TC47]", %{sim: sim} do
      settled!(sim, [@a], reload_now())
      {:ok, :added} = request(@a)
      CertRequests.observe()
      Sim.set(sim, reloads: :dropped)
      before = System.monotonic_time(:millisecond)
      waiting = Task.async(fn -> CertRequests.withdraw(@a) end)
      wait_until(fn -> CertRequests.claim(@a) == :withdrawing end)
      [{_, @a, deadline}] = :sys.get_state(CertRequests).waiters
      assert (deadline - before) in 30_000..31_000

      Sim.restart_requests!(sim, [@a],
        timers: true,
        intervals: [reload_gap: 60_000, poll: 10, period: 10]
      )

      # The one who waited lost the process, and the withdrawal goes on.
      assert Task.await(waiting) in [:pending, {:error, :unknown}]
      CertRequests.status()
      Process.sleep(100)
      assert CertRequests.claim(@a) == :withdrawing
      # The delayed evidence, and no call.
      Sim.load(sim)
      wait_until(fn -> CertRequests.claim(@a) == nil end)
      assert doc(sim)["withdrawing"] == []
    end

    test "what does not complete it, for an hour, and what is missing [TC48]", %{sim: sim} do
      {clock, advance} = clocked()
      put_file!(sim, file([], [@a]))
      Sim.start_requests!(sim, "", clock)

      for {state, lack} <- [
            {[running: [@a]], :turn_running},
            {[running: [], answer: :absent], {:answer, "absent"}},
            {[answer: :foreign], {:answer, "peer"}},
            {[answer: :broken], {:answer, "type"}}
          ] do
        Sim.set(sim, state)

        capture_log(fn ->
          for _ <- 1..60 do
            advance.(60_000)
            CertRequests.observe()
          end
        end)

        assert CertRequests.status().withdrawing == [{@a, lack}]
        assert CertRequests.claim(@a) == :withdrawing
      end

      # A gateway of the unit without the operation orders no requested name.
      Sim.set(sim, answer: :bad_request)
      capture_log(fn -> CertRequests.observe() end)
      assert CertRequests.claim(@a) == nil
      assert doc(sim)["withdrawing"] == []
    end

    test "`bad_request` waits for durability as well [TC48]", %{sim: sim} do
      broken = broken()
      break(broken, :sync_dir)
      put_file!(sim, file([], [@a]))
      Sim.set(sim, answer: :bad_request)

      capture_log(fn ->
        Sim.start_requests!(sim, "", breaking(broken, sim))
        assert CertRequests.observe().withdrawing == [{@a, :durability}]
        # The move itself is not known to last, so the last rewrite waits.
        assert doc(sim)["withdrawing"] == [@a]
      end)

      break(broken, [])
      capture_log(fn -> CertRequests.observe() end)
      assert CertRequests.claim(@a) == nil
    end

    test "every write has bytes of its own [TC51]", %{sim: sim} do
      put_file!(sim, file([@b]))
      settled!(sim, [@a], reload_now())
      first = bytes(sim)
      {:ok, :added} = request(@a)
      second = bytes(sim)
      CertRequests.observe()
      Sim.set(sim, running: [@a])
      withdraw_and_observe(@a, 100)
      third = bytes(sim)
      Sim.set(sim, running: [])
      CertRequests.observe()
      fourth = bytes(sim)

      all = Enum.map([first, second, third, fourth], &Sim.digest/1)
      assert Enum.uniq(all) == all
      assert Sim.on_disk(sim) == [@b]
      assert Jason.decode!(first)["names"] == Jason.decode!(fourth)["names"]
    end

    test "waits for a turn that the base configuration took over [TC48, TC57]", %{sim: sim} do
      base = %{@a => {"http-01", "domain"}}
      Sim.start_requests!(sim, [@a], reload_now())

      # The turn, what declares the name while it runs, and what is left then.
      for {running, during, left} <- [
            {[{@a, "domain"}], %{}, %{}},
            {[], base, %{}},
            {[], base, %{@a => {"manual", "cert"}}},
            {[], base, %{@a => {nil, "domain"}}},
            {[{@a, "domain"}], %{}, base},
            {[], base, base}
          ] do
        Sim.set(sim, base: %{}, running: [], states: %{})
        Sim.restart_requests!(sim, [@a], reload_now())
        CertRequests.observe()
        {:ok, :added} = request(@a)

        # The base configuration outranks the request, and the order starts.
        Sim.set(sim, base: base, states: %{@a => "running"})
        assert CertRequests.observe().outranked == [@a]
        Sim.set(sim, base: during, running: running)
        assert withdraw_and_observe(@a, 500) == :pending

        assert [%{"declared_by" => "domain", "state" => "running"}] =
                 Sim.reply(sim, @a)["wanted"]

        for _ <- 1..3 do
          status = CertRequests.observe()
          assert {:yes, _} = status.acknowledged
          assert status.withdrawing == [{@a, :turn_running}]
        end

        assert CertRequests.claim(@a) == :withdrawing
        assert doc(sim)["withdrawing"] == [@a]

        Sim.set(sim, base: left, running: [], states: %{})
        held = if left == base, do: [{@a, "http-01", "domain"}], else: []
        assert %{withdrawing: [], base_held: ^held} = CertRequests.observe()
        assert CertRequests.claim(@a) == if(held == [], do: nil, else: :withdrawing)
        assert doc(sim)["withdrawing"] == if(held == [], do: [], else: [@a])
      end
    end

    test "a rotation of the list keeps sixteen claims until one ends [TC56]", %{sim: sim} do
      settled!(sim, names(16), reload_now())
      for name <- names(16), do: {:ok, :added} = request(name)
      Sim.restart_requests!(sim, [@a], reload_now())
      CertRequests.observe()
      assert request(@a) == {:error, :full}

      status = CertRequests.status()
      assert status.allow_list == [@a]
      assert Enum.sort(names(16)) == Enum.map(status.claimed, &elem(&1, 0))
      assert status.requested_count == 16

      Sim.set(sim, running: ["n1.example.com"])
      withdraw_and_observe("n1.example.com", 1)
      assert request(@a) == {:error, :full}
      Sim.set(sim, running: [])
      CertRequests.observe()
      assert length(Sim.on_disk(sim)) == 15
      assert request(@a) == {:ok, :added}
    end
  end

  # An idle answer says that no order runs now. The gateway may start one the next
  # moment for a name that its base configuration declares with an issuer.
  describe "a name with an automatic owner in the base configuration" do
    @owners [{"dns-01", "pin"}, {"dns-01", "domain"}, {"http-01", "domain"}]
    @owner {"http-01", "domain"}

    # Requested, declared by `owner` and withdrawn.
    defp held!(sim, owner \\ @owner, allow \\ [@a], opts \\ []) do
      put_file!(sim, file([@a]))
      Sim.start_requests!(sim, allow, Keyword.merge(reload_now(), opts))
      Sim.set(sim, base: %{@a => owner}, directories: [@a])
      CertRequests.observe()
      assert withdraw_and_observe(@a) == :base_held
      assert doc(sim)["withdrawing"] == [@a]
    end

    test "is held, whichever owner it has [TC57, TC59]", %{sim: sim} do
      for {issuer, by} = owner <- @owners do
        held!(sim, owner)
        before = bytes(sim)
        Sim.clear(sim)
        status = CertRequests.status()
        assert %{base_held: [{@a, ^issuer, ^by}], withdrawing: [], outranked: []} = status
        assert %{claimed: [{@a, :withdrawing}], requested: [], durability: :ok} = status

        # The same call again takes one observation.
        assert CertRequests.withdraw(@a) == :base_held
        assert Sim.events(sim) == [{:ask, nil}]
        assert bytes(sim) == before
        stop_supervised!(CertRequests)
        CertRequests.forget()
      end
    end

    test "is released when the declaration is of another kind, or none [TC57, TC59]", %{sim: sim} do
      for left <- [%{}, %{@a => {"manual", "cert"}}, %{@a => {nil, "domain"}}] do
        held!(sim)
        Sim.set(sim, base: left)
        assert CertRequests.withdraw(@a) == :complete
        assert %{base_held: [], withdrawing: [], claimed: []} = CertRequests.status()
        assert request(@a) == {:error, :stored_directory}
        stop_supervised!(CertRequests)
        CertRequests.forget()
      end
    end

    test "waits while its turn runs, and then to the end of the last sync [TC59]", %{sim: sim} do
      log_info!()

      for left <- [%{@a => @owner}, %{}] do
        broken = gated()
        put_file!(sim, file([@a]))
        fs = [sync_dir: &gate(broken, &1)]
        Sim.start_requests!(sim, [], reload_now() ++ [fs: fs])
        Sim.set(sim, base: %{@a => @owner}, states: %{@a => "running"}, running: [])
        assert withdraw_and_observe(@a, 500) == :pending
        assert CertRequests.status().withdrawing == [{@a, :turn_running}]

        # The declaration goes and the turn stays.
        if left == %{}, do: Sim.set(sim, base: %{}, running: [{@a, "domain"}])
        waiting = Task.async(fn -> CertRequests.withdraw(@a, 10_000) end)
        for _ <- 1..3, do: CertRequests.observe()
        assert Task.yield(waiting, 20) == nil
        assert CertRequests.status().withdrawing == [{@a, :turn_running}]
        Sim.set(sim, base: left, states: %{}, running: [])

        if left == %{} do
          shut(broken)

          log =
            capture_log(fn ->
              observing = Task.async(fn -> CertRequests.observe() end)
              assert_receive {:gate, held}
              # The visible file is without the name, and nobody is told so.
              assert doc(sim)["withdrawing"] == []
              assert CertRequests.claim(@a) == :withdrawing
              assert Task.yield(waiting, 20) == nil
              send(held, {:go, :ok})
              assert Task.await(waiting) == :complete
              assert %{claimed: [], withdrawing: [], base_held: []} = Task.await(observing)
            end)

          assert log =~ "the withdrawal of #{@a} is complete"
        else
          CertRequests.observe()
          assert Task.await(waiting) == :base_held
        end

        stop_supervised!(CertRequests)
        CertRequests.forget()
      end
    end

    # A call that waits at the test while the gate is shut.
    defp gated do
      {:ok, pid} = Agent.start_link(fn -> nil end)
      pid
    end

    defp shut(gate) do
      test = self()
      Agent.update(gate, fn _ -> test end)
    end

    defp open(gate), do: Agent.update(gate, fn _ -> nil end)

    defp gate(gate, _path) do
      if test = Agent.get(gate, & &1) do
        send(test, {:gate, self()})

        receive do
          {:go, result} -> result
        end
      else
        :ok
      end
    end

    test "one clear and one held in the same answer end apart [TC58]", %{sim: sim} do
      put_file!(sim, file([], [@a, @b]))
      Sim.set(sim, base: %{@a => @owner})
      Sim.start_requests!(sim, [], reload_now())
      assert %{base_held: [{@a, _, _}], claimed: [{@a, :withdrawing}]} = CertRequests.observe()
      assert doc(sim)["withdrawing"] == [@a]
      Sim.set(sim, answer: :absent)
      Sim.restart_requests!(sim, [], reload_now())
      CertRequests.status()
      assert {CertRequests.claim(@a), CertRequests.claim(@b)} == {:withdrawing, nil}
    end

    test "takes its place among the sixteen [TC58]", %{sim: sim} do
      put_file!(sim, file(names(15), [@a]))
      Sim.set(sim, base: %{@a => @owner})
      Sim.start_requests!(sim, [@b], reload_now())
      assert [_] = CertRequests.observe().base_held
      assert request(@b) == {:error, :full}
    end

    test "is asked about once in 60 seconds, and not reloaded for [TC58]", %{sim: sim} do
      {clock, advance} = clocked()
      held!(sim, @owner, [@a], clock)
      Sim.clear(sim)
      before = bytes(sim)

      for _ <- 1..600 do
        advance.(1_000)
        state = :sys.get_state(CertRequests)
        if state.next <= state.clock.(), do: CertRequests.observe()
      end

      assert Sim.count(sim, :ask) in 10..11
      assert Sim.count(sim, :reload) == 0
      assert bytes(sim) == before
    end

    test "is held through a loss of the process, without a write [TC60]", %{sim: sim} do
      held!(sim)
      before = bytes(sim)
      Sim.set(sim, answer: :absent)
      capture_log(fn -> lost!(Process.whereis(CertRequests)) && CertRequests.status() end)
      assert CertRequests.claim(@a) == :withdrawing
      assert %{value: :resolved, base_held: []} = CertRequests.status()

      assert Certs.issue(@a, ops: renewal()) ==
               {:error, {:name_has_certificate_request, :withdrawing}}

      Sim.set(sim, answer: nil)
      assert [{@a, "http-01", "domain"}] = CertRequests.observe().base_held
      assert bytes(sim) == before
      refute_received {:issued, _}
    end

    test "is released by a checked peer that reads no requests file [TC60]", %{sim: sim} do
      held!(sim)
      Sim.set(sim, answer: :bad_request)
      capture_log(fn -> assert CertRequests.withdraw(@a) == :complete end)
      assert %{claimed: [], base_held: []} = CertRequests.status()
    end
  end

  describe "the outcomes of an observation, in their order [TC64]" do
    test "a word of the peer comes after the durability of the file", %{sim: sim} do
      for {answer, after_repair} <- [bad_request: [], foreign: [{@a, {:answer, "peer"}}]] do
        broken = broken()
        break(broken, :sync_dir)
        put_file!(sim, file([], [@a]))
        before = bytes(sim)
        # The name is held too, and that is not said before the file lasts.
        Sim.set(sim, answer: answer, base: %{@a => @owner})

        capture_log(fn ->
          Sim.start_requests!(sim, [], breaking(broken, sim))
          for _ <- 1..2, do: assert(CertRequests.observe().withdrawing == [{@a, :durability}])
          Sim.set(sim, answer: nil)
          assert %{withdrawing: [{@a, :durability}], base_held: []} = CertRequests.observe()
          assert bytes(sim) == before

          Sim.set(sim, answer: answer)
          break(broken, [])
          assert CertRequests.observe().withdrawing == after_repair
          assert bytes(sim) == before == (answer == :foreign)
        end)

        stop_supervised!(CertRequests)
        CertRequests.forget()
      end
    end

    test "one wait goes through all of them, or ends before the last", %{sim: sim} do
      for wait <- [15_000, 2_000] do
        put_file!(sim, file([@a]))
        Sim.start_requests!(sim, [], reload_now())
        Sim.set(sim, base: %{@a => @owner}, states: %{@a => "running"}, reloads: :auto)
        CertRequests.observe()
        waiting = Task.async(fn -> CertRequests.withdraw(@a, wait) end)
        wait_until(fn -> CertRequests.claim(@a) == :withdrawing end)
        CertRequests.observe()
        assert CertRequests.observe().withdrawing == [{@a, :turn_running}]
        Sim.set(sim, base: %{}, running: [{@a, "domain"}])
        assert CertRequests.observe().withdrawing == [{@a, :turn_running}]

        Sim.set(sim, base: %{@a => @owner}, states: %{}, running: [], reloads: :dropped)
        Sim.hold(sim, file([@b]))
        assert %{withdrawing: [{@a, :agreement}], base_held: []} = CertRequests.observe()
        assert Task.yield(waiting, 20) == nil
        if wait == 2_000, do: assert(Task.await(waiting) == :pending)
        Sim.load(sim)
        assert [{@a, _, _}] = CertRequests.observe().base_held
        if wait == 15_000, do: assert(Task.await(waiting) == :base_held)
        stop_supervised!(CertRequests)
        CertRequests.forget()
      end
    end
  end

  describe "the value published at a start" do
    test "is dormant only with an empty list and a path that is not there [TC60]", %{sim: sim} do
      # The process never comes up, so this is the word of the look before it.
      for {allow, present?, stat, wait, value} <- [
            {[], false, &File.stat/1, 60_000, nil},
            {[@a], false, &File.stat/1, 60_000, :not_read},
            {[], true, &File.stat/1, 60_000, :not_read},
            {[], false, fn _ -> {:error, :eacces} end, 60_000, :not_read},
            {[], false, fn _ -> raise "no file system" end, 60_000, :not_read},
            {[], false, hanging(), 50, :not_read}
          ] do
        CertRequests.forget()
        if present?, do: File.write!(sim.path, file([])), else: File.rm(sim.path)

        capture_log(fn ->
          options = [intervals: :none, read_wait: wait, fs: [stat: stat]]
          top = controller!(Sim.options(sim, allow, options))
          wait_until(fn -> match?([{Agent, _}], ids(top)) end)
          stop_supervised!(:top)
        end)

        assert CertRequests.unresolved() == value

        expected = if value, do: {:unresolved, value}
        for name <- [@a, @b], do: assert(CertRequests.claim(name) == expected)
      end

      assert_received {:stuck, reader}
      ref = Process.monitor(reader)
      send(reader, {:returns, {:error, :eio}})
      assert_receive {:DOWN, ^ref, _, _, _}
    end

    test "is dormant until the look of a restart is over, and never missing [TC62]", %{sim: sim} do
      gate = gated()
      stat = fn path -> with :ok <- gate(gate, path), do: File.stat(path) end
      Sim.start_requests!(sim, "", fs: [stat: stat], read_wait: 30_000)
      test = self()

      watch =
        spawn_link(fn ->
          Stream.repeatedly(fn -> CertRequests.claim(@a) end)
          |> Enum.reduce_while([], fn claim, seen ->
            receive do
              :stop -> {:halt, send(test, {:seen, seen})}
            after
              0 -> {:cont, Enum.uniq([claim | seen])}
            end
          end)
        end)

      shut(gate)
      pid = Process.whereis(CertRequests)
      Process.exit(pid, :kill)
      assert_receive {:gate, held}
      assert Process.whereis(CertRequests) == nil
      assert {:ok, %{fqdn: @b}} = Certs.issue(@b, ops: renewal())
      open(gate)
      send(held, {:go, {:error, :enoent}})
      wait_until(fn -> Process.whereis(CertRequests) end)
      assert CertRequests.status().value == :dormant
      send(watch, :stop)
      assert_receive {:seen, [nil]}
    end

    test "is unresolved when the look of a restart takes too long [TC62]", %{sim: sim} do
      gate = gated()
      stat = fn path -> with :ok <- gate(gate, path), do: File.stat(path) end
      Sim.start_requests!(sim, "", fs: [stat: stat], read_wait: 500)
      assert CertRequests.claim(@b) == nil
      shut(gate)

      capture_log(fn ->
        lost!(Process.whereis(CertRequests))
        assert_received {:gate, held}
        assert Certs.issue(@b, ops: renewal()) == refused(:not_read)
        # The reader answers late, and the next look is made anew.
        open(gate)
        send(held, {:go, {:error, :enoent}})
        assert CertRequests.observe().value == :dormant
      end)

      assert CertRequests.claim(@b) == nil
      refute_received {:issued, _}
    end

    test "keeps the claims and the releases of the process before [TC60]", %{sim: sim} do
      put_file!(sim, file([@b], [@a]))
      Sim.set(sim, running: [@a])
      Sim.start_requests!(sim, [])
      CertRequests.status()
      stop_supervised!(CertRequests)
      Sim.rewrite!(&%{&1 | releasing: [@c]})
      before = Map.take(Sim.value(), [:claims, :lasting, :releasing])
      assert before.claims == %{@a => :withdrawing, @b => :requested}

      capture_log(fn ->
        options = Sim.options(sim, [], intervals: :none)
        assert {:error, _} = start_supervised({CertRequests, options})
      end)

      value = Sim.value()
      assert value.state == {:unresolved, :not_read}
      assert Map.take(value, [:claims, :lasting, :releasing]) == before
    end

    test "a value that turns unresolved during a renewal ends it [TC63]", %{sim: sim} do
      opts = [now: ~U[2027-03-01 00:00:00Z]]

      for {call, result} <- [
            {&Certs.renew_due/1, {:error, {:unresolved, :not_read}}},
            {&catch_error(Certs.renew_due!(&1)), failed(:not_read)}
          ] do
        gate = gated()
        stat = fn path -> with :ok <- gate(gate, path), do: File.stat(path) end
        Sim.start_requests!(sim, [@a], fs: [stat: stat])
        CertRequests.status()
        assert CertRequests.unresolved() == nil

        # Between the choice of the host and the check at its issue.
        restart = fn @b ->
          stop_supervised!(CertRequests)
          shut(gate)
          options = Sim.options(sim, [@a], fs: [stat: stat], read_wait: 50)
          start_supervised!({CertRequests, options})
          nil
        end

        ops = Map.merge(renewal(), %{app_for_domain: restart, read_alias: fn _ -> :not_found end})
        log = capture_log(fn -> assert call.([ops: ops] ++ opts) == result end)
        assert [_, _] = String.split(log, "nothing is renewed")
        assert log =~ "[error] cert renew: nothing is renewed"
        refute_received {:issued, _}

        assert_receive {:gate, held}
        open(gate)
        send(held, {:go, {:error, :eio}})
        CertRequests.observe()
        stop_supervised!(CertRequests)
        CertRequests.forget()
      end
    end

    test "a name that the file omits says nothing before the sync [TC65]", %{sim: sim} do
      broken = broken()
      break(broken, :sync_dir)
      put_file!(sim, file([@b]))
      before = bytes(sim)

      capture_log(fn ->
        Sim.start_requests!(sim, [@a], breaking(broken, sim))

        for _ <- 1..2 do
          assert request(@a) == {:error, :unresolved}
          assert CertRequests.withdraw(@a, 15_000) == {:error, :unresolved}

          assert %{value: {:unresolved, :not_durable}, durability: :owed} =
                   CertRequests.observe()
        end

        assert bytes(sim) == before
        break(broken, [])
        assert CertRequests.withdraw(@a, 15_000) == {:error, :not_requested}
        assert request(@a) == {:ok, :added}
      end)
    end
  end

  # The gateway goes on ordering for the list that it read last, until a reload or a
  # restart of it. So what the path holds later says nothing about those names
  # (D4, "A requests file that goes away").
  describe "a requests file that goes away" do
    # What each look at the path is told: `:real`, a result, `:hang`, or `{:hold, n}`,
    # which holds the `n`th from now and lets the others through.
    defp disk do
      test = self()
      {:ok, says} = Agent.start_link(fn -> :real end)

      stat = fn path ->
        case Agent.get_and_update(says, &next_look/1) do
          :real -> File.stat(path)
          :hang -> hanging(test).(path)
          result -> result
        end
      end

      {stat, fn word -> Agent.update(says, fn _ -> word end) end}
    end

    defp next_look({:hold, 1}), do: {:hang, :real}
    defp next_look({:hold, n}), do: {:real, {:hold, n - 1}}
    defp next_look(word), do: {word, word}

    # One look that fails. The bound of a read is short only for a file system that
    # does not answer at all.
    defp failed_look!(says, "io") do
      says.({:error, :eio})
      status = CertRequests.observe()
      says.(:real)
      status
    end

    defp failed_look!(says, "timeout") do
      :sys.replace_state(CertRequests, &%{&1 | read_wait: 30})
      says.(:hang)
      status = CertRequests.observe()
      says.(:real)
      :sys.replace_state(CertRequests, &%{&1 | read_wait: 60_000})
      assert_received {:stuck, reader}
      end_of!(reader, {:error, :eio})
      status
    end

    defp end_of!(reader, result) do
      ref = Process.monitor(reader)
      send(reader, {:returns, result})
      assert_receive {:DOWN, ^ref, _, _, _}
    end

    # The process is lost. `fun` runs after the check before the next one, and before
    # that one's own look, which then finds what is there.
    defp lost_and_held!(sim, says, fun) do
      says.({:hold, 2})
      lost!(Process.whereis(CertRequests))
      assert_receive {:stuck, reader}
      result = fun.()
      end_of!(reader, File.stat(sim.path))
      result
    end

    # Without a restart, so that a test can choose the next start.
    defp start_once!(options) do
      start_supervised!(Supervisor.child_spec({CertRequests, options}, restart: :temporary))
    end

    defp gone!(pid) do
      ref = Process.monitor(pid)
      Process.exit(pid, :kill)
      assert_receive {:DOWN, ^ref, _, _, _}
    end

    # In force with `@a`, and no reload arrives, as while the base configuration is
    # refused.
    defp still_held!(sim) do
      put_file!(sim, file([@a]))
      Sim.set(sim, reloads: :dropped)
    end

    defp kept, do: Map.take(Sim.value(), [:claims, :releasing, :fallback])

    defp on_path(sim), do: with({:error, :enoent} <- File.read(sim.path), do: :absent)

    # Both routes into the one-shot, for every name.
    defp none_issued!(reason) do
      for name <- [@a, @b, @c],
          do: assert(Certs.issue(name, ops: renewal()) == refused(reason))

      opts = [now: ~U[2027-03-01 00:00:00Z], ops: renewal()]
      capture_log(fn -> assert Certs.renew_due(opts) == {:error, {:unresolved, reason}} end)
      capture_log(fn -> assert catch_error(Certs.renew_due!(opts)) == failed(reason) end)
      refute_received {:issued, _}
    end

    # The value has the reason and what was published before, nothing is issued, asked
    # for or ended, and the path has what the test left there.
    defp stuck!(sim, reason, kept, on_path) do
      assert %{state: {:fault, _}, value: {:unresolved, ^reason}} = status = CertRequests.status()
      assert Map.new(status.claimed) == kept.claims
      assert kept() == kept
      none_issued!(reason)

      for name <- [@a, @b, @c] do
        assert {:error, _} = request(name)
        assert CertRequests.withdraw(name, 15_000) == {:error, :unreadable}
      end

      assert {Sim.value().state, kept()} == {{:unresolved, reason}, kept}
      assert on_path(sim) == on_path
    end

    for {label, allow} <- [{"with a list", [@b]}, {"with an empty list", []}] do
      for {what, after_it} <- [{"is moved away", :absent}, {"becomes an empty list", :empty}] do
        test "unreadable at the start, it #{what}, #{label} [TC66]", %{sim: sim} do
          still_held!(sim)
          File.write!(sim.path, "broken")

          capture_log(fn ->
            Sim.start_requests!(sim, unquote(allow))
            assert CertRequests.observe().value == {:unresolved, :unreadable}
            kept = kept()
            stuck!(sim, :unreadable, kept, {:ok, "broken"})

            if unquote(after_it) == :absent,
              do: File.rm!(sim.path),
              else: File.write!(sim.path, file([]))

            left = on_path(sim)
            CertRequests.observe()
            stuck!(sim, :lost, kept, left)
            lost!(Process.whereis(CertRequests))
            CertRequests.observe()
            stuck!(sim, :lost, kept, left)

            File.write!(sim.path, "broken")
            lost!(Process.whereis(CertRequests))
            CertRequests.observe()
            stuck!(sim, :lost, kept, {:ok, "broken"})
          end)

          assert Sim.get(sim, :names) == [@a]
        end
      end

      test "unreadable while its process is lost, it is moved away, #{label} [TC67]", %{sim: sim} do
        still_held!(sim)
        pid = Sim.start_requests!(sim, unquote(allow))
        assert CertRequests.observe().claimed == [{@a, :requested}]

        capture_log(fn ->
          File.write!(sim.path, "broken")
          lost!(pid)
          CertRequests.observe()
          kept = kept()
          assert kept.claims == %{@a => :requested}
          stuck!(sim, :unreadable, kept, {:ok, "broken"})

          File.rm!(sim.path)
          CertRequests.observe()
          stuck!(sim, :lost, kept, :absent)
          lost!(Process.whereis(CertRequests))
          CertRequests.observe()
          stuck!(sim, :lost, kept, :absent)
        end)

        assert Sim.get(sim, :names) == [@a]
      end

      test "never unreadable, it is gone when the next process looks, #{label} [TC68]",
           %{sim: sim} do
        still_held!(sim)
        pid = Sim.start_requests!(sim, unquote(allow))
        assert CertRequests.observe().claimed == [{@a, :requested}]
        kept = kept()

        capture_log(fn ->
          File.rm!(sim.path)
          lost!(pid)
          CertRequests.observe()
          stuck!(sim, :lost, kept, :absent)
          lost!(Process.whereis(CertRequests))
          CertRequests.observe()
          stuck!(sim, :lost, kept, :absent)
        end)

        assert Sim.get(sim, :names) == [@a]
      end
    end

    test "a pending release beside a requested name is not written back [TC68]", %{sim: sim} do
      capture_log(fn ->
        pid = unsynced!(sim, broken(), names: [@a], leaving: @b, allow: [@c])
        kept = kept()
        assert kept.claims == %{@a => :requested, @b => :withdrawing}
        assert kept.releasing == [@b]
        File.rm!(sim.path)
        lost!(pid)
        CertRequests.observe()
        stuck!(sim, :lost, kept, :absent)
      end)
    end

    test "a process that is not lost writes it again [TC68]", %{sim: sim} do
      still_held!(sim)
      Sim.start_requests!(sim, [])
      CertRequests.observe()
      File.rm!(sim.path)
      capture_log(fn -> assert CertRequests.observe().value == :resolved end)
      assert Sim.on_disk(sim) == [@a]
    end

    test "a read that fails at the start is not damage [TC70]", %{sim: sim} do
      for fault <- ["io", "timeout"], after_it <- [:absent, :list] do
        File.rm(sim.path)
        {stat, says} = disk()
        broken = broken()
        [fs: fs] = breaking(broken, sim)
        # Short only for a file system that does not answer at all.
        {word, wait} = if fault == "io", do: {{:error, :eio}, 60_000}, else: {:hang, 30}
        says.(word)

        capture_log(fn ->
          Sim.start_requests!(sim, [], fs: fs ++ [stat: stat], read_wait: wait)

          assert %{state: {:fault, ^fault}, value: {:unresolved, :not_read}} =
                   CertRequests.status()

          none_issued!(:not_read)
          :sys.replace_state(CertRequests, &%{&1 | read_wait: 60_000})
          says.(:real)

          if fault == "timeout" do
            assert_received {:stuck, reader}
            end_of!(reader, {:error, :eio})
          end

          if after_it == :absent do
            assert CertRequests.observe().value == :dormant
            assert Sim.value().claims == %{}
          else
            put_file!(sim, file([@a]))
            assert %{value: :resolved, claimed: [{@a, :requested}]} = CertRequests.observe()
            calls = Agent.get(broken, & &1.calls)
            assert {:sync_file, true} in calls and {:sync_dir, false} in calls
          end
        end)

        stop_supervised!(CertRequests)
        CertRequests.forget()
      end
    end

    test "the reason follows the read, and the sync is a debt of its own [TC70]", %{sim: sim} do
      for what <- [:sync_dir, :sync_file] do
        File.rm(sim.path)
        {stat, says} = disk()
        broken = broken()
        break(broken, what)
        [fs: fs] = breaking(broken, sim)
        says.({:error, :eio})

        capture_log(fn ->
          Sim.start_requests!(sim, [@a], fs: fs ++ [stat: stat], read_wait: 60_000)
          assert CertRequests.status().value == {:unresolved, :not_read}
          none_issued!(:not_read)

          put_file!(sim, file([@a]))
          says.(:real)
          assert CertRequests.observe().value == {:unresolved, :not_durable}
          none_issued!(:not_durable)

          assert %{value: {:unresolved, :not_read}, durability: :owed} =
                   failed_look!(says, "timeout")

          none_issued!(:not_read)
          assert CertRequests.observe().value == {:unresolved, :not_durable}
          none_issued!(:not_durable)
          break(broken, [])

          assert %{value: :resolved, claimed: [{@a, :requested}], durability: :ok} =
                   CertRequests.observe()
        end)

        stop_supervised!(CertRequests)
        CertRequests.forget()
      end
    end

    test "a look that fails after a loss, and then finds the file, resolves [TC70]", %{sim: sim} do
      still_held!(sim)
      {stat, says} = disk()
      Sim.start_requests!(sim, [], fs: [stat: stat], read_wait: 60_000)
      assert CertRequests.observe().value == :resolved

      capture_log(fn ->
        says.({:error, :eio})
        lost!(Process.whereis(CertRequests))

        assert %{value: {:unresolved, :not_read}, claimed: [{@a, :requested}]} =
                 CertRequests.observe()

        failed_look!(says, "timeout")
        assert CertRequests.unresolved() == :not_read
        assert %{value: :resolved, claimed: [{@a, :requested}]} = CertRequests.observe()
      end)
    end

    test "a look that fails changes neither reason that lasts [TC70]", %{sim: sim} do
      still_held!(sim)
      File.write!(sim.path, "broken")
      {stat, says} = disk()

      capture_log(fn ->
        Sim.start_requests!(sim, [], fs: [stat: stat], read_wait: 60_000)

        for reason <- [:unreadable, :lost] do
          if reason == :lost, do: File.rm!(sim.path)
          before = Map.take(CertRequests.observe(), [:state, :value, :claimed])
          assert before.value == {:unresolved, reason}

          for fault <- ["io", "timeout"] do
            assert Map.take(failed_look!(says, fault), [:state, :value, :claimed]) == before
            none_issued!(reason)
          end
        end

        # Nor does one at a start.
        says.({:error, :eio})
        lost!(Process.whereis(CertRequests))
        assert %{state: {:fault, _}, value: {:unresolved, :lost}} = CertRequests.observe()
      end)
    end

    defp listed!(names) do
      unless Process.get(:listed) do
        before = Application.get_env(:mjolnir, :cert_store_names)
        on_exit(fn -> Application.put_env(:mjolnir, :cert_store_names, before) end)
        Process.put(:listed, true)
      end

      Application.put_env(:mjolnir, :cert_store_names, names)
    end

    # The options without the list, which each start then reads from the setting.
    defp by_setting(sim, stat, more \\ []) do
      [fs: [stat: stat], read_wait: 60_000]
      |> Keyword.merge(more)
      |> then(&Sim.options(sim, [], &1))
      |> Keyword.delete(:allow)
    end

    # `@a` requested, `@c` a pending release, and `@b` there for the list alone.
    defp mixed!(sim, says, start) do
      put_file!(sim, file([@a]))
      Sim.set(sim, reloads: :dropped)
      listed!([@b])
      pid = start.()
      assert CertRequests.observe().value == :resolved
      # The end of a withdrawal that a sync still owes, as `finish/2` publishes it.
      :sys.replace_state(pid, &%{&1 | releasing: [@c]})
      Sim.rewrite!(&%{&1 | releasing: [@c], claims: Map.put(&1.claims, @c, :withdrawing)})
      failed_look!(says, "io")

      assert kept() == %{
               claims: %{@a => :requested, @b => :requested, @c => :withdrawing},
               releasing: [@c],
               fallback: [@b]
             }

      pid
    end

    test "the reason outlives the process [TC71]", %{sim: sim} do
      {stat, says} = disk()

      capture_log(fn ->
        mixed!(sim, says, fn -> start_supervised!({CertRequests, by_setting(sim, stat)}) end)
        kept = kept()
        File.write!(sim.path, "broken")
        lost!(Process.whereis(CertRequests))
        CertRequests.observe()
        stuck!(sim, :unreadable, kept, {:ok, "broken"})

        # After the check before the start, and after the look of the process.
        same! = fn reason, left ->
          lost_and_held!(sim, says, fn ->
            assert {Sim.value().state, kept()} == {{:unresolved, reason}, kept}
            none_issued!(reason)
          end)

          CertRequests.observe()
          stuck!(sim, reason, kept, left)
        end

        same!.(:unreadable, {:ok, "broken"})
        File.rm!(sim.path)
        CertRequests.observe()
        listed!([])
        same!.(:lost, :absent)
        assert CertRequests.allow_list() == []
        File.write!(sim.path, "broken")
        same!.(:lost, {:ok, "broken"})

        # A new virtual machine has no value from before.
        stop_supervised!(CertRequests)
        CertRequests.forget()
        File.rm!(sim.path)
        assert Sim.start_requests!(sim, []) && CertRequests.observe().value == :dormant
        put_file!(sim, file([@b]))
        Sim.restart_requests!(sim, [])
        assert %{value: :resolved, claimed: [{@b, :requested}]} = CertRequests.observe()
      end)
    end

    test "the reason stays when no process comes up after it [TC71]", %{sim: sim} do
      Process.flag(:trap_exit, true)
      {stat, says} = disk()
      in_vain = fn -> Sim.start_in_vain!(by_setting(sim, stat, intervals: :none)) end

      capture_log(fn ->
        pid = mixed!(sim, says, fn -> start_once!(by_setting(sim, stat)) end)
        kept = kept()
        gone!(pid)
        File.write!(sim.path, "broken")
        pid = start_once!(by_setting(sim, stat))
        stuck!(sim, :unreadable, kept, {:ok, "broken"})
        gone!(pid)

        still! = fn reason ->
          in_vain.()
          assert Process.whereis(CertRequests) == nil
          assert {Sim.value().state, kept()} == {{:unresolved, reason}, kept}
          none_issued!(reason)
          assert CertRequests.withdraw(@c, 50) == {:error, :unreadable}
        end

        still!.(:unreadable)
        File.rm!(sim.path)
        listed!([])
        pid = start_once!(by_setting(sim, stat))
        stuck!(sim, :lost, kept, :absent)
        gone!(pid)
        still!.(:lost)
        File.write!(sim.path, "broken")
        still!.(:lost)
      end)
    end

    test "no withdrawal is pending under a reason that lasts [TC72]", %{sim: sim} do
      {stat, says} = disk()

      capture_log(fn ->
        mixed!(sim, says, fn -> start_supervised!({CertRequests, by_setting(sim, stat)}) end)

        # The process does not get to the call in that time.
        withdraw_held! = fn ->
          says.({:hold, 1})
          spawn(fn -> CertRequests.observe() end)
          assert_receive {:stuck, reader}
          answer = CertRequests.withdraw(@c, 50)
          # It gets there later, and its look is not to end the release.
          says.({:error, :eio})
          end_of!(reader, {:error, :eio})
          CertRequests.status()
          says.(:real)
          answer
        end

        # Outside such a reason a release goes on by itself.
        assert withdraw_held!.() == :pending

        File.write!(sim.path, "broken")
        lost!(Process.whereis(CertRequests))

        for reason <- [:unreadable, :lost] do
          if reason == :lost, do: File.rm!(sim.path)
          assert CertRequests.observe().value == {:unresolved, reason}
          assert Sim.value().releasing == [@c]
          assert withdraw_held!.() == {:error, :unknown}
          assert CertRequests.withdraw(@c, 15_000) == {:error, :unreadable}
        end
      end)
    end

    test "who waits for a withdrawal when the file is damaged is told so [TC72]", %{sim: sim} do
      capture_log(fn ->
        pid = unsynced!(sim, broken())
        # This one has not resolved, as the sync fails, and has the release from before.
        lost!(pid)
        assert CertRequests.observe().value == {:unresolved, :not_durable}
        waiting = Task.async(fn -> CertRequests.withdraw(@a, 60_000) end)
        wait_until(fn -> :sys.get_state(CertRequests).waiters != [] end)
        File.write!(sim.path, "broken")
        assert CertRequests.observe().value == {:unresolved, :unreadable}
        assert Task.await(waiting) == {:error, :unreadable}
        assert %{claims: %{@a => :withdrawing}, releasing: [@a]} = kept()
      end)
    end

    test "the log says what was found and what to do [TC73]", %{sim: sim} do
      {stat, says} = disk()
      opts = [fs: [stat: stat], read_wait: 60_000]

      # The lines about the file, of which there is one.
      line = fn fun ->
        assert [line] =
                 fun |> capture_log() |> String.split("\n") |> Enum.filter(&(&1 =~ sim.path))

        refute line =~ "repaired or moved"
        refute Regex.replace(~r/not (to be |be )?move(d)?/, line, "") =~ ~r/\bmoved?\b/
        line
      end

      by_hand! = fn line, found ->
        assert line =~ "[error]"
        assert line =~ found
        assert line =~ ~r/not (to be )?moved? or edit.*while the controller runs/
        assert line =~ "stop the controller"
        assert line =~ "by-hand procedure"
        refute line =~ "read again"
      end

      File.write!(sim.path, "broken")

      line.(fn -> Sim.start_requests!(sim, [], opts) && CertRequests.observe() end)
      |> by_hand!.("not JSON")

      stop_supervised!(CertRequests)
      CertRequests.forget()
      still_held!(sim)
      Sim.start_requests!(sim, [], opts)
      CertRequests.observe()

      for fault <- ["io", "timeout"] do
        line = line.(fn -> failed_look!(says, fault) end)
        assert line =~ "(#{fault})"
        assert line =~ "read again within a minute"
        assert line =~ "leave the file alone"
        refute line =~ ~r/stop|by.hand/
      end

      capture_log(fn -> CertRequests.observe() end)
      # Under a process that had resolved it is the same damage.
      File.write!(sim.path, "broken")
      by_hand!.(line.(fn -> CertRequests.observe() end), "not JSON")
      File.rm!(sim.path)

      line.(fn ->
        lost!(Process.whereis(CertRequests))
        for _ <- 1..2, do: CertRequests.observe()
      end)
      |> by_hand!.("no file")
    end

    # The names that the fault added are refused, and no other.
    defp only_b_refused! do
      assert Certs.issue(@b, ops: renewal()) ==
               {:error, {:name_has_certificate_request, :requested}}

      opts = [now: ~U[2027-03-01 00:00:00Z], ops: renewal()]
      capture_log(fn -> assert {:ok, %{fqdn: @c}} = Certs.renew_due(opts) end)
      assert_received {:issued, @c}
      refute_received {:issued, _}
    end

    test "a failure on a host that never had a file ends with it [TC74]", %{sim: sim} do
      only_b = %{claims: %{@b => :requested}, releasing: [], fallback: [@b]}
      none = %{claims: %{}, releasing: [], fallback: []}

      for faults <- [["io"], ["timeout"], ["io", "timeout"]], lose? <- [false, true] do
        {stat, says} = disk()

        capture_log(fn ->
          Sim.start_requests!(sim, [@b], fs: [stat: stat], read_wait: 60_000)
          assert CertRequests.observe().value == :resolved
          assert kept() == none

          for fault <- faults do
            assert %{state: {:fault, ^fault}, value: :resolved} = failed_look!(says, fault)
            assert kept() == only_b
          end

          only_b_refused!()

          if lose? do
            lost_and_held!(sim, says, fn ->
              assert {Sim.value().state, kept()} == {{:unresolved, :not_read}, only_b}
              none_issued!(:not_read)
            end)
          end

          assert %{state: :active, value: :resolved} = CertRequests.observe()
          assert kept() == none
          assert {:ok, _} = Certs.issue(@c, ops: renewal())
          assert_received {:issued, @c}
        end)

        assert on_path(sim) == :absent
        stop_supervised!(CertRequests)
        CertRequests.forget()
      end
    end

    test "a request for a listed name is a real claim [TC74]", %{sim: sim} do
      {stat, says} = disk()
      settled!(sim, [@b], fs: [stat: stat], read_wait: 60_000)
      assert request(@b) == {:ok, :added}

      capture_log(fn ->
        failed_look!(says, "io")
        assert %{claims: %{@b => :requested}, fallback: []} = kept = kept()
        File.rm!(sim.path)
        lost!(Process.whereis(CertRequests))
        CertRequests.observe()
        stuck!(sim, :lost, kept, :absent)
      end)
    end

    test "the names of the list do not keep a value from being dormant [TC74]", %{sim: sim} do
      Process.flag(:trap_exit, true)
      {stat, says} = disk()
      options = &Sim.options(sim, &1, [fs: [stat: stat], read_wait: 60_000] ++ &2)
      empty = %{claims: %{}, releasing: [], fallback: []}

      capture_log(fn ->
        fall_back! = fn ->
          pid = start_once!(options.([@b], []))
          assert CertRequests.observe().value == :resolved
          failed_look!(says, "io")
          gone!(pid)
          assert kept().fallback == [@b]
        end

        fall_back!.()
        # The check, and no process after it.
        Sim.start_in_vain!(options.([], intervals: :none))
        assert {Sim.value().state, kept()} == {:dormant, empty}
        assert CertRequests.claim(@b) == nil

        # The check fails, and the process finds that there is no file.
        fall_back!.()
        says.({:error, :eio})
        start_once!(options.([], []))
        assert CertRequests.status().value == {:unresolved, :not_read}
        assert kept().fallback == [@b]
        says.(:real)
        assert CertRequests.observe().value == :dormant
        assert kept() == empty
      end)

      assert on_path(sim) == :absent
    end

    test "a real claim beside a name of the list [TC74]", %{sim: sim} do
      put_file!(sim, file([@a]))
      {stat, says} = disk()
      settled!(sim, [@b], fs: [stat: stat], read_wait: 60_000)
      both = %{claims: %{@a => :requested, @b => :requested}, releasing: [], fallback: [@b]}

      capture_log(fn ->
        failed_look!(says, "io")
        assert kept() == both
        lost_and_held!(sim, says, fn -> assert kept() == both end)
        assert CertRequests.observe().value == :resolved
        assert kept() == %{claims: %{@a => :requested}, releasing: [], fallback: []}
      end)
    end

    # Its claim is that of the row, from the look that read it.
    test "a name of the list that a file turns out to have is a real claim [TC74]", %{sim: sim} do
      {stat, says} = disk()
      broken = broken()
      [fs: fs] = breaking(broken, sim)
      Sim.start_requests!(sim, [@b], fs: fs ++ [stat: stat], read_wait: 60_000)
      CertRequests.observe()

      capture_log(fn ->
        failed_look!(says, "io")
        assert kept().fallback == [@b]
        break(broken, :sync_dir)
        File.write!(sim.path, file([@b]))
        lost!(Process.whereis(CertRequests))
        assert CertRequests.observe().value == {:unresolved, :not_durable}
        assert %{claims: %{@b => :requested}, fallback: []} = kept = kept()
        File.rm!(sim.path)
        lost!(Process.whereis(CertRequests))
        CertRequests.observe()
        stuck!(sim, :lost, kept, :absent)
      end)
    end

    # The process is held in the final write of `@a`, before its rename or after it.
    # The gateway loads nothing more by itself.
    defp in_final_write!(sim, step, broken) do
      gate = gated()
      {stat, says} = disk()
      put_file!(sim, file([], [@a]))
      Sim.set(sim, running: [@a], reloads: :dropped)

      fs = [
        stat: stat,
        rename: fn from, to ->
          with :ok <- if(step == :rename, do: gate(gate, to), else: :ok),
               do: File.rename(from, to)
        end,
        sync_dir: fn path ->
          with :ok <- if(step == :sync_dir, do: gate(gate, path), else: :ok),
               do: Agent.get(broken, &reply(&1.now))
        end
      ]

      Sim.start_requests!(sim, [@a], fs: fs, read_wait: 60_000)
      assert CertRequests.observe().value == :resolved
      Sim.set(sim, running: [])
      shut(gate)
      spawn(fn -> CertRequests.observe() end)
      assert_receive {:gate, held}
      assert held == Process.whereis(CertRequests)
      open(gate)
      assert Sim.value().releasing == [@a]
      assert doc(sim)["withdrawing"] == if(step == :rename, do: [@a], else: [])
      says
    end

    # `@a` is withdrawn again: a sync has taken the mark, and only the word of the
    # gateway on these bytes ends it.
    defp ends_on_evidence!(sim) do
      assert %{"names" => [], "withdrawing" => [@a]} = doc(sim)
      for _ <- 1..2, do: assert(CertRequests.observe().value == :resolved)
      assert kept() == %{claims: %{@a => :withdrawing}, releasing: [], fallback: []}
      assert {:error, _} = Certs.issue(@a, ops: renewal())
      refute_received {:issued, _}
      Sim.load(sim)
      CertRequests.observe()
      assert doc(sim)["withdrawing"] == []
      released!()
    end

    test "lost around the final write, the name is withdrawn again [TC75]", %{sim: sim} do
      values =
        for step <- [:rename, :sync_dir] do
          File.rm(sim.path)

          {_, value} =
            with_result(fn ->
              says = in_final_write!(sim, step, broken())

              value =
                lost_and_held!(sim, says, fn ->
                  File.rm!(sim.path)
                  Sim.value()
                end)

              CertRequests.status()
              ends_on_evidence!(sim)
              value
            end)

          stop_supervised!(CertRequests)
          CertRequests.forget()
          value
        end

      assert [value, value] = values
      assert %{claims: %{@a => :withdrawing}, releasing: [@a]} = value
    end

    defp with_result(fun) do
      test = self()
      log = capture_log(fn -> send(test, {:result, fun.()}) end)
      assert_received {:result, result}
      {log, result}
    end

    test "a process that holds the file writes its own rows again [TC75]", %{sim: sim} do
      broken = broken()

      capture_log(fn ->
        unsynced!(sim, broken)
        File.rm!(sim.path)
        CertRequests.observe()
        assert %{"names" => [], "withdrawing" => []} = doc(sim)
        assert %{claims: %{@a => :withdrawing}, releasing: [@a]} = kept()
        Agent.update(broken, &%{&1 | now: []})
        CertRequests.observe()
      end)

      released!()
    end

    test "a pending release among the held rows is written with them [TC75]", %{sim: sim} do
      # The next process has read the file, or has written the names back.
      for first <- [:read, :written_back] do
        File.rm(sim.path)
        broken = broken()

        capture_log(fn ->
          says = in_final_write!(sim, :rename, broken)
          break(broken, :sync_dir)

          lost_and_held!(sim, says, fn ->
            if first == :written_back, do: File.rm!(sim.path)
          end)

          for _ <- 1..2 do
            assert CertRequests.observe().value == {:unresolved, :not_durable}
            assert %{"names" => [], "withdrawing" => [@a]} = doc(sim)
            assert kept().releasing == [@a]
            File.rm!(sim.path)
          end

          waiting = Task.async(fn -> CertRequests.withdraw(@a, 60_000) end)
          wait_until(fn -> :sys.get_state(CertRequests).waiters != [] end)
          break(broken, [])
          CertRequests.observe()
          # The sync takes the mark, and is not the end.
          assert Task.yield(waiting, 0) == nil
          assert [{_, @a, _}] = :sys.get_state(CertRequests).waiters
          ends_on_evidence!(sim)
          assert Task.await(waiting) == :complete
        end)

        stop_supervised!(CertRequests)
        CertRequests.forget()
      end
    end

    test "a file that this process has read and not synced is written again [TC75]", %{sim: sim} do
      still_held!(sim)
      broken = broken()
      pid = Sim.start_requests!(sim, [], breaking(broken, sim))
      assert CertRequests.observe().value == :resolved

      capture_log(fn ->
        break(broken, :sync_dir)
        lost!(pid)
        assert CertRequests.observe().value == {:unresolved, :not_durable}
        File.rm!(sim.path)
        assert CertRequests.observe().value == {:unresolved, :not_durable}
        assert Sim.on_disk(sim) == [@a]
        break(broken, [])
        assert %{value: :resolved, claimed: [{@a, :requested}]} = CertRequests.observe()
      end)
    end

    test "equal bytes after a fault are written once more [TC75]", %{sim: sim} do
      still_held!(sim)
      {stat, says} = disk()
      Sim.start_requests!(sim, [@b], fs: [stat: stat], read_wait: 60_000)
      CertRequests.observe()
      {value, before} = {Sim.value(), doc(sim)}

      capture_log(fn ->
        failed_look!(says, "io")
        refute Sim.value() == value
        CertRequests.observe()
      end)

      assert Sim.value() == value
      assert Map.delete(doc(sim), "write") == Map.delete(before, "write")
      refute doc(sim)["write"] == before["write"]
      again = bytes(sim)
      CertRequests.observe()
      assert bytes(sim) == again
    end

    test "without a real claim an absent path resolves and nothing is written [TC75]",
         %{sim: sim} do
      pid = Sim.start_requests!(sim, [@b])
      assert CertRequests.observe().value == :resolved
      lost!(pid)
      assert %{state: :active, value: :resolved, claimed: []} = CertRequests.observe()
      assert on_path(sim) == :absent
    end
  end

  test "a defect in an observation does not stop the process", %{sim: sim} do
    pid = Sim.start_requests!(sim, [@a], reload: fn -> raise "no systemctl here" end)
    log = capture_log(fn -> request(@a) && CertRequests.status() end)
    assert log =~ "observation failed"
    assert Process.alive?(pid)
  end

  test "the default sync works on a file and a directory of this system", %{sim: sim} do
    settled!(sim, [@a])
    assert request(@a) == {:ok, :added}
    assert CertRequests.status().durability == :ok
  end
end
