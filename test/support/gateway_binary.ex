defmodule Mjolnir.Test.GatewayBinary do
  @moduledoc """
  The debug binary of the gateway as a child of this BEAM, for the tests tagged
  `:gateway_binary`. It is not built here: `cargo test --no-run` in
  `native/mjolnir_gateway` builds it, with the test hooks that the gate needs.
  `excluded/1` tells the test helper whether it can be used.

  `gate: true` makes it stop at each named step until the test's gate server
  answers. The server answers at once, except for a step that `hold/2` named.
  """

  import ExUnit.Callbacks, only: [on_exit: 1]

  alias Mjolnir.Gateway.Config
  alias Mjolnir.Test.GatewaySim, as: Sim

  @request ~s({"v":1,"op":"serving"}\n)

  # The variable of the gate in `src/hooks.rs`. Its name is compiled in only with
  # the test hooks, which a release build cannot have.
  @hook "MJOLNIR_TEST_PUBLISH_GATE"
  @sources "native/mjolnir_gateway/src"
  @build "build it with `cargo test --no-run` in native/mjolnir_gateway"

  @doc """
  The tags that `test/test_helper.exs` excludes for this binary: none when it can
  be used, else `:gateway_binary`. One printed line says which, and why.

  With `MJOLNIR_REQUIRE_GATEWAY_BINARY=1` a binary that cannot be used ends the
  run before a test.
  """
  def excluded(opts \\ []) do
    bin = Keyword.get_lazy(opts, :bin, &bin/0)

    required? =
      Keyword.get(opts, :required, System.get_env("MJOLNIR_REQUIRE_GATEWAY_BINARY")) == "1"

    case {usable(bin, Keyword.get(opts, :sources, @sources)), required?} do
      {:ok, _} ->
        IO.puts(
          "The :gateway_binary tests are included: #{bin} has the test hooks and is not older than its sources."
        )

        []

      {{:error, why}, false} ->
        IO.puts("The :gateway_binary tests are excluded: #{why}; #{@build}.")
        [:gateway_binary]

      {{:error, why}, true} ->
        Mix.raise("MJOLNIR_REQUIRE_GATEWAY_BINARY=1, and #{why}; #{@build}.")
    end
  end

  defp usable(bin, sources) do
    {newest, changed} =
      Path.join(sources, "**")
      |> Path.wildcard()
      |> Enum.map(&{&1, File.stat!(&1, time: :posix)})
      |> Enum.filter(fn {_, stat} -> stat.type == :regular end)
      |> Enum.map(fn {path, stat} -> {path, stat.mtime} end)
      |> Enum.max_by(&elem(&1, 1))

    case File.stat(bin, time: :posix) do
      {:ok, %{type: :regular, mtime: built}} when built < changed ->
        {:error, "#{bin} is older than #{newest}"}

      {:ok, %{type: :regular}} ->
        if :binary.match(File.read!(bin), @hook) == :nomatch,
          do: {:error, "#{bin} has no test hooks, as `cargo build` makes it"},
          else: :ok

      _ ->
        {:error, "#{bin} does not exist"}
    end
  end

  @doc "What cargo made: in `CARGO_TARGET_DIR` when it is set, as cargo does."
  def bin do
    target =
      case System.get_env("CARGO_TARGET_DIR") do
        dir when dir in [nil, ""] -> "native/target"
        dir -> dir
      end

    Path.expand(Path.join(target, "debug/mjolnir-gateway"))
  end

  @doc "Files with `config` after the listeners and the certificate."
  def files!(config) do
    dir = Path.join(System.tmp_dir!(), "gwb-#{Mjolnir.VmId.generate()}")
    File.mkdir_p!(Path.join(dir, "gateway.d"))
    File.chmod!(dir, 0o700)
    on_exit(fn -> File.rm_rf(dir) end)

    {_, 0} =
      System.cmd(
        "openssl",
        ~w(req -x509 -newkey rsa:2048 -nodes -days 2 -subj /CN=localhost) ++
          ["-keyout", Path.join(dir, "static.key"), "-out", Path.join(dir, "static.crt")],
        stderr_to_stdout: true
      )

    File.write!(Path.join(dir, "gateway.toml"), """
    listen = "127.0.0.1:0"
    listen_tls = "127.0.0.1:0"
    connect_timeout_secs = 2

    [tls]
    cert = "#{dir}/static.crt"
    key = "#{dir}/static.key"

    #{config}
    """)

    dir
  end

  @doc """
  Start it on the files in `dir`. `socket:` is the path it listens at, or
  `false` for none. Each copy has a state directory of its own. `bin:` is another
  binary, `under:` a command that executes it, `owner:` that of the state.
  """
  def start!(dir, opts \\ []) do
    state = Path.join(dir, "state-#{Mjolnir.VmId.generate()}")
    File.mkdir_p!(state)
    if opts[:owner], do: {_, 0} = System.cmd("chown", [opts[:owner], state])

    [command | args] = Keyword.get(opts, :under, []) ++ [Keyword.get(opts, :bin, bin())]
    socket = Keyword.get_lazy(opts, :socket, fn -> Path.join(dir, "s.sock") end)
    gate = if opts[:gate], do: gate!()

    env =
      [
        {"PATH", "/usr/bin:/bin"},
        {"NO_COLOR", "1"},
        {"STATE_DIRECTORY", state},
        {"GATEWAY_CONFIG", Path.join(dir, "gateway.toml")},
        {"MJOLNIR_TEST_RELAY", "off"},
        {"MJOLNIR_TEST_EXIT_WITH_STDIN", "1"}
      ] ++
        if(socket, do: [{"MJOLNIR_GATEWAY_SERVING_SOCKET", socket}], else: []) ++
        if(gate, do: [{"MJOLNIR_TEST_PUBLISH_GATE", gate.path}], else: [])

    parent = self()

    owner =
      spawn_link(fn ->
        port =
          Port.open({:spawn_executable, System.find_executable(command)}, [
            :binary,
            :stderr_to_stdout,
            :exit_status,
            args: args,
            cd: dir,
            env: for({key, value} <- env, do: {to_charlist(key), to_charlist(value)})
          ])

        {:os_pid, pid} = Port.info(port, :os_pid)
        send(parent, {self(), pid})
        keep_log(port, "")
      end)

    pid =
      receive do
        {^owner, pid} -> pid
      end

    gw = %{dir: dir, state: state, socket: socket || Path.join(dir, "s.sock"), pid: pid}
    gw = Map.merge(gw, %{owner: owner, gate: gate})

    eventually(fn ->
      log(gw) =~ "serving socket is listening" or log(gw) =~ "serving socket was not created"
    end)

    gw
  end

  defp keep_log(port, log) do
    receive do
      {^port, {:data, data}} -> keep_log(port, log <> data)
      {^port, {:exit_status, code}} -> keep_log(port, log <> "exit #{code}")
      {:log, from} -> send(from, {self(), log}) && keep_log(port, log)
    end
  end

  def log(gw) do
    send(gw.owner, {:log, self()})
    owner = gw.owner

    receive do
      {^owner, log} -> log
    after
      5_000 -> raise "the owner of the gateway is gone"
    end
  end

  def hangup(gw), do: {_, 0} = System.cmd("kill", ["-HUP", "#{gw.pid}"])

  # ── The gate ──────────────────────────────────────────────────────────────

  defp gate! do
    path = Sim.socket_path()
    test = self()

    server =
      spawn_link(fn ->
        {:ok, listener} =
          :gen_tcp.listen(0, [:binary, active: false, packet: :line, ifaddr: {:local, path}])

        send(test, {self(), :ready})
        {:ok, socket} = :gen_tcp.accept(listener)
        steps(socket)
      end)

    receive do
      {^server, :ready} -> :ok
    end

    %{path: path, server: server}
  end

  defp steps(socket) do
    with {:ok, line} <- :gen_tcp.recv(socket, 0) do
      step = String.trim(line)

      # A hold is only looked for here, so it covers one step.
      receive do
        {:hold, ^step, from} ->
          send(from, {:held, step})

          receive do
            :release -> :ok
          end
      after
        0 -> :ok
      end

      :gen_tcp.send(socket, ".")
      steps(socket)
    end
  end

  @doc "The next time the gateway reaches `step`, it stays there."
  def hold(gw, step), do: send(gw.gate.server, {:hold, step, self()})

  def await_held(step) do
    receive do
      {:held, ^step} -> :ok
    after
      10_000 -> raise "the gateway did not reach #{step}"
    end
  end

  def release(gw), do: send(gw.gate.server, :release)

  # ── What it says ──────────────────────────────────────────────────────────

  @doc "Forward a question as the client would send it: `{:ok, frame, peer}`."
  def forward(gw) do
    {:ok, socket} =
      :gen_tcp.connect({:local, gw.socket}, 0, [:binary, active: false], 1_000)

    peer = peer(socket)
    :ok = :gen_tcp.send(socket, @request)
    frame = read(socket, "")
    :gen_tcp.close(socket)
    {:ok, frame, peer}
  end

  defp read(socket, seen) do
    case :gen_tcp.recv(socket, 0, 2_000) do
      {:ok, data} -> read(socket, seen <> data)
      {:error, :closed} -> seen
    end
  end

  # Kernel constants, not the client's: LOCAL_PEERPID and SO_PEERCRED.
  defp peer(socket) do
    {level, option} = if :os.type() == {:unix, :linux}, do: {1, 17}, else: {0, 2}
    {:ok, [{:raw, _, _, bytes}]} = :inet.getopts(socket, [{:raw, level, option, 12}])
    <<pid::native-32, _::binary>> = bytes
    pid
  end

  def answer(gw) do
    {:ok, frame, _} = forward(gw)
    Jason.decode!(frame)
  end

  def generation(gw), do: answer(gw)["applied"]["generation"]

  @doc "SIGHUP, and wait for the table of a later attempt."
  def load!(gw) do
    before = generation(gw)
    hangup(gw)
    eventually(fn -> generation(gw) > before end)
  end

  def check(gw, call \\ %{}) do
    Config.check(
      [bin: bin(), config: Path.join(gw.dir, "gateway.toml"), routes_enabled: true] ++
        Map.to_list(call)
    )
  end

  # ── The controller's options ──────────────────────────────────────────────

  @doc "Everything real: the socket, the peer, the checks, the signal, the marker."
  def render(gw) do
    [
      path: Path.join(gw.dir, "gateway.d/apps.toml"),
      check: &check(gw, &1),
      reload: fn -> hangup(gw) end,
      read_applied: fn -> File.read(Path.join(gw.state, "applied-config")) end,
      read_generated: &File.read/1,
      confirm_poll: 50,
      budget: 10_000
    ] ++ asking(gw)
  end

  def asking(gw), do: [serving: nil, socket: gw.socket, unit_pids: fn -> {:ok, [gw.pid]} end]

  def eventually(fun, left \\ 400)
  def eventually(_, 0), do: raise("it did not happen")

  def eventually(fun, left) do
    if fun.() do
      :ok
    else
      Process.sleep(50)
      eventually(fun, left - 1)
    end
  end
end
