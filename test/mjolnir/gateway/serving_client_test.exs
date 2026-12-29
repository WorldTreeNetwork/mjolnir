defmodule Mjolnir.Gateway.ServingClientTest do
  @moduledoc """
  `Mjolnir.Gateway.Serving` against a real unix socket: tasks C1, C5b and C5c.

  The peer is a listener in this test, so its process id is this BEAM's.
  """

  use ExUnit.Case, async: false

  import ExUnit.CaptureLog

  alias Mjolnir.Gateway.Serving
  alias Mjolnir.Test.GatewayReplies, as: Replies
  alias Mjolnir.Test.GatewaySim, as: Sim
  alias Mjolnir.Test.GatewayUnit

  @frame 8 * 1024 * 1024

  setup do
    dir = Path.join(System.tmp_dir!(), "client-#{Mjolnir.VmId.generate()}")
    on_exit(fn -> File.rm_rf(dir) end)

    sim = Sim.start!(dir)
    Sim.save!(sim, "gateway.d/apps.toml", Sim.route("app.example.com", "10.0.0.2:3000"))
    for _ <- 1..3, do: Sim.signal(sim)

    path = Sim.socket_path()
    %{sim: sim, dir: dir, path: path, opts: [socket: path, unit_pids: &me/0]}
  end

  defp me, do: {:ok, [Sim.os_pid()]}

  defp listen(path, script) do
    {:ok, reply} = Agent.start_link(fn -> script end)
    Sim.listener!(path, fn -> Agent.get(reply, & &1) end)
    fn script -> Agent.update(reply, fn _ -> script end) end
  end

  defp questions do
    [
      served_alone: {"app.example.com", "10.0.0.2", 3000},
      points_to: "10.0.0.1",
      generated_equals: {"gateway.d/apps.toml", [{"app.example.com", "10.0.0.2", 3000}]}
    ]
  end

  defp routes(n) do
    for i <- 1..n do
      ip = "10.1.#{div(i, 256)}.#{rem(i, 256)}"

      Replies.route(%{
        "fqdn" => "h#{i}.example.com",
        "source" => "gateway.d/apps.toml",
        "backend" => ip <> ":80",
        "tcp" => %{"ip" => ip, "port" => 80}
      })
    end
  end

  defp with_hosts(answer, hosts), do: put_in(answer["applied"]["hosts"], hosts)

  # The refc binaries a process keeps alive, and its own heap.
  defp held(pid) do
    :erlang.garbage_collect(pid)
    {:binary, binaries} = Process.info(pid, :binary)
    {:memory, memory} = Process.info(pid, :memory)
    {binaries |> Enum.map(&elem(&1, 1)) |> Enum.sum(), memory}
  end

  describe "C1, the exchange" do
    test "an answer is reduced to its head and the answers", %{sim: sim, path: path, opts: opts} do
      listen(path, Sim.frame(Sim.answer(sim)))

      assert Serving.ask(questions(), opts) ==
               {:ok,
                %{
                  head: Sim.head(sim),
                  answers: %{served_alone: true, points_to: false, generated_equals: true}
                }}
    end

    test "path, process list, connection, peer, reply, process list, in that order", %{
      sim: sim,
      path: path
    } do
      parent = self()

      Sim.listener!(path, fn ->
        send(parent, :replying)
        Sim.frame(Sim.answer(sim))
      end)

      opts = [
        socket: path,
        unit_pids: fn ->
          send(parent, :list)
          me()
        end,
        peer_pid: fn _socket ->
          send(parent, :peer)
          me() |> then(fn {:ok, [pid]} -> {:ok, pid} end)
        end
      ]

      assert {:ok, _} = Serving.ask([], opts)
      assert {:messages, [:list, :peer, :replying, :list]} = Process.info(self(), :messages)

      # With no entry nothing else is looked at.
      flush()
      assert :absent = Serving.ask([], Keyword.put(opts, :socket, path <> "x"))
      assert {:messages, []} = Process.info(self(), :messages)
    end

    test "2,100 routes are asked well inside the deadline", %{sim: sim, path: path, opts: opts} do
      hosts = routes(2_100)
      listen(path, Sim.frame(with_hosts(Sim.answer(sim), hosts)))
      expected = for h <- hosts, do: {h["fqdn"], h["tcp"]["ip"], 80}

      {us, result} =
        :timer.tc(fn ->
          Serving.ask(
            [
              served_alone: expected,
              generated_equals: {"gateway.d/apps.toml", expected},
              points_to: "10.0.0.1"
            ],
            opts
          )
        end)

      assert {:ok, %{answers: answers}} = result
      assert answers == %{served_alone: true, generated_equals: true, points_to: false}
      assert us < 500_000
    end

    # Measured on 2026-12-29: 10,000 declarations of ordinary length pass, and
    # about 15,000 pass the cap. A frame of 8 MiB with 2,100 declarations passes.
    test "the largest answers are checked, or refused with the word heap", %{
      sim: sim,
      path: path,
      opts: opts
    } do
      answer = with_hosts(Sim.answer(sim), routes(2_100))
      reply = listen(path, Replies.padded(answer, @frame))
      assert {:ok, _} = Serving.ask([], opts)

      reply.(Sim.frame(with_hosts(answer, routes(10_000))))
      assert {:ok, _} = Serving.ask([], opts)

      reply.(Sim.frame(with_hosts(answer, routes(40_000))))
      assert {:unavailable, "heap"} = Serving.ask([], opts)
    end

    test "a caller's memory grows by the head and not by the reply, three at once", %{
      sim: sim,
      path: path,
      opts: opts
    } do
      answer = with_hosts(Sim.answer(sim), routes(2_100))
      listen(path, Replies.padded(answer, 4 * 1024 * 1024))

      for _ <- 1..3 do
        Task.async(fn ->
          {bytes, memory} = held(self())
          assert {:ok, result} = Serving.ask([points_to: "10.0.0.1"], opts)
          {bytes_after, memory_after} = held(self())
          assert result.answers.points_to == false
          {bytes_after - bytes, memory_after - memory}
        end)
      end
      |> Task.await_many(5_000)
      |> Enum.each(fn {bytes, memory} ->
        assert bytes < 1_000
        assert memory < 20_000
      end)
    end

    # The whole of the VM is measured, because a large binary is on no process's
    # heap. Measured on 2026-12-29 with four at once: 53 to 74 MiB for valid
    # answers near the limit; 230 to 249 MiB for replies that reach the cap, and
    # 580 to 1,030 MiB for the same replies without a cap.
    test "four decoders at once stay within four caps, and keep nothing", %{sim: sim} do
      answer = Sim.answer(sim)

      for {label, frame, expected, most} <- [
            {:near_the_limit, Replies.padded(with_hosts(answer, routes(2_100)), @frame), :ok,
             160},
            {:too_many_rows, Sim.frame(with_hosts(answer, routes(40_000))), "heap", 300},
            {:nested, "[" <> String.duplicate("[1],", 2_000_000) <> "1]\n", "heap", 300}
          ] do
        # A frame of its own for each, as a socket would give.
        serving = &if &1 == :lstat, do: :socket, else: {:ok, :binary.copy(frame), 7}
        opts = [serving: serving, unit_pids: fn -> {:ok, [7]} end, deadline_ms: 10_000]
        before = memory()
        sampler = spawn_link(fn -> sample(0) end)

        results =
          for(_ <- 1..4, do: Task.async(fn -> Serving.ask([], opts) end))
          |> Task.await_many(15_000)
          |> Enum.map(fn
            {:ok, _} -> :ok
            {:unavailable, word} -> word
          end)

        send(sampler, {:peak, self()})
        assert_receive {^sampler, peak}
        assert {label, results} == {label, List.duplicate(expected, 4)}

        mib = div(peak - before, 1024 * 1024)
        # Four frames at the least, or nothing was measured.
        assert {label, mib, mib in 20..most} == {label, mib, true}
        assert {label, memory() - before < 8 * 1024 * 1024} == {label, true}
      end
    end

    defp memory do
      Enum.each(Process.list(), &:erlang.garbage_collect/1)
      :erlang.memory(:total)
    end

    defp sample(peak) do
      receive do
        {:peak, from} -> send(from, {self(), peak})
      after
        0 -> sample(max(peak, :erlang.memory(:total)))
      end
    end

    test "large unknown fields inside a refusal do not leave with it", %{
      sim: sim,
      path: path,
      opts: opts
    } do
      blob = String.duplicate("q", @frame - 5_000)

      refused =
        put_in(Sim.answer(sim)["reload"], %{
          "started" => 4,
          "finished" => 4,
          "rejected" => %{"attempt" => 4, "kind" => "parse", "message" => blob}
        })

      listen(path, Sim.frame(refused))
      {before, _} = held(self())
      assert {:ok, %{head: head}} = Serving.ask([], opts)
      assert head.rejected == %{attempt: 4, kind: "parse"}

      # Not only the binaries of the process: what each string itself refers to.
      for text <- [head.instance, head.digest, head.rejected.kind],
          do: assert(:binary.referenced_byte_size(text) < 100)

      {later, _} = held(self())
      assert later - before < 1_000
      assert head.generation == 3
    end

    test "a caller is not made to wait, and nothing arrives after its deadline", %{
      sim: sim,
      path: path,
      opts: opts
    } do
      reply = listen(path, [:hang])
      {us, result} = :timer.tc(fn -> Serving.ask([], opts ++ [deadline_ms: 100]) end)
      assert result == {:unavailable, "deadline"}
      assert us < 300_000

      # Replies that arrive at the deadline, one way or the other.
      reply.([{:sleep, 4}, Sim.frame(Sim.answer(sim))])

      results = for n <- 1..60, do: Serving.ask([], opts ++ [deadline_ms: rem(n, 10) + 1])
      assert {:unavailable, "deadline"} in results
      Process.sleep(50)
      assert {:messages, []} = Process.info(self(), :messages)
      assert {:monitors, []} = Process.info(self(), :monitors)
      assert {:links, links} = Process.info(self(), :links)
      assert Enum.all?(links, &(is_port(&1) or Process.alive?(&1)))
    end

    test "a crash, a kill and a refusal say nothing of the reply", %{sim: sim} do
      secret = "s3cret-from-the-reply"
      parent = self()
      pids = [unit_pids: &me/0]

      log =
        capture_log(fn ->
          assert {:unavailable, "internal"} =
                   Serving.ask([], pids ++ [serving: fn _ -> raise secret end])

          assert {:unavailable, "internal"} =
                   Serving.ask([], pids ++ [serving: fn _ -> exit({secret, self()}) end])

          big = fn
            :lstat ->
              :socket

            {:request, _} ->
              send(parent, {:worker, self()})
              {:ok, String.duplicate(secret, 4_000_000), 1}
          end

          assert {:unavailable, "heap"} = Serving.ask([], pids ++ [serving: big])
          assert_receive {:worker, worker}
          refute Process.alive?(worker)

          assert {:unavailable, word} =
                   Serving.ask(
                     [],
                     pids ++
                       [
                         serving: fn
                           :lstat -> :socket
                           _ -> {:ok, Sim.frame(%{Sim.answer(sim) | "v" => secret}), Sim.os_pid()}
                         end
                       ]
                   )

          refute word =~ secret
          assert Serving.log_word?(word)
          Process.sleep(20)
        end)

      refute log =~ secret
    end

    test "the caller survives a worker it cannot have been linked to", %{path: path, opts: opts} do
      listen(path, String.duplicate("[", 9_000_000))
      Process.flag(:trap_exit, true)
      assert {:unavailable, "frame"} = Serving.ask([], opts)
      refute_received {:EXIT, _, _}
      refute_received {:DOWN, _, _, _, _}
    end
  end

  describe "C1 and C5g, the path" do
    test "only a missing entry is absent", %{sim: sim, dir: dir, path: path, opts: opts} do
      at = fn path -> Serving.ask([], Keyword.put(opts, :socket, path)) end

      assert at.(Path.join(dir, "none.sock")) == :absent
      assert at.(Path.join(dir, "no-directory/none.sock")) == :absent

      File.write!(Path.join(dir, "file"), "")
      assert at.(Path.join(dir, "file")) == {:unavailable, "not_socket"}
      assert at.(Path.join(dir, "file/below")) == {:unavailable, "path"}
      assert at.(Path.join(dir, "gateway.d")) == {:unavailable, "not_socket"}

      # A link is not followed, whether it leads to a live socket or nowhere.
      listen(path, Sim.frame(Sim.answer(sim)))
      File.ln_s!(path, Path.join(dir, "link"))
      File.ln_s!(Path.join(dir, "gone"), Path.join(dir, "dangling"))
      assert at.(Path.join(dir, "link")) == {:unavailable, "link"}
      assert at.(Path.join(dir, "dangling")) == {:unavailable, "link"}

      # Nor is a directory of the path that is one.
      File.ln_s!(Path.dirname(path), Path.join(dir, "linked"))
      assert at.(Path.join([dir, "linked", Path.basename(path)])) == {:unavailable, "link"}
      assert at.(Path.join([dir, "linked", "none.sock"])) == {:unavailable, "link"}
      assert {:ok, _} = at.(path)
    end

    test "a directory that cannot be searched is not absence", %{dir: dir, opts: opts} do
      shut = Path.join(dir, "shut")
      File.mkdir_p!(shut)
      File.chmod!(shut, 0o000)
      result = Serving.ask([], Keyword.put(opts, :socket, Path.join(shut, "serving.sock")))
      File.chmod!(shut, 0o700)

      # Root may search any directory. The line below holds for root as well.
      if System.cmd("id", ["-u"]) == {"0\n", 0},
        do: IO.puts("skipped: a refused lstat of the kernel, because this runs as root"),
        else: assert(result == {:unavailable, "permission"})

      # Refused at the directory, and at the entry in it.
      for refused <- [shut, Path.join(shut, "serving.sock")] do
        stat = &if &1 == refused, do: {:error, :eacces}, else: File.lstat(&1)
        opts = Keyword.merge(opts, socket: Path.join(shut, "serving.sock"), stat: stat)
        assert Serving.ask([], opts) == {:unavailable, "permission"}
      end
    end

    test "a socket nobody listens on refuses, and is not absence", %{path: path, opts: opts} do
      {:ok, socket} = :gen_tcp.listen(0, ifaddr: {:local, path})
      :gen_tcp.close(socket)
      assert {:ok, _} = File.lstat(path)
      assert Serving.ask([], opts) == {:unavailable, "connect"}
    end
  end

  describe "C5b, who answered" do
    test "a listener outside the process list is no answer", %{sim: sim, path: path, opts: opts} do
      listen(path, Sim.frame(Sim.answer(sim)))
      assert {:ok, _} = Serving.ask(questions(), opts)

      assert {:unavailable, "peer"} =
               Serving.ask(questions(), Keyword.put(opts, :unit_pids, fn -> {:ok, [1]} end))
    end

    test "the process must be in the list before and after", %{sim: sim, path: path, opts: opts} do
      listen(path, Sim.frame(Sim.answer(sim)))
      me = Sim.os_pid()

      ask = fn lists ->
        {:ok, left} = Agent.start_link(fn -> lists end)
        pop = fn -> Agent.get_and_update(left, fn [first | rest] -> {first, rest} end) end
        Serving.ask([], Keyword.put(opts, :unit_pids, pop))
      end

      assert ask.([{:ok, [me]}, {:ok, [1]}]) == {:unavailable, "peer"}
      assert ask.([{:ok, [1]}, {:ok, [me]}]) == {:unavailable, "peer"}

      # The `/bin/kill` of a reload is in the group for a moment.
      assert {:ok, _} = ask.([{:ok, [me, 77]}, {:ok, [me]}])
      assert {:ok, _} = ask.([{:ok, [me]}, {:ok, [77, me]}])

      # A second read that fails is not absence.
      assert ask.([{:ok, [me]}, {:error, :enoent}]) == {:unavailable, "procs"}
    end

    test "a process list that is missing, empty or not numbers is no answer", %{
      sim: sim,
      dir: dir,
      path: path
    } do
      listen(path, Sim.frame(Sim.answer(sim)))
      procs = Path.join(dir, "cgroup.procs")
      ask = fn -> Serving.ask([], socket: path, unit_procs: procs) end

      assert ask.() == {:unavailable, "procs"}

      for text <- ["", "\n", "#{Sim.os_pid()}\nx\n", "#{Sim.os_pid()}x\n", "0\n", "-4\n"] do
        File.write!(procs, text)
        assert {text, ask.()} == {text, {:unavailable, "procs"}}
      end

      File.write!(procs, "#{Sim.os_pid()}\n")
      assert {:ok, _} = ask.()
      File.write!(procs, "77\n#{Sim.os_pid()}\n")
      assert {:ok, _} = ask.()
    end

    test "peer credentials that cannot be read are no answer", %{sim: sim, path: path, opts: opts} do
      listen(path, Sim.frame(Sim.answer(sim)))

      for answer <- [:error, {:ok, 0}, {:ok, -1}, {:ok, nil}] do
        assert Serving.ask([], opts ++ [peer_pid: fn _ -> answer end]) ==
                 {:unavailable, "credentials"}
      end
    end

    test "an entry removed after it was seen is not absence", %{sim: sim, path: path, opts: opts} do
      listen(path, Sim.frame(Sim.answer(sim)))

      # The list is read between the look at the path and the connection.
      remove = fn ->
        File.rm(path)
        me()
      end

      assert Serving.ask([], Keyword.put(opts, :unit_pids, remove)) == {:unavailable, "connect"}
      assert Serving.ask([], opts) == :absent
    end

    @tag timeout: 120_000
    test "Linux: the default reader finds the service and refuses a copy started by hand" do
      GatewayUnit.with_unit(fn socket ->
        assert {:ok, %{head: unit}} = Serving.ask([], socket: socket)

        copy = GatewayUnit.copy!()
        assert GatewayUnit.user(copy.pid) == GatewayUnit.user()
        refute copy.pid in GatewayUnit.pids()

        # It answers like any gateway. Only the process list tells it apart.
        listed = [socket: copy.socket, unit_pids: fn -> {:ok, [copy.pid]} end]
        assert {:ok, %{head: head}} = Serving.ask([], listed)
        assert head.instance != unit.instance
        assert Serving.ask([], socket: copy.socket) == {:unavailable, "peer"}

        # The unit is still the one that is believed.
        assert {:ok, %{head: %{instance: instance}}} = Serving.ask([], socket: socket)
        assert instance == unit.instance
      end)
    end

    test "the binary under test is the one cargo was told to build" do
      saved = System.get_env("CARGO_TARGET_DIR")
      on_exit(fn -> System.put_env(%{"CARGO_TARGET_DIR" => saved}) end)

      for {set, dir} <- [
            {nil, Path.expand("native/target")},
            {"", Path.expand("native/target")},
            {"/shared/target", "/shared/target"}
          ] do
        System.put_env(%{"CARGO_TARGET_DIR" => set})
        assert Mjolnir.Test.GatewayBinary.bin() == Path.join(dir, "debug/mjolnir-gateway")
      end
    end

    test "a missing Linux fixture is said, and fails where it is required" do
      name = "MJOLNIR_TEST_REQUIRE_LINUX_FIXTURES"
      saved = System.get_env(name)
      on_exit(fn -> System.put_env(%{name => saved}) end)

      System.delete_env(name)

      assert ExUnit.CaptureIO.capture_io(fn -> GatewayUnit.skip("no unit") end) ==
               "skipped: no unit\n"

      System.put_env(name, "1")
      assert_raise ExUnit.AssertionError, ~r/no unit/, fn -> GatewayUnit.skip("no unit") end
    end
  end

  # The limit of a reply is 8 MiB with its newline. The sizes are written out
  # here, and counted on the bytes that are sent.
  describe "C5c, the edge of 8 MiB" do
    @below 8_388_607
    @limit 8_388_608
    @above 8_388_609

    defp line(answer, size) do
      frame = Replies.padded(answer, size)
      assert {byte_size(frame), :binary.matches(frame, "\n")} == {size, [{size - 1, 1}]}
      frame
    end

    # A named question adds `host`, which the client drops.
    defp named(answer) do
      Map.put(answer, "host", %{"name" => "app.example.com", "class" => "local"})
    end

    test "a line of 8 MiB is an answer, and one byte more is not", %{
      sim: sim,
      path: path,
      opts: opts
    } do
      reply = listen(path, [])
      opts = opts ++ [deadline_ms: 3_000]

      for answer <- [Sim.answer(sim), named(Sim.answer(sim))] do
        for size <- [@below, @limit] do
          reply.([line(answer, size)])
          assert {^size, {:ok, _}} = {size, Serving.ask([], opts)}
        end

        # Whether the peer closes or not.
        for rest <- [[], [:hang]] do
          reply.([line(answer, @above) | rest])
          assert {rest, Serving.ask([], opts)} == {rest, {:unavailable, "frame"}}
        end
      end

      # Within the limit the end of the stream is still required.
      reply.([line(Sim.answer(sim), @limit), :hang])
      assert Serving.ask([], Keyword.put(opts, :deadline_ms, 300)) == {:unavailable, "deadline"}
    end

    # Wrong: one more read at the limit. It gives `truncated` or `deadline`.
    test "8 MiB without a newline is refused at once", %{sim: sim, path: path, opts: opts} do
      reply = listen(path, [])
      opts = opts ++ [deadline_ms: 3_000]

      for answer <- [Sim.answer(sim), named(Sim.answer(sim))] do
        open = fn size ->
          bytes = binary_part(line(answer, size + 1), 0, size)
          assert {byte_size(bytes), :binary.match(bytes, "\n")} == {size, :nomatch}
          bytes
        end

        for size <- [@limit, @above], rest <- [[], [:hang]] do
          reply.([open.(size) | rest])
          {us, result} = :timer.tc(fn -> Serving.ask([], opts) end)
          assert {size, rest, result} == {size, rest, {:unavailable, "frame"}}
          assert us < 2_000_000
        end

        # One byte less can still become a line.
        reply.([open.(@below)])
        assert Serving.ask([], opts) == {:unavailable, "truncated"}
        reply.([open.(@below), :hang])
        assert Serving.ask([], Keyword.put(opts, :deadline_ms, 300)) == {:unavailable, "deadline"}
        reply.([open.(@below), {:sleep, 50}, "\n"])
        assert {:ok, _} = Serving.ask([], opts)
      end
    end

    test "the seam has the same edge", %{sim: sim} do
      ask = fn frame ->
        serving = &if &1 == :lstat, do: :socket, else: {:ok, frame, 7}
        opts = [serving: serving, unit_pids: fn -> {:ok, [7]} end, deadline_ms: 3_000]
        Serving.ask([], opts)
      end

      assert {:ok, _} = ask.(line(Sim.answer(sim), @limit))
      assert ask.(line(Sim.answer(sim), @above)) == {:unavailable, "frame"}
      assert ask.(String.duplicate(" ", @limit)) == {:unavailable, "frame"}
      assert ask.(String.duplicate(" ", @below)) == {:unavailable, "truncated"}
    end
  end

  describe "C1, compared with an answer that is held" do
    test "one instance does not go back, and another starts anywhere", %{
      sim: sim,
      path: path,
      opts: opts
    } do
      listen(path, Sim.frame(Sim.answer(sim)))
      held = Sim.head(sim)
      assert held.generation == 3
      ask = fn previous -> Serving.ask([], opts ++ [previous: previous]) end

      assert ask.(%{held | generation: 4}) == {:unavailable, "generation"}
      assert ask.(%{held | generation: 4, digest: "other"}) == {:unavailable, "generation"}
      assert {:ok, _} = ask.(held)
      assert {:ok, _} = ask.(%{held | generation: 2, digest: "other"})
      assert {:ok, _} = ask.(%{held | generation: 4, instance: Sim.instance()})
      assert {:ok, _} = ask.(nil)
    end
  end

  describe "C5c, whole or not at all" do
    test "each reply that breaks one rule is no answer, and the next call is answered", %{
      sim: sim,
      path: path,
      opts: opts
    } do
      answer = Sim.answer(sim)
      held = Sim.head(sim)
      reply = listen(path, [])
      opts = opts ++ [previous: held]

      for {label, words, build} <- Replies.refused("10.0.0.1") ++ [Replies.contradiction()] do
        reply.(build.(answer, held))

        assert {^label, {:unavailable, word}} = {label, Serving.ask(questions(), opts)}
        assert {label, word in words, word} == {label, true, word}
        assert Serving.log_word?(word)

        reply.(Sim.frame(answer))
        assert {^label, {:ok, _}} = {label, Serving.ask(questions(), opts)}
      end
    end

    test "unusual answers are accepted", %{sim: sim, path: path, opts: opts} do
      reply = listen(path, [])

      for {label, build} <- Replies.accepted() do
        reply.(Sim.frame(build.(Sim.answer(sim))))
        assert {^label, {:ok, result}} = {label, Serving.ask([points_to: "10.0.0.1"], opts)}

        assert Enum.sort(Map.keys(result)) == [:answers, :head]

        assert Enum.sort(Map.keys(result.head)) ==
                 ~w(digest finished generation instance rejected started)a

        assert :erts_debug.flat_size(result) < 100
      end
    end

    test "a port spelled with leading zeroes in 1,100 bytes is the port", %{
      sim: sim,
      path: path,
      opts: opts
    } do
      backend = "10.0.0.9:" <> String.pad_leading("80", 1_091, "0")
      assert byte_size(backend) == 1_100
      padded = Replies.route(%{"backend" => backend})
      listen(path, Sim.frame(update_in(Sim.answer(sim)["applied"]["hosts"], &(&1 ++ [padded]))))

      assert {:ok, %{answers: %{served_alone: true, points_to: true}}} =
               Serving.ask(
                 [served_alone: {"other.example.com", "10.0.0.9", 80}, points_to: "10.0.0.9"],
                 opts
               )
    end
  end

  describe "the questions" do
    setup %{sim: sim, path: path, opts: opts} do
      reply = listen(path, [])

      ask = fn hosts, questions ->
        reply.(Sim.frame(with_hosts(Sim.answer(sim), Sim.mark(hosts))))
        assert {:ok, %{answers: answers}} = Serving.ask(questions, opts)
        answers
      end

      %{ask: ask}
    end

    defp at(ip, port \\ 80, more \\ %{}),
      do: Replies.route(%{"tcp" => Map.merge(%{"ip" => ip, "port" => port}, more)})

    defp unix, do: Replies.route() |> Map.delete("tcp") |> Map.put("unix", "/a")

    defp alias_row, do: Replies.route(%{"kind" => "alias"}) |> Map.delete("tcp")

    test "served alone", %{ask: ask} do
      alone = fn hosts ->
        ask.(hosts, served_alone: {"other.example.com", "10.0.0.9", 80}).served_alone
      end

      assert alone.([at("10.0.0.9")])
      assert alone.([at("10.0.0.9"), at("10.0.0.9")])
      assert alone.([alias_row(), at("10.0.0.9")])
      refute alone.([])
      refute alone.([at("10.0.0.8")])
      refute alone.([at("10.0.0.9", 81)])
      refute alone.([at("10.0.0.9"), at("10.0.0.8")])
      refute alone.([at("10.0.0.9", 80, %{"scope" => 1})])
      refute alone.([Replies.route(Sim.endpoint("[::ffff:10.0.0.9%3]:80"))])
      refute alone.([unix()])
      refute alone.([alias_row()])
    end

    test "points to", %{ask: ask} do
      points = fn hosts, ip -> ask.(hosts, points_to: ip).points_to end

      assert points.([at("10.0.0.1")], "10.0.0.1")
      assert points.([at("10.0.0.1", 0)], "10.0.0.1")
      assert points.([at("::ffff:10.0.0.1")], "10.0.0.1")
      assert points.([at("fe80::1", 80, %{"scope" => 3})], "10.0.0.1")
      refute points.([at("10.0.0.2"), alias_row()], "10.0.0.1")

      # `[::ffff:10.0.0.30%3]:80` as the gateway writes it (D2): dotted, and with
      # its scope. The controller does not compare a scope, so it may be A.
      mapped = Sim.endpoint("[::ffff:10.0.0.30%3]:80")
      assert mapped == %{"tcp" => %{"ip" => "10.0.0.30", "port" => 80, "scope" => 3}}
      assert points.([Replies.route(mapped)], "10.0.0.1")
      unscoped = Sim.endpoint("[::ffff:10.0.0.30]:80")
      assert unscoped == %{"tcp" => %{"ip" => "10.0.0.30", "port" => 80}}
      refute points.([Replies.route(unscoped)], "10.0.0.1")
      refute points.([unix()], "10.0.0.1")
      assert points.([], "no address")
    end

    test "generated equals", %{ask: ask} do
      row = {"other.example.com", "10.0.0.9", 80}

      equals = fn hosts, wanted ->
        ask.(hosts, generated_equals: {"gateway.toml", wanted}).generated_equals
      end

      other = Map.put(at("10.0.0.1"), "source", "gateway.d/x.toml")
      assert equals.([at("10.0.0.9"), other], [row])
      assert equals.([other], [])
      refute equals.([at("10.0.0.9")], [])
      refute equals.([], [row])
      refute equals.([at("10.0.0.9"), at("10.0.0.9")], [row])
      refute equals.([at("10.0.0.9", 80, %{"scope" => 1})], [row])
      refute equals.([unix()], [row])
      refute equals.([at("10.0.0.9"), alias_row()], [row])
    end
  end

  describe "the setting" do
    test "three values, and any other is required and is logged" do
      # The test configuration drops lines below `warning`.
      Logger.put_module_level(Serving, :info)
      on_exit(fn -> Logger.delete_module_level(Serving) end)

      for {value, mode} <- [
            {:auto, :auto},
            {:off, :off},
            {:required, :required},
            {"auto", :auto},
            {"off", :off},
            {"required", :required}
          ] do
        opts = [gateway_serving_query: value]
        assert Serving.query_mode(opts) == mode
        log = capture_log(fn -> assert Serving.log_mode(opts) == mode end)
        assert log =~ "[info]"
        assert log =~ "serving query mode is #{mode}"
      end

      for value <- ["Auto", "", "on", nil, 1] do
        opts = [gateway_serving_query: value]
        log = capture_log(fn -> assert Serving.log_mode(opts) == :required end)
        assert log =~ "[warning]"
        assert log =~ "is not auto, off or required; serving query mode is required"
      end
    end

    test "the environment reaches the setting as it was written" do
      keys = ~w(MJOLNIR_GATEWAY_SERVING_QUERY MJOLNIR_GATEWAY_SERVING_SOCKET)
      saved = Map.new(keys, &{&1, System.get_env(&1)})
      on_exit(fn -> System.put_env(saved) end)

      read = fn env ->
        System.put_env(env)
        Config.Reader.read!("config/runtime.exs", env: :test)[:mjolnir] || []
      end

      for value <- ["off", "sometimes"] do
        config = read.(%{hd(keys) => value, List.last(keys) => "/tmp/x.sock"})
        assert config[:gateway_serving_query] == value
        assert config[:gateway_serving_socket] == "/tmp/x.sock"
      end

      refute Keyword.has_key?(read.(Map.new(keys, &{&1, nil})), :gateway_serving_query)
      assert Application.fetch_env!(:mjolnir, :gateway_serving_query) == :auto
    end

    test "off does not switch off a question asked for its own sake", %{
      sim: sim,
      path: path,
      opts: opts
    } do
      # Stands for another read-only operation, which D11 leaves alone.
      listen(path, Sim.frame(Sim.answer(sim)))
      opts = opts ++ [gateway_serving_query: :off]
      assert {:ok, _} = Serving.ask([], opts)

      assert {:unavailable, "peer"} =
               Serving.ask([], Keyword.put(opts, :unit_pids, fn -> {:ok, [1]} end))
    end
  end

  defp flush do
    receive do
      _ -> flush()
    after
      0 -> :ok
    end
  end
end
