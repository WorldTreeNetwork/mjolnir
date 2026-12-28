defmodule Mjolnir.CallPageWireParityTest do
  # C3 server/build review R6: the built-asset acceptance server (clients/call-crypto/page/
  # serve-built.mjs) and the controller (Mjolnir.API.CallOriginPlug, direct mode, on a REAL Bandit)
  # serve the same page directory. Identical raw requests go to both over TCP; status, every header
  # except per-connection framing (date, connection, keep-alive) and the wire body must be equal —
  # shell, assets, HEAD (adapter body suppression), the empty-query rule, every refusal (the shared
  # deny policy) and upgrades. Runs wherever `node` exists (test_helper `needs_node`).
  use ExUnit.Case, async: false

  alias Mjolnir.CallPage
  alias Mjolnir.CallPageFixture, as: Fixture

  @moduletag :needs_node
  @origin "http://localhost:4199"
  @authority "localhost:4199"
  @relays "https://relay-a.example.test:443 https://relay-b.example.test:4443"
  @serve Path.expand("../../clients/call-crypto/page/serve-built.mjs", __DIR__)

  defmodule Edge do
    @moduledoc false
    def init(o), do: o

    def call(conn, _),
      do:
        Mjolnir.API.CallOriginPlug.call(conn, [])
        |> then(&if(&1.halted, do: &1, else: Plug.Conn.send_resp(&1, 418, "fell through")))
  end

  setup do
    base = Path.join(System.tmp_dir!(), "mjwp-#{System.unique_integer([:positive])}")
    page = Path.join(base, "page")
    Fixture.write!(page)
    keys = [:call_page_dir, :call_relays, :call_origin, :call_ingress_peers]
    saved = Map.new(keys, &{&1, Application.get_env(:mjolnir, &1)})
    Application.put_env(:mjolnir, :call_page_dir, page)
    Application.put_env(:mjolnir, :call_relays, @relays)
    Application.put_env(:mjolnir, :call_origin, @origin)
    Application.delete_env(:mjolnir, :call_ingress_peers)
    CallPage.forget(page)

    {:ok, bandit} =
      Bandit.start_link(plug: Edge, ip: :loopback, port: 0, startup_log: false)

    {:ok, {_, bport}} = ThousandIsland.listener_info(bandit)
    nport = node_server(page)

    on_exit(fn ->
      CallPage.forget(page)
      File.rm_rf(base)

      Enum.each(saved, fn {k, v} ->
        if v == nil,
          do: Application.delete_env(:mjolnir, k),
          else: Application.put_env(:mjolnir, k, v)
      end)
    end)

    {:ok, bandit: bport, node: nport}
  end

  defp node_server(page) do
    {:ok, l} = :gen_tcp.listen(0, ip: {127, 0, 0, 1})
    {:ok, port} = :inet.port(l)
    :gen_tcp.close(l)

    args = [@serve, page, "--port", "#{port}", "--relays", @relays, "--origin", @origin]

    p =
      Port.open({:spawn_executable, System.find_executable("node")}, [
        :binary,
        :exit_status,
        :stderr_to_stdout,
        args: args
      ])

    {:os_pid, os} = Port.info(p, :os_pid)
    on_exit(fn -> System.cmd("kill", ["#{os}"]) end)

    case await_listen(p, "", System.monotonic_time(:millisecond) + 5_000) do
      :ok ->
        :ok

      {:error, reason, output} ->
        flunk("#{reason}: #{output}")
    end

    port
  end

  defp await_listen(port, acc, deadline) do
    remaining = max(deadline - System.monotonic_time(:millisecond), 0)

    receive do
      {^port, {:data, chunk}} ->
        acc = acc <> chunk
        if acc =~ "listening", do: :ok, else: await_listen(port, acc, deadline)

      {^port, {:exit_status, status}} ->
        {:error, "serve-built exited #{status}", acc}
    after
      remaining -> {:error, "serve-built did not start", acc}
    end
  end

  # One raw request on a fresh connection; read until the declared body length (HEAD: none).
  defp wire(port, data, head?) do
    {:ok, s} = :gen_tcp.connect({127, 0, 0, 1}, port, [:binary, active: false], 1000)
    :ok = :gen_tcp.send(s, data)
    resp = read(s, "", head?)
    :gen_tcp.close(s)
    resp
  end

  defp read(s, buf, head?) do
    with [h, rest] <- :binary.split(buf, "\r\n\r\n"),
         {status, headers} <- parse_head(h),
         len = if(head?, do: 0, else: String.to_integer(Map.get(headers, "content-length", "0"))),
         true <- byte_size(rest) >= len do
      # Anything past the declared length would be a body the adapter failed to suppress.
      extra =
        case :gen_tcp.recv(s, 0, 150) do
          {:ok, more} -> more
          _ -> ""
        end

      %{status: status, headers: headers, body: rest <> extra}
    else
      _ ->
        case :gen_tcp.recv(s, 0, 2000) do
          {:ok, more} -> read(s, buf <> more, head?)
          {:error, e} -> %{status: {:closed, e}, headers: %{}, body: buf}
        end
    end
  end

  defp parse_head(h) do
    [line | lines] = String.split(h, "\r\n")
    [_, code | _] = String.split(line, " ")

    {String.to_integer(code),
     Map.new(lines, fn l ->
       [k, v] = String.split(l, ":", parts: 2)
       {String.downcase(k), String.trim(v)}
     end)}
  end

  @framing ~w(date connection keep-alive)
  defp comparable(r), do: %{r | headers: Map.drop(r.headers, @framing)}

  defp req(method, target, host \\ @authority, extra \\ ""),
    do: "#{method} #{target} HTTP/1.1\r\nhost: #{host}\r\n#{extra}\r\n"

  test "shell, assets, HEAD, empty query, refusals and upgrades are wire-identical", ctx do
    b = Fixture.build()

    cases = [
      {"shell", req("GET", "/call"), false},
      {"shell alias /call/", req("GET", "/call/"), false},
      {"HEAD shell", req("HEAD", "/call"), true},
      {"asset", req("GET", "/call/assets/#{b}/boot.js"), false},
      {"HEAD asset", req("HEAD", "/call/assets/#{b}/boot.js"), true},
      {"second asset", req("GET", "/call/assets/#{b}/capture-worklet.js"), false},
      {"empty query collapses", req("GET", "/call?"), false},
      {"fragment dropped", req("GET", "/call#frag"), false},
      {"absolute form agreeing with Host", req("GET", "http://localhost:4199/call"), false},
      {"query denied", req("GET", "/call?x=1"), false},
      {"unknown path", req("GET", "/api/vms"), false},
      {"unmanifested asset", req("GET", "/call/assets/#{b}/missing.js"), false},
      {"other build", req("GET", "/call/assets/ffffffffffffffff/boot.js"), false},
      {"encoded path", req("GET", "/%63all"), false},
      {"POST", req("POST", "/call", @authority, "content-length: 0\r\n"), false},
      {"OPTIONS", req("OPTIONS", "/call"), false},
      {"HEAD of a refusal", req("HEAD", "/api/vms"), true},
      {"wrong host", req("GET", "/call", "evil.example:4199"), false},
      {"wrong port", req("GET", "/call", "localhost:4200"), false},
      {"absolute form naming another host", req("GET", "http://evil.example:4199/call"), false},
      {"upgrade",
       req("GET", "/call", @authority, "connection: Upgrade\r\nupgrade: websocket\r\n"), false},
      {"HEAD upgrade",
       req("HEAD", "/call", @authority, "connection: Upgrade\r\nupgrade: websocket\r\n"), true},
      {"upgrade header alone", req("GET", "/call", @authority, "upgrade: websocket\r\n"), false}
    ]

    for {label, data, head?} <- cases do
      bandit = wire(ctx.bandit, data, head?)
      node = wire(ctx.node, data, head?)
      assert is_integer(bandit.status), "#{label}: bandit #{inspect(bandit)}"

      {cb, cn} = {comparable(bandit), comparable(node)}

      hdiff =
        for k <- Enum.uniq(Map.keys(cb.headers) ++ Map.keys(cn.headers)),
            cb.headers[k] != cn.headers[k],
            do: {k, cb.headers[k], cn.headers[k]}

      assert {cb.status, cb.body, hdiff} == {cn.status, cn.body, []},
             "#{label}: {header, bandit, node} #{inspect(hdiff)}"

      if bandit.status == 404 do
        for {k, v} <- Mjolnir.API.CallOriginPlug.deny_headers(),
            do: assert(bandit.headers[k] == v, "#{label}: #{k}")

        assert bandit.headers["content-type"] == "text/plain; charset=utf-8"
      end

      if head?,
        do: assert(bandit.body == "" and node.body == "", "#{label}: HEAD body on the wire")
    end
  end
end
