defmodule Mjolnir.CallIngressGatewayTest do
  # add-call-e2ee C3, runtime packet R3 (proposal-2026-12-07-c3-runtime-packet.md): the REAL
  # mjolnir-gateway binary (accepted unix/TLS interface, GATEWAY-UNIX.md; review 5c0ab311) in front
  # of the REAL Bandit call ingress listener (Mjolnir.CallIngress), driven by a raw TLS client.
  #
  # Opt-in only (`:gateway_integration`, excluded by test_helper). Run by
  # scripts/c3/r3-gateway-bandit.sh, which builds/hashes the gateway, makes the temp tree and
  # certificate, picks the ports and (on Linux as root) wraps everything in a loopback-only network
  # namespace so the gateway's Iroh endpoint cannot reach the internet. Environment:
  #   R3_GATEWAY_BIN   gateway binary (its sha256 is recorded by the runner)
  #   R3_WORK          temp tree (root or runner owned, not group/world writable)
  #   R3_CERT/R3_KEY   TLS leaf pair for call.example.test (SAN), readable by the gateway
  #   R3_CA            the private CA that signed it; the only trust anchor of the verifying client
  #   R3_TLS_PORT, R3_PLAIN_PORT  loopback ports for the gateway listeners
  #   R3_GATEWAY_PREFIX  optional argv prefix, e.g. "setpriv --reuid=61001 --regid=61001 --clear-groups --"
  #   R3_SOCKET_GID    gid that may connect to the ingress socket (the gateway's; default: ours)
  #   R3_PAGE_DIR      optional staged page dir (default: the unit fixture page)
  #
  # R1 hold (scripts/c3/r1-browser-exec.sh only). When R1_HOLD_DIR is set, one more test is
  # compiled: it starts the phase B stack, proves one verified request, writes R1_HOLD_DIR/ready
  # and keeps the stack up until R1_HOLD_DIR/stop appears or R1_HOLD_MS passes. R1_RELAYS replaces
  # the placeholder relay list, and R1_GATEWAY_LIMIT_S the gateway's outer `timeout`. An R3 run
  # sets none of them, so its six tests and their limits are unchanged.
  #
  # Phase A ("never dials"): the route points at a RECORDING unix listener that counts accepted
  # connections. A positive control proves the recorder sees a dial. Phase B: the route points at
  # the real CallIngress socket; host / body / pipeline matrix with the terminal plug deciding
  # every request, and a parity control against a direct unix connection.
  use ExUnit.Case, async: false

  alias Mjolnir.CallIngress
  alias Mjolnir.CallIngress.Config
  alias Mjolnir.CallPage
  alias Mjolnir.CallPageFixture, as: Fixture
  import Mjolnir.CallIngressWire

  @moduletag :gateway_integration
  @moduletag timeout: 120_000
  @apex "example.test"
  @host "call.example.test"
  @relays "https://relay-a.example.test:443"
  @ready_ms 30_000
  @stop_ms 10_000

  defp env!(k),
    do: System.get_env(k) || flunk("R3: #{k} is required (run scripts/c3/r3-gateway-bandit.sh)")

  setup_all do
    work = env!("R3_WORK")
    tls = String.to_integer(env!("R3_TLS_PORT"))
    plain = String.to_integer(env!("R3_PLAIN_PORT"))
    bin = env!("R3_GATEWAY_BIN")
    assert File.regular?(bin)
    prefix = (System.get_env("R3_GATEWAY_PREFIX") || "") |> String.split(" ", trim: true)
    {gid, 0} = System.cmd("id", ["-g"])
    sgid = String.to_integer(System.get_env("R3_SOCKET_GID") || String.trim(gid))
    {uid, 0} = System.cmd("id", ["-u"])

    {:ok,
     work: work,
     tls: tls,
     plain: plain,
     bin: bin,
     prefix: prefix,
     sgid: sgid,
     uid: String.to_integer(String.trim(uid)),
     cert: env!("R3_CERT"),
     ca: env!("R3_CA"),
     key: env!("R3_KEY"),
     authority: "#{@host}:#{tls}"}
  end

  setup ctx do
    case_dir = Path.join(ctx.work, "c#{System.unique_integer([:positive])}")
    File.mkdir!(case_dir)
    File.chmod!(case_dir, 0o755)

    {page, shell} =
      case System.get_env("R3_PAGE_DIR") do
        nil ->
          p = Path.join(case_dir, "page")
          {p, Fixture.write!(p)}

        p ->
          {p, File.read!(Path.join(p, "index.html"))}
      end

    saved = Map.new([:call_page_dir, :call_relays], &{&1, Application.get_env(:mjolnir, &1)})
    Application.put_env(:mjolnir, :call_page_dir, page)
    relays = System.get_env("R1_RELAYS") || @relays
    Application.put_env(:mjolnir, :call_relays, relays)
    CallPage.forget(page)

    on_exit(fn ->
      CallPage.forget(page)

      Enum.each(saved, fn
        {k, nil} -> Application.delete_env(:mjolnir, k)
        {k, v} -> Application.put_env(:mjolnir, k, v)
      end)
    end)

    {:ok, case_dir: case_dir, shell: String.replace(shell, "__MJOLNIR_CALL_RELAYS__", relays)}
  end

  # ── gateway process (bounded start, bounded stop, full log kept) ────────────────────────────

  defp gateway!(ctx, sock) do
    assert byte_size(sock) <= 100, "socket path over the shared 100-byte cap: #{sock}"
    dir = Path.join(ctx.case_dir, "gw")

    for d <- [
          dir,
          Path.join(dir, "gateway.d"),
          Path.join(dir, "state"),
          Path.join(dir, "http01"),
          Path.join(dir, "home")
        ] do
      File.mkdir_p!(d)
      # The gateway process is a numeric uid that does not own these root-created
      # directories. It must create STATE_DIRECTORY/acme and write under home.
      File.chmod!(d, 0o777)
    end

    toml = """
    listen = "127.0.0.1:#{ctx.plain}"
    listen_tls = "127.0.0.1:#{ctx.tls}"
    connect_timeout_secs = 3

    [tls]
    cert = "#{ctx.cert}"
    key = "#{ctx.key}"

    [[domain]]
    suffix = "#{@apex}"

    [[route]]
    apex = "#{@apex}"
    subdomain = "call"
    backend = "unix:#{sock}"
    require_tls = true
    """

    conf = Path.join(dir, "gateway.toml")
    File.write!(conf, toml)
    File.chmod!(conf, 0o644)
    log = Path.join(dir, "gateway.log")

    env = [
      {~c"GATEWAY_CONFIG", ~c"#{conf}"},
      {~c"GATEWAY_CONFIG_D", ~c"#{Path.join(dir, "gateway.d")}"},
      {~c"STATE_DIRECTORY", ~c"#{Path.join(dir, "state")}"},
      {~c"MJOLNIR_HTTP01_DIR", ~c"#{Path.join(dir, "http01")}"},
      {~c"HOME", ~c"#{Path.join(dir, "home")}"},
      {~c"RUST_LOG", ~c"info"}
    ]

    # Outer bound: `timeout` kills the gateway even if this BEAM dies first.
    argv = ["-k", "5", System.get_env("R1_GATEWAY_LIMIT_S") || "300"] ++ ctx.prefix ++ [ctx.bin]

    port =
      Port.open({:spawn_executable, System.find_executable("timeout")}, [
        :binary,
        :exit_status,
        :stderr_to_stdout,
        args: argv,
        env: env
      ])

    {:os_pid, pid} = Port.info(port, :os_pid)
    gw = %{port: port, pid: pid, log: log, buf: ""}
    gw = await_ready(gw, System.monotonic_time(:millisecond) + @ready_ms)
    on_exit(fn -> stop_gateway(gw) end)
    assert_identity!(gw)
    gw
  end

  # Positive control for the gateway credentials: `timeout` execs `setpriv`, which execs the
  # gateway, so the only child of the Port's process is the gateway itself.
  defp assert_identity!(gw) do
    case System.get_env("R3_GW_UID") do
      nil ->
        :ok

      want ->
        [child] = File.read!("/proc/#{gw.pid}/task/#{gw.pid}/children") |> String.split()
        status = File.read!("/proc/#{child}/status")
        assert File.read_link!("/proc/#{child}/exe") |> Path.basename() == "mjolnir-gateway"
        [_, r, e, _, _] = Regex.run(~r/^Uid:\s+(\d+)\s+(\d+)\s+(\d+)\s+(\d+)/m, status)
        assert {r, e} == {want, want}, "gateway runs as uid #{r}/#{e}, wanted #{want}"
        # \s would consume the newline and capture the next field (NStgid) when Groups is empty.
        assert Regex.run(~r/^Groups:[^\S\n]*([^\n]*)$/m, status) |> List.last() |> String.trim() ==
                 ""
    end
  end

  defp await_ready(gw, deadline) do
    left = deadline - System.monotonic_time(:millisecond)
    if left <= 0, do: flunk("gateway not ready within #{@ready_ms} ms:\n#{gw.buf}")

    receive do
      {p, {:data, d}} when p == gw.port ->
        gw = %{gw | buf: gw.buf <> d}
        File.write!(gw.log, d, [:append])
        if gw.buf =~ "Gateway ready", do: gw, else: await_ready(gw, deadline)

      {p, {:exit_status, s}} when p == gw.port ->
        flunk("gateway exited #{s} before ready:\n#{gw.buf}")
    after
      left -> flunk("gateway not ready within #{@ready_ms} ms:\n#{gw.buf}")
    end
  end

  defp stop_gateway(gw) do
    System.cmd("kill", ["-TERM", "#{gw.pid}"], stderr_to_stdout: true)
    drain(gw, System.monotonic_time(:millisecond) + @stop_ms)
  end

  defp drain(gw, deadline) do
    left = max(deadline - System.monotonic_time(:millisecond), 0)

    receive do
      {p, {:data, d}} when p == gw.port ->
        File.write!(gw.log, d, [:append])
        drain(gw, deadline)

      {p, {:exit_status, _}} when p == gw.port ->
        :ok
    after
      left ->
        System.cmd("kill", ["-KILL", "#{gw.pid}"], stderr_to_stdout: true)
        :ok
    end
  end

  # ── clients ────────────────────────────────────────────────────────────────────────────────

  # Verified TLS: the private CA is the only trust anchor and SNI is the call host.
  defp tls!(ctx, sni \\ @host) do
    opts = [
      :binary,
      active: false,
      packet: :raw,
      verify: :verify_peer,
      cacertfile: ~c"#{ctx.ca}",
      server_name_indication: ~c"#{sni}",
      customize_hostname_check: [match_fun: :public_key.pkix_verify_hostname_match_fun(:https)]
    ]

    {:ok, s} = :ssl.connect(~c"127.0.0.1", ctx.tls, opts, 5000)
    {:ssl, s}
  end

  # The gateway's SNI refusal cases cannot be reached with a verifying client whose SNI must match
  # the certificate, so these two use verify_none: they test the gateway's refusal, not trust.
  defp tls_unverified!(ctx, sni) do
    opts =
      [:binary, active: false, packet: :raw, verify: :verify_none] ++
        if(sni == :none,
          do: [server_name_indication: :disable],
          else: [server_name_indication: ~c"#{sni}"]
        )

    {:ok, s} = :ssl.connect(~c"127.0.0.1", ctx.tls, opts, 5000)
    {:ssl, s}
  end

  defp plain!(ctx) do
    {:ok, s} =
      :gen_tcp.connect(~c"127.0.0.1", ctx.plain, [:binary, active: false, packet: :raw], 5000)

    {:gen_tcp, s}
  end

  defp unix!(path) do
    {:ok, s} = :gen_tcp.connect({:local, path}, 0, [:binary, active: false, packet: :raw], 2000)
    {:gen_tcp, s}
  end

  # A recording unix listener: counts accepts; answers each with a fixed 200 and closes.
  defp recorder!(path) do
    File.mkdir_p!(Path.dirname(path))
    File.chmod!(Path.dirname(path), 0o755)
    {:ok, l} = :gen_tcp.listen(0, [:binary, ifaddr: {:local, path}, active: false, packet: :raw])
    File.chmod!(path, 0o666)
    me = self()

    pid =
      spawn_link(fn ->
        Stream.repeatedly(fn -> :gen_tcp.accept(l) end)
        |> Enum.reduce_while(0, fn
          {:ok, a}, n ->
            bytes =
              case :gen_tcp.recv(a, 0, 2000) do
                {:ok, b} -> b
                _ -> ""
              end

            send(me, {:recorded, n + 1, bytes})

            :gen_tcp.send(
              a,
              "HTTP/1.1 200 OK\r\ncontent-length: 8\r\nconnection: close\r\n\r\nrecorded"
            )

            :gen_tcp.close(a)
            {:cont, n + 1}

          _, n ->
            {:halt, n}
        end)
      end)

    on_exit(fn -> :gen_tcp.close(l) end)
    pid
  end

  defp no_dial!(why),
    do: refute_receive({:recorded, _, _}, 500, "gateway dialed the backend: #{why}")

  defp ingress!(ctx) do
    dir = Path.join(ctx.case_dir, "ing")

    cfg = %Config{
      path: Path.join(dir, "c.sock"),
      dir: dir,
      owner: ctx.uid,
      group: ctx.sgid,
      host: @host,
      port: ctx.tls
    }

    start_supervised!({CallIngress, cfg})
    cfg
  end

  # ── Phase A: refusal paths never dial (recorder backend) ──────────────────────────────────

  test "A: plain listener, TLS SNI mismatch and missing SNI never dial; a matching TLS request does",
       ctx do
    sock = Path.join([ctx.case_dir, "rec", "r.sock"])
    recorder!(sock)
    gateway!(ctx, sock)

    # plain listener, even with a pipelined second request
    c = plain!(ctx)
    data = req("GET", "/call", ctx.authority) <> req("GET", "/call", ctx.authority)
    assert [r] = exchange(c, data, ["GET"])
    assert r.status == 404 and r.body == "not found" and header(r, "connection") == "close"
    assert header(r, "location") == nil
    assert closed?(c)
    no_dial!("plain listener")

    # SNI names another host than the request
    c = tls_unverified!(ctx, "other.example.test")

    assert [%{status: 421}] =
             exchange(c, req("GET", "/call", ctx.authority), ["GET"]) |> Enum.take(1)

    no_dial!("SNI mismatch")

    # no SNI at all
    c = tls_unverified!(ctx, :none)

    assert [%{status: 421}] =
             exchange(c, req("GET", "/call", ctx.authority), ["GET"]) |> Enum.take(1)

    no_dial!("missing SNI")

    # positive control: the recorder does observe a dial, carrying the client's request bytes
    c = tls!(ctx)

    assert [%{status: 200, body: "recorded"}] =
             exchange(c, req("GET", "/call", ctx.authority), ["GET"]) |> Enum.take(1)

    assert_receive {:recorded, 1, bytes}, 2000
    assert bytes =~ "GET /call HTTP/1.1\r\n"
  end

  test "A: controller absent is the fixed 502 Bad Gateway, no fallback", ctx do
    sock = Path.join([ctx.case_dir, "absent", "x.sock"])
    File.mkdir_p!(Path.dirname(sock))
    gateway!(ctx, sock)
    c = tls!(ctx)
    assert [r | _] = exchange(c, req("GET", "/call", ctx.authority), ["GET"])
    assert r.status == 502 and r.body == "Bad Gateway"
    assert closed?(c)
  end

  # ── Phase B: real CallIngress behind the real gateway ──────────────────────────────────────

  test "B: keep-alive and pipelined four over ONE TLS connection; the plug decides every request",
       %{shell: shell} = ctx do
    cfg = ingress!(ctx)
    gateway!(ctx, cfg.path)

    four = [
      req("GET", "/call", ctx.authority),
      req("GET", "/api/vms", ctx.authority),
      req("GET", "/call", "api.example.test:#{ctx.tls}"),
      req("GET", "/call", ctx.authority, ["x-forwarded-proto: http"])
    ]

    c = tls!(ctx)
    resps = Enum.flat_map(four, &exchange(c, &1, ["GET"]))
    Enum.each(resps, &assert_safe/1)
    assert statuses(resps) == [200, 404, 404, 200]
    assert Enum.at(resps, 0).body == shell and Enum.at(resps, 3).body == shell
    assert denied?(Enum.at(resps, 1)) and denied?(Enum.at(resps, 2))

    c = tls!(ctx)
    piped = exchange(c, Enum.join(four), List.duplicate("GET", 4))
    assert statuses(piped) == [200, 404, 404, 200]
    assert Enum.map(piped, &no_date/1) == Enum.map(resps, &no_date/1)
  end

  test "B: exact authority: only Host with the public TLS port is served", ctx do
    cfg = ingress!(ctx)
    gateway!(ctx, cfg.path)
    c = tls!(ctx)

    resps =
      for h <- [ctx.authority, @host, "#{@host}:443", "#{@host}:#{ctx.plain}", ctx.authority],
          do: hd(exchange(c, req("GET", "/call", h), ["GET"]))

    assert statuses(resps) == [200, 404, 404, 404, 200]
    assert Enum.all?(Enum.slice(resps, 1, 3), &denied?/1)
  end

  test "B: body-bearing and upgrade requests close without draining; a pipelined API request is not dispatched",
       ctx do
    cfg = ingress!(ctx)
    gateway!(ctx, cfg.path)

    # Same cases and assertions as the accepted Unix-socket suite (call_ingress_test.exs).
    for extra <- [
          ["content-length: 1000000"],
          ["transfer-encoding: chunked"],
          ["expect: 100-continue", "content-length: 0"],
          ["connection: upgrade", "upgrade: websocket"],
          [
            "connection: Upgrade, HTTP2-Settings",
            "upgrade: h2c",
            "http2-settings: AAMAAABkAAQAAP__"
          ]
        ] do
      c = tls!(ctx)
      t0 = System.monotonic_time(:millisecond)
      data = req("GET", "/call", ctx.authority, extra) <> req("GET", "/api/vms", ctx.authority)
      assert [r] = exchange(c, data, ["GET"])
      assert denied?(r), inspect({extra, r})
      assert header(r, "connection") == "close"
      refute r.status == 100
      assert closed?(c), "pipelined request answered or connection held after #{inspect(extra)}"
      # A drain would wait for 1 MB that never comes; this must not.
      assert System.monotonic_time(:millisecond) - t0 < 4000
    end

    # other methods (zero-length body) are the fixed deny and the connection carries on
    c = tls!(ctx)

    resps =
      exchange(
        c,
        req("POST", "/call", ctx.authority, ["content-length: 0"]) <>
          req("GET", "/call", ctx.authority),
        ["GET", "GET"]
      )

    assert statuses(resps) == [404, 200]
  end

  test "B: parity — the gateway path returns the same response as a direct unix connection",
       ctx do
    cfg = ingress!(ctx)
    gateway!(ctx, cfg.path)
    [via] = exchange(tls!(ctx), req("GET", "/call", ctx.authority), ["GET"])
    [direct] = exchange(unix!(cfg.path), req("GET", "/call", ctx.authority), ["GET"])
    assert {via.status, no_date(via), via.body} == {direct.status, no_date(direct), direct.body}
  end

  # ── R1 hold: the same stack, kept up for a browser (compiled only when R1_HOLD_DIR is set) ──

  if System.get_env("R1_HOLD_DIR") do
    @tag :gateway_hold
    # Outlasts any R1_HOLD_MS the runner sets (4200 s now), so the hold's own deadline decides.
    @tag timeout: 5_400_000
    test "R1 hold: real gateway TLS → CallIngress stays up until the stop file",
         %{shell: shell} = ctx do
      hold = env!("R1_HOLD_DIR")
      limit = String.to_integer(System.get_env("R1_HOLD_MS") || "1800000")
      cfg = ingress!(ctx)
      gateway!(ctx, cfg.path)

      # Positive control before any browser: a verified client gets the staged shell.
      assert [r] = exchange(tls!(ctx), req("GET", "/call", ctx.authority), ["GET"])
      assert r.status == 200 and r.body == shell

      File.write!(Path.join(hold, "ready"), "https://#{ctx.authority}\n")
      stop = Path.join(hold, "stop")
      deadline = System.monotonic_time(:millisecond) + limit

      wait = fn wait ->
        cond do
          File.exists?(stop) ->
            :ok

          System.monotonic_time(:millisecond) >= deadline ->
            flunk("R1 hold: no stop file in #{limit} ms")

          true ->
            Process.sleep(250) && wait.(wait)
        end
      end

      wait.(wait)

      # The stack still answers after the browser run.
      assert [r] = exchange(tls!(ctx), req("GET", "/call", ctx.authority), ["GET"])
      assert r.status == 200 and r.body == shell
    end
  end
end
