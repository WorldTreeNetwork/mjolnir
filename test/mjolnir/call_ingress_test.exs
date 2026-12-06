defmodule Mjolnir.CallIngressTest do
  # add-call-e2ee C3 P1 controller half (advise d29b586e): a REAL Bandit on a temporary protected
  # Unix socket with the production terminal plug, driven by a raw socket client. Temp paths only;
  # never a production/run path. Mutates app env (call page dir); not async.
  use ExUnit.Case, async: false
  import Bitwise

  alias Mjolnir.CallIngress
  alias Mjolnir.CallIngress.Config
  alias Mjolnir.CallPage
  alias Mjolnir.CallPageFixture, as: Fixture

  @host "call.example.test"
  @relays "https://relay-a.example.test:443"

  setup do
    base = Path.join(realpath(System.tmp_dir!()), "mjci-#{System.unique_integer([:positive])}")
    File.mkdir!(base)
    File.chmod!(base, 0o700)
    page = Path.join(base, "page")
    shell = Fixture.write!(page)

    saved = Map.new([:call_page_dir, :call_relays], &{&1, Application.get_env(:mjolnir, &1)})
    Application.put_env(:mjolnir, :call_page_dir, page)
    Application.put_env(:mjolnir, :call_relays, @relays)
    CallPage.forget(page)

    on_exit(fn ->
      CallPage.forget(page)
      File.rm_rf(base)

      Enum.each(saved, fn {k, v} ->
        if v == nil,
          do: Application.delete_env(:mjolnir, k),
          else: Application.put_env(:mjolnir, k, v)
      end)
    end)

    st = File.stat!(base)
    dir = Path.join(base, "d")
    path = Path.join(dir, "c.sock")
    cfg = %Config{path: path, dir: dir, owner: st.uid, group: st.gid, host: @host, port: 443}
    rendered = String.replace(shell, "__MJOLNIR_CALL_RELAYS__", @relays)
    {:ok, base: base, cfg: cfg, shell: rendered}
  end

  # ── helpers ─────────────────────────────────────────────────────────────────────────────

  # macOS TMPDIR lives under the /var -> /private/var symlink; custody refuses symlink ancestors.
  defp realpath(p) do
    p
    |> Path.split()
    |> Enum.reduce("/", fn
      "/", acc ->
        acc

      part, acc ->
        next = Path.join(acc, part)

        case File.read_link(next) do
          {:ok, target} -> realpath(Path.expand(target, acc))
          _ -> next
        end
    end)
  end

  defp start(cfg), do: start_supervised({CallIngress, cfg})
  defp start!(cfg), do: start_supervised!({CallIngress, cfg})

  defp open(path) do
    {:ok, s} = :gen_tcp.connect({:local, path}, 0, [:binary, active: false, packet: :raw], 1000)
    s
  end

  defp req(method, target, host, extra \\ []) do
    hosts = if host == nil, do: [], else: List.wrap(host) |> Enum.map(&"host: #{&1}\r\n")
    "#{method} #{target} HTTP/1.1\r\n#{hosts}#{Enum.map(extra, &"#{&1}\r\n")}\r\n"
  end

  # Send `data`, then read one response per method in `methods` (HEAD has no body).
  defp exchange(s, data, methods) do
    :ok = :gen_tcp.send(s, data)
    read(s, methods)
  end

  defp read(s, methods), do: read(s, methods, Process.delete({:wire_tail, s}) || "", [])

  defp read(s, [], buf, acc) do
    Process.put({:wire_tail, s}, buf)
    Enum.reverse(acc)
  end

  defp read(s, [m | ms] = all, buf, acc) do
    case parse(buf, m) do
      {:ok, resp, rest} ->
        assert_safe(resp)
        read(s, ms, rest, [resp | acc])

      :more ->
        case :gen_tcp.recv(s, 0, 2000) do
          {:ok, more} ->
            read(s, all, buf <> more, acc)

          {:error, :closed} ->
            Process.put({:wire_closed, s}, true)
            Process.put({:wire_tail, s}, buf)
            Enum.reverse([:closed | acc])

          {:error, :timeout} ->
            flunk("wire reader timed out; the socket did not close")

          {:error, reason} ->
            flunk("wire reader failed: #{inspect(reason)}")
        end
    end
  end

  defp parse(buf, method) do
    with [head, rest] <- :binary.split(buf, "\r\n\r\n") do
      [status_line | lines] = String.split(head, "\r\n")
      # Bandit's own parser errors answer as HTTP/1.0 400 (advise §4 parser-level exception).
      [<<"HTTP/1.", _>>, code | _] = String.split(status_line, " ")

      headers =
        Enum.map(lines, fn l ->
          [k, v] = String.split(l, ":", parts: 2)
          {String.downcase(k), String.trim(v)}
        end)

      len =
        if method == "HEAD",
          do: 0,
          else:
            String.to_integer(List.keyfind(headers, "content-length", 0, {nil, "0"}) |> elem(1))

      if byte_size(rest) >= len do
        <<body::binary-size(len), tail::binary>> = rest

        {:ok, %{status: String.to_integer(code), headers: headers, body: body, method: method},
         tail}
      else
        :more
      end
    else
      _ -> :more
    end
  end

  # No response on this listener ever sets a cookie, redirects or challenges.
  defp assert_safe(%{headers: h}) do
    for k <- ["set-cookie", "location", "www-authenticate"], do: refute(List.keymember?(h, k, 0))
  end

  defp header(resp, k), do: resp.headers |> List.keyfind(k, 0, {k, nil}) |> elem(1)

  defp denied?(%{status: 404, body: "not found"} = r) do
    Enum.all?(Mjolnir.API.CallOriginPlug.deny_headers(), fn {k, v} -> header(r, k) == v end)
  end

  defp denied?(_), do: false

  defp closed?(s) do
    # A close cannot erase data already consumed from the socket but not parsed.
    (Process.get({:wire_tail, s}) || "") == "" and
      (Process.get({:wire_closed, s}, false) or
         case :gen_tcp.recv(s, 0, 2000) do
           {:error, :closed} ->
             Process.put({:wire_closed, s}, true)
             true

           _ ->
             false
         end)
  end

  defp statuses(resps),
    do:
      Enum.map(resps, fn
        %{status: c} -> c
        :closed -> :closed
      end)

  # The four keep-alive requests of advise §Evidence 1, expected 200/404/404/200.
  defp four do
    [
      req("GET", "/call", @host),
      req("GET", "/api/vms", @host),
      req("GET", "/call", "api.example.test"),
      req("GET", "/call", @host, ["x-forwarded-proto: http"])
    ]
  end

  # ── terminal plug over a real Unix-socket Bandit ───────────────────────────────────────

  test "keep-alive: shell 200, call-host /api/vms 404, wrong host 404, spoofed proto 200 — in order",
       %{cfg: cfg, shell: shell} do
    start!(cfg)
    s = open(cfg.path)
    resps = Enum.flat_map(four(), &exchange(s, &1, ["GET"]))
    assert statuses(resps) == [200, 404, 404, 200]
    [ok, api, wrong, spoof] = resps
    assert ok.body == shell
    assert header(ok, "content-type") == "text/html; charset=utf-8"
    assert header(ok, "cache-control") == "no-store"
    assert header(ok, "content-security-policy") =~ "connect-src #{@relays}"
    assert denied?(api) and denied?(wrong)
    assert spoof.body == shell
  end

  test "the same four requests pipelined in ONE write answer in order", %{cfg: cfg} do
    start!(cfg)
    s = open(cfg.path)
    resps = exchange(s, Enum.join(four()), List.duplicate("GET", 4))
    assert statuses(resps) == [200, 404, 404, 200]
    assert denied?(Enum.at(resps, 1)) and denied?(Enum.at(resps, 2))
  end

  test "split headers across writes, then a pipelined pair split mid-request", %{cfg: cfg} do
    start!(cfg)
    s = open(cfg.path)
    :ok = :gen_tcp.send(s, "GET /call HTTP/1.1\r\nho")
    Process.sleep(50)
    assert [%{status: 200}] = exchange(s, "st: #{@host}\r\n\r\n", ["GET"])

    [a, b] = [req("GET", "/call", @host), req("GET", "/api/health", @host)]
    whole = a <> b
    {x, y} = String.split_at(whole, byte_size(a) + 9)
    :ok = :gen_tcp.send(s, x)
    Process.sleep(50)
    assert statuses(exchange(s, y, ["GET", "GET"])) == [200, 404]
  end

  test "HEAD: shell headers and length with no body; the connection stays framed",
       %{cfg: cfg, shell: shell} do
    start!(cfg)
    s = open(cfg.path)

    [head, get] =
      exchange(s, req("HEAD", "/call/", @host) <> req("GET", "/call", @host), ["HEAD", "GET"])

    assert head.status == 200 and head.body == ""
    assert header(head, "content-length") == Integer.to_string(byte_size(shell))
    assert get.status == 200 and get.body == shell
  end

  test "a manifested asset is served with its type; unlisted names and other builds are denied",
       %{cfg: cfg} do
    start!(cfg)
    s = open(cfg.path)
    b = Fixture.build()

    resps =
      exchange(
        s,
        req("GET", "/call/assets/#{b}/boot.js", @host) <>
          req("GET", "/call/assets/#{b}/missing.js", @host) <>
          req("GET", "/call/assets/ffffffffffffffff/boot.js", @host) <>
          req("HEAD", "/call/assets/#{b}/boot.js", @host),
        ["GET", "GET", "GET", "HEAD"]
      )

    [asset, missing, other, head] = resps
    assert asset.status == 200 and asset.body == Fixture.boot()
    assert header(asset, "content-type") == "text/javascript; charset=utf-8"
    assert header(asset, "cache-control") == "public, max-age=31536000, immutable"
    assert denied?(missing) and denied?(other)
    assert head.status == 200 and head.body == ""
  end

  test "authority, default 443: bare host or :443 only; never the Unix port 0 or plain 80",
       %{cfg: cfg} do
    start!(cfg)

    for {host, code} <- [
          {@host, 200},
          {"#{@host}:443", 200},
          {"#{@host}:8443", 404},
          {"#{@host}:80", 404},
          {"#{@host}:0", 404},
          {"#{@host}:0443", 404},
          {"#{@host}:65536", 404},
          {"#{@host}.", 404},
          {"api.example.test", 404},
          {"x.#{@host}", 404}
        ] do
      s = open(cfg.path)
      assert [r] = exchange(s, req("GET", "/call", host), ["GET"]), host

      # Refused authorities: the plug's fixed deny, or Bandit's parser 400 for zero/overflow ports.
      if code == 200,
        do: assert(r.status == 200, host),
        else: assert(denied?(r) or r.status == 400, host)

      # The same authority as a LATER request on an established connection.
      s = open(cfg.path)

      [first, later] =
        exchange(s, req("GET", "/call", @host) <> req("GET", "/call", host), ["GET", "GET"])

      assert first.status == 200

      if code == 200,
        do: assert(later.status == 200, "later #{host}"),
        else: assert(denied?(later) or later.status == 400, "later #{host}")
    end
  end

  test "authority, nondefault origin port: only Host with that exact port", %{cfg: cfg} do
    start!(%{cfg | port: 8443})

    for {host, code} <- [{"#{@host}:8443", 200}, {@host, 404}, {"#{@host}:443", 404}] do
      s = open(cfg.path)
      assert [%{status: ^code}] = exchange(s, req("GET", "/call", host), ["GET"]), host
    end
  end

  test "absolute-form targets cannot override authority by host or by port", %{cfg: cfg} do
    start!(cfg)

    for target <- [
          "http://api.example.test/call",
          "http://#{@host}:443/call",
          "http://#{@host}:8443/call",
          "https://#{@host}:9000/call"
        ] do
      s = open(cfg.path)
      assert [r] = exchange(s, req("GET", target, @host), ["GET"]), target
      assert denied?(r) or r.status == 400, target
    end
  end

  test "duplicate, missing or malformed Host never serves bytes", %{cfg: cfg} do
    start!(cfg)

    for data <- [
          req("GET", "/call", [@host, @host]),
          req("GET", "/call", [@host, "api.example.test"]),
          req("GET", "/call", nil),
          req("GET", "/call", "call example"),
          req("GET", "/call", "user@#{@host}")
        ] do
      s = open(cfg.path)

      case exchange(s, data, ["GET"]) do
        [%{status: code}] -> assert code in [400, 404], data
        [:closed] -> :ok
      end
    end
  end

  test "forwarded headers have no authority on first or later requests", %{cfg: cfg} do
    start!(cfg)
    s = open(cfg.path)

    hostile = [
      "forwarded: for=1.2.3.4;proto=http;host=api.example.test",
      "x-forwarded-host: api.example.test",
      "x-forwarded-port: 80",
      "x-forwarded-proto: http"
    ]

    resps =
      exchange(
        s,
        req("GET", "/call", @host, hostile) <>
          req("GET", "/call", "api.example.test", [
            "x-forwarded-host: #{@host}",
            "x-forwarded-proto: https"
          ]) <>
          req("GET", "/call", @host, hostile),
        ["GET", "GET", "GET"]
      )

    assert statuses(resps) == [200, 404, 200]
  end

  test "only GET/HEAD of the shell and assets: other methods, queries and paths are the fixed deny",
       %{cfg: cfg} do
    start!(cfg)
    s = open(cfg.path)

    reqs = [
      req("POST", "/call", @host, ["content-length: 0"]),
      req("OPTIONS", "/call", @host),
      req("DELETE", "/call", @host),
      req("GET", "/call?x=1", @host),
      req("GET", "/call/x", @host),
      req("GET", "/", @host),
      req("GET", "/api/auth/login", @host),
      req("GET", "/call", @host, ["content-length: 0"])
    ]

    resps = exchange(s, Enum.join(reqs), List.duplicate("GET", length(reqs)))
    assert statuses(resps) == List.duplicate(404, 7) ++ [200]
    assert Enum.all?(Enum.take(resps, 7), &denied?/1)
  end

  # Body-bearing / upgrade requests: fixed 404 + Connection: close, NO body drain, and the
  # trailing pipelined request is never dispatched.
  for {name, extra} <- [
        {"nonzero content-length", ["content-length: 1000000"]},
        {"transfer-encoding", ["transfer-encoding: chunked"]},
        {"expect", ["expect: 100-continue", "content-length: 0"]},
        {"upgrade", ["connection: upgrade", "upgrade: websocket"]},
        {"h2c upgrade",
         [
           "connection: Upgrade, HTTP2-Settings",
           "upgrade: h2c",
           "http2-settings: AAMAAABkAAQAAP__"
         ]}
      ] do
    test "#{name}: 404 + connection: close without draining; appended API request not dispatched",
         %{cfg: cfg} do
      start!(cfg)
      s = open(cfg.path)
      t0 = System.monotonic_time(:millisecond)
      data = req("GET", "/call", @host, unquote(extra)) <> req("GET", "/api/vms", @host)
      assert [r] = exchange(s, data, ["GET"])
      assert denied?(r)
      assert header(r, "connection") == "close"
      refute r.status == 100
      assert closed?(s)
      # A drain would wait for 1 MB that never comes (bounded by read_timeout); this does not.
      assert System.monotonic_time(:millisecond) - t0 < 4000
    end
  end

  test "CONNECT and an HTTP/2 preface get no page and no API response", %{cfg: cfg} do
    start!(cfg)

    for data <- [
          "CONNECT #{@host}:443 HTTP/1.1\r\nhost: #{@host}:443\r\n\r\n",
          "PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n"
        ] do
      s = open(cfg.path)
      :ok = :gen_tcp.send(s, data)

      case :gen_tcp.recv(s, 0, 2000) do
        {:ok, bytes} -> assert bytes =~ ~r/\AHTTP\/1\.1 (400|404) /, inspect(bytes)
        {:error, _} -> :ok
      end
    end
  end

  test "a missing or invalid page artifact is the fixed deny, never a fallback", %{
    cfg: cfg,
    base: base
  } do
    start!(cfg)
    Application.put_env(:mjolnir, :call_page_dir, Path.join(base, "absent"))
    s = open(cfg.path)
    assert [r] = exchange(s, req("GET", "/call", @host), ["GET"])
    assert denied?(r)
  end

  # ── finite target-normalization amendment (advise d7482373 on amendment 3dd152c3) ──────────
  #
  # The authority is the single parser-delivered Host field (Bandit lowercases header names and
  # trims field whitespace; CallPage lowercases the DNS name) resolved against the configured
  # public origin, default 443; AND the adapter's hostname (case-insensitive) and numeric port
  # must agree with that Host using the parser default 80. The raw request-target is NOT matched
  # byte for byte: Bandit has already dropped the fragment, collapsed an empty query, and read
  # the target port numerically (empty = absent, leading zeros skipped). Every case below runs
  # FIRST on a fresh connection, LATER on a keep-alive connection after a served shell, and
  # PIPELINED between two shell requests in one write.

  defp good(443), do: req("GET", "/call", @host)
  defp good(port), do: req("GET", "/call", "#{@host}:#{port}")

  defp three(path, port, data, method \\ "GET") do
    first_socket = open(path)
    first = exchange(first_socket, data, [method])
    assert_parser_closed(first_socket, first)
    s = open(path)
    later = exchange(s, good(port), ["GET"]) ++ exchange(s, data, [method])
    assert_parser_closed(s, later)
    piped_socket = open(path)
    piped = exchange(piped_socket, good(port) <> data <> good(port), ["GET", method, "GET"])
    assert_parser_closed(piped_socket, piped)
    %{first: first, later: later, piped: piped}
  end

  defp assert_parser_closed(socket, responses) do
    if Enum.any?(responses, &match?(%{status: 400}, &1)) do
      assert closed?(socket), "parser error must close with no residual bytes"
    end
  end

  # The surrounding shell GETs are always the served shell, whatever the case under test.
  defp warm?(%{status: 200, body: b}, shell), do: b == shell
  defp warm?(_, _), do: false

  defp no_date(r), do: Enum.reject(r.headers, &match?({"date", _}, &1))

  # 200: byte-identical body and every header (date aside) equal to the origin-form baseline.
  # 404: the fixed deny WITHOUT close, so the connection carries on. 400: Bandit's bounded parser
  # error, which closes, after every response buffered ahead of it was delivered whole.
  defp check(%{first: f, later: l, piped: p}, code, base, label, shell) do
    [rf] = f
    [g, rl] = l
    assert warm?(g, shell), "later warm-up #{label}"
    one(rf, code, base, "first #{label}")
    one(rl, code, base, "later #{label}")

    case {code, p} do
      {400, [g1, rp | rest]} ->
        assert warm?(g1, shell), "piped head #{label}"
        one(rp, 400, base, "piped #{label}")
        assert rest == [:closed], "piped tail dispatched after 400: #{label}"

      {_, [g1, rp, g2]} ->
        assert warm?(g1, shell), "piped head #{label}"
        one(rp, code, base, "piped #{label}")
        assert warm?(g2, shell), "piped tail #{label}"
    end
  end

  defp one(r, 200, base, label) do
    assert %{status: 200} = r, label
    assert r.body == if(r.method == "HEAD", do: "", else: base.body), label
    assert no_date(r) == no_date(base), label
  end

  defp one(r, 404, _base, label) do
    assert denied?(r), "#{label}: #{inspect(r)}"
    refute header(r, "connection") == "close", label
  end

  defp one(r, 400, _base, label), do: assert(%{status: 400} = r, "#{label}: #{inspect(r)}")

  # Exact core matrix of advise d7482373 (GET /call; absolute columns for BOTH http and https).
  @matrix [
    {443, "", [origin: 200, omitted: 200, p80: 200, p443: 404, p8443: 404]},
    {443, ":443", [origin: 200, omitted: 404, p80: 404, p443: 200, p8443: 404]},
    {443, ":8443", [origin: 404, omitted: 404, p80: 404, p443: 404, p8443: 404]},
    {8443, "", [origin: 404, omitted: 404, p80: 404, p443: 404, p8443: 404]},
    {8443, ":443", [origin: 404, omitted: 404, p80: 404, p443: 404, p8443: 404]},
    {8443, ":8443", [origin: 200, omitted: 404, p80: 404, p443: 404, p8443: 200]}
  ]
  @col %{omitted: "", p80: ":80", p443: ":443", p8443: ":8443"}

  for public <- [443, 8443] do
    test "amendment core matrix, public port #{public}: first, later and pipelined", %{
      cfg: cfg,
      shell: shell
    } do
      public = unquote(public)
      start!(%{cfg | port: public})
      [base] = exchange(open(cfg.path), good(public), ["GET"])
      assert base.status == 200

      for {^public, suffix, row} <- @matrix, {col, code} <- row do
        host = @host <> suffix

        targets =
          if col == :origin,
            do: ["/call"],
            else: for(sch <- ["http", "https"], do: "#{sch}://#{@host}#{@col[col]}/call")

        for t <- targets do
          check(three(cfg.path, public, req("GET", t, host)), code, base, "#{host} #{t}", shell)
        end
      end
    end
  end

  test "amendment limits: target normalization, Host parsing, no path canonicalizer", %{
    cfg: cfg,
    shell: shell
  } do
    start!(cfg)
    [base] = exchange(open(cfg.path), good(443), ["GET"])
    raw = fn target, lines -> "GET #{target} HTTP/1.1\r\n#{Enum.map(lines, &"#{&1}\r\n")}\r\n" end

    cases = [
      # 1. target port spelling is lost (Host keeps the canonical decimal grammar)
      {req("GET", "http://#{@host}:/call", @host), 200},
      {req("GET", "https://#{@host}:00080/call", @host), 200},
      {req("GET", "https://#{@host}:00443/call", "#{@host}:443"), 200},
      {req("GET", "/call", "#{@host}:"), 404},
      {req("GET", "/call", "#{@host}:0443"), 404},
      {req("GET", "http://#{@host}:4294967376/call", @host), 400},
      {req("GET", "http://#{@host}:-1/call", @host), 400},
      # 2. fragment stripped, empty query collapsed; a nonempty query survives and is denied
      {req("GET", "/call#ignored?x=1", @host), 200},
      {req("GET", "/call?", @host), 200},
      {req("GET", "http://#{@host}/call#ignored", @host), 200},
      {req("GET", "/call?x=1#ignored", @host), 404},
      {req("GET", "/call?x=1", @host), 404},
      # 3. case and header parsing: target hostname/scheme case, Host name case, OWS, value case
      {req("GET", "https://CALL.EXAMPLE.TEST/call", @host), 200},
      {req("GET", "HTTPS://#{@host}/call", @host), 200},
      {raw.("/call", ["HOST: #{@host}"]), 200},
      {raw.("/call", ["host: \t #{@host} \t"]), 200},
      {raw.("/call", ["host: CALL.Example.TEST"]), 200},
      # conflicting normalized hostname is denied even with a valid Host
      {req("GET", "http://evil.example.test/call", @host), 404},
      {req("GET", "http://x.#{@host}/call", @host), 404},
      {req("GET", "http://#{@host}.:80/call", @host), 404},
      # 4. no path canonicalizer; userinfo and other schemes are parser errors
      {req("GET", "/%63all", @host), 404},
      {req("GET", "/call/../call", @host), 404},
      {req("GET", "//call", @host), 404},
      {req("GET", "/api/vms", @host), 404},
      {req("GET", "ftp://#{@host}/call", @host), 400},
      {req("GET", "http://user@#{@host}/call", @host), 400}
    ]

    for {data, code} <- cases,
        do: check(three(cfg.path, 443, data), code, base, inspect(data), shell)
  end

  test "amendment: HTTP/1.0 keeps the single-Host rule", %{cfg: cfg, shell: shell} do
    start!(cfg)
    s = open(cfg.path)

    assert [%{status: 200, body: ^shell}] =
             exchange(s, "GET /call HTTP/1.0\r\nhost: #{@host}\r\n\r\n", ["GET"])

    s = open(cfg.path)
    assert [r] = exchange(s, "GET /call HTTP/1.0\r\n\r\n", ["GET"])
    assert denied?(r)
  end

  test "amendment: accepted aliases reach assets and HEAD with identical headers", %{
    cfg: cfg,
    shell: shell
  } do
    start!(cfg)
    b = Fixture.build()
    asset = "/call/assets/#{b}/boot.js"
    s = open(cfg.path)

    [shell_get, shell_head, asset_get, asset_head] =
      exchange(
        s,
        good(443) <>
          req("HEAD", "/call", @host) <>
          req("GET", asset, @host) <>
          req("HEAD", asset, @host),
        ["GET", "HEAD", "GET", "HEAD"]
      )

    assert no_date(shell_head) == no_date(shell_get)
    assert no_date(asset_head) == no_date(asset_get)

    for {path, get, head} <- [{"/call", shell_get, shell_head}, {asset, asset_get, asset_head}],
        alias_target <- [
          "http://#{@host}#{path}",
          "https://#{@host}:80#{path}",
          "http://#{@host}:#{path}",
          "https://#{@host}:00080#{path}",
          "HTTPS://CALL.EXAMPLE.TEST#{path}",
          "#{path}?",
          "#{path}#frag"
        ] do
      check(three(cfg.path, 443, req("GET", alias_target, @host)), 200, get, alias_target, shell)

      check(
        three(cfg.path, 443, req("HEAD", alias_target, @host), "HEAD"),
        200,
        head,
        "HEAD " <> alias_target,
        shell
      )
    end
  end

  test "amendment: raw Host failures never serve, first, later or pipelined", %{
    cfg: cfg,
    shell: shell
  } do
    start!(cfg)
    [base] = exchange(open(cfg.path), good(443), ["GET"])

    for {data, code} <- [
          {req("GET", "/call", [@host, @host]), 400},
          {req("GET", "/call", [@host, "api.example.test"]), 400},
          {req("GET", "/call", nil), 400},
          {req("GET", "/call", ""), 404},
          {req("GET", "/call", "call example"), 400},
          {req("GET", "/call", "user@#{@host}"), 400},
          {req("GET", "/call", "#{@host}:0"), 404},
          {req("GET", "/call", "#{@host}:65536"), 400},
          {req("GET", "/call", "#{@host}."), 404},
          {req("GET", "/call", "[::1]"), 404}
        ] do
      check(three(cfg.path, 443, data), code, base, inspect(data), shell)
    end
  end

  # Body/upgrade as a LATER or PIPELINED request: the served shell ahead of it arrives whole, the
  # refused request gets the fixed 404 + close, and neither its body (which here is itself a
  # request) nor the appended tail is ever dispatched.
  for {name, extra, body} <- [
        {"content-length smuggling a request", ["content-length: 40"],
         "GET /api/vms HTTP/1.1\r\nhost: x.test\r\n\r\n"},
        {"chunked", ["transfer-encoding: chunked"], "5\r\nhello\r\n0\r\n\r\n"},
        {"upgrade", ["connection: upgrade", "upgrade: websocket"], ""}
      ] do
    test "amendment tails, #{name}: later and pipelined close without dispatch", %{
      cfg: cfg,
      shell: shell
    } do
      start!(cfg)
      bad = req("GET", "/call", @host, unquote(extra)) <> unquote(body)
      tail = req("GET", "/call", @host)

      s = open(cfg.path)
      assert [%{status: 200, body: ^shell}] = exchange(s, good(443), ["GET"])
      assert [r] = exchange(s, bad <> tail, ["GET"])
      assert denied?(r) and header(r, "connection") == "close"
      assert closed?(s)

      s = open(cfg.path)
      assert [g, r] = exchange(s, good(443) <> bad <> tail, ["GET", "GET"])
      assert g.status == 200 and g.body == shell
      assert denied?(r) and header(r, "connection") == "close"
      assert closed?(s)
    end
  end

  test "ambiguous framing closes before a pipelined request", %{cfg: cfg, shell: shell} do
    start!(cfg)
    [base] = exchange(open(cfg.path), good(443), ["GET"])

    for headers <- [
          ["content-length: 1", "transfer-encoding: chunked"],
          ["content-length: 1", "content-length: 2"]
        ] do
      data = req("GET", "/call", @host, headers)
      check(three(cfg.path, 443, data), 400, base, inspect(headers), shell)
    end
  end

  defp tcp_pair() do
    {:ok, listener} = :gen_tcp.listen(0, [:binary, active: false, ip: {127, 0, 0, 1}])
    {:ok, {_, port}} = :inet.sockname(listener)
    {:ok, client} = :gen_tcp.connect({127, 0, 0, 1}, port, [:binary, active: false], 1000)
    {:ok, server} = :gen_tcp.accept(listener, 1000)
    :gen_tcp.close(listener)
    {client, server}
  end

  test "wire reader retains a coalesced extra response across a close assertion" do
    {client, server} = tcp_pair()
    :gen_tcp.close(server)
    denied = "HTTP/1.1 404 Not Found\r\ncontent-length: 9\r\nconnection: close\r\n\r\nnot found"
    extra = "HTTP/1.1 200 OK\r\ncontent-length: 5\r\n\r\nEXTRA"

    try do
      assert [%{status: 404}] = read(client, ["GET"], denied <> extra, [])
      refute closed?(client), "buffered extra response must invalidate the close proof"
      assert [%{status: 200, body: "EXTRA"}] = read(client, ["GET"])
      assert closed?(client)
    after
      :gen_tcp.close(client)
    end
  end

  test "wire reader never treats an idle timeout as closure" do
    {client, server} = tcp_pair()

    try do
      assert_raise ExUnit.AssertionError, ~r/timed out/, fn -> read(client, ["GET"]) end
      :ok = :gen_tcp.send(server, "still open")
      assert {:ok, "still open"} = :gen_tcp.recv(client, 0, 1000)
    after
      :gen_tcp.close(client)
      :gen_tcp.close(server)
    end
  end

  # ── configuration ──────────────────────────────────────────────────────────────────────

  describe "Config.load/1" do
    @good [
      call_origin: "https://call.example.org",
      call_tls_ingress_socket: "/run/mjolnir-call/ingress.sock",
      call_tls_ingress_owner: "0",
      call_tls_ingress_group: "991"
    ]

    test "unset or empty socket: disabled, no child" do
      assert Config.load([]) == :disabled
      assert Config.load(Keyword.put(@good, :call_tls_ingress_socket, "")) == :disabled
      assert Config.load(Keyword.delete(@good, :call_tls_ingress_socket)) == :disabled
    end

    test "valid: external https origin and port, path, explicit owner/group" do
      assert {:ok,
              %Config{
                host: "call.example.org",
                port: 443,
                owner: 0,
                group: 991,
                dir: "/run/mjolnir-call"
              }} =
               Config.load(@good)

      assert {:ok, %Config{port: 8443}} =
               Config.load(Keyword.put(@good, :call_origin, "https://call.example.org:8443"))
    end

    test "enabled but invalid fails (never a silent TCP listener)" do
      bad = [
        call_origin: nil,
        call_origin: "http://localhost:4123",
        call_origin: "http://call.example.org",
        call_origin: "https://call.example.org/path",
        call_tls_ingress_socket: "run/x.sock",
        call_tls_ingress_socket: "/run/../x.sock",
        call_tls_ingress_socket: "/run/./x.sock",
        call_tls_ingress_socket: "/run//x.sock",
        call_tls_ingress_socket: "/x.sock",
        call_tls_ingress_socket: "/run/x/",
        call_tls_ingress_socket: "/run/" <> String.duplicate("a", 120) <> ".sock",
        call_tls_ingress_owner: nil,
        call_tls_ingress_owner: "root",
        call_tls_ingress_owner: "-1",
        call_tls_ingress_group: nil,
        call_tls_ingress_group: "",
        call_tls_ingress_group: "01"
      ]

      for {k, v} <- bad do
        assert {:error, _} = Config.load(Keyword.put(@good, k, v)), "#{k}=#{inspect(v)}"
      end
    end

    test "child_specs: [] when unset, raises when enabled and invalid" do
      saved = Application.get_env(:mjolnir, :call_tls_ingress_socket)

      try do
        Application.delete_env(:mjolnir, :call_tls_ingress_socket)
        assert CallIngress.child_specs() == []
        Application.put_env(:mjolnir, :call_tls_ingress_socket, "relative.sock")
        assert_raise ArgumentError, fn -> CallIngress.child_specs() end
      after
        if saved,
          do: Application.put_env(:mjolnir, :call_tls_ingress_socket, saved),
          else: Application.delete_env(:mjolnir, :call_tls_ingress_socket)
      end
    end
  end

  # ── socket custody ─────────────────────────────────────────────────────────────────────

  defp mode(p), do: File.lstat!(p).mode &&& 0o7777

  test "sealed: directory 0750 owner:group, socket 0660 owner:group", %{cfg: cfg} do
    start!(cfg)
    d = File.lstat!(cfg.dir)
    s = File.lstat!(cfg.path)
    assert {d.mode &&& 0o7777, d.uid, d.gid} == {0o750, cfg.owner, cfg.group}
    assert {s.mode &&& 0o777, s.uid, s.gid} == {0o660, cfg.owner, cfg.group}
  end

  test "a symlink, regular file or directory at the socket path fails closed, untouched",
       %{cfg: cfg, base: base} do
    File.mkdir!(cfg.dir)
    File.chmod!(cfg.dir, 0o700)
    target = Path.join(base, "elsewhere")
    File.write!(target, "keep")

    for make <- [
          fn -> File.ln_s!(target, cfg.path) end,
          fn -> File.write!(cfg.path, "keep") end,
          fn -> File.mkdir!(cfg.path) end
        ] do
      make.()
      before = File.lstat!(cfg.path)
      assert {:error, _} = start(cfg)
      assert File.lstat!(cfg.path).inode == before.inode
      File.rm_rf!(cfg.path)
    end

    assert File.read!(target) == "keep"
  end

  test "a LIVE listener at the socket path is never unlinked; start fails", %{cfg: cfg} do
    File.mkdir!(cfg.dir)
    File.chmod!(cfg.dir, 0o700)
    {:ok, l} = :gen_tcp.listen(0, [:binary, ifaddr: {:local, cfg.path}, active: false])
    assert {:error, _} = start(cfg)
    assert {:ok, c} = :gen_tcp.connect({:local, cfg.path}, 0, [:binary, active: false], 500)
    :gen_tcp.close(c)
    :gen_tcp.close(l)
  end

  test "a stale own socket under the protected directory is reclaimed", %{cfg: cfg} do
    File.mkdir!(cfg.dir)
    File.chmod!(cfg.dir, 0o750)
    {:ok, l} = :gen_tcp.listen(0, [:binary, ifaddr: {:local, cfg.path}, active: false])
    :gen_tcp.close(l)
    stale = File.lstat!(cfg.path).inode
    start!(cfg)
    refute File.lstat!(cfg.path).inode == stale
    assert [%{status: 200}] = exchange(open(cfg.path), req("GET", "/call", @host), ["GET"])
  end

  test "untrusted ancestors fail closed: symlink, group/world-writable (non-sticky)",
       %{cfg: cfg, base: base} do
    real = Path.join(base, "real")
    File.mkdir!(real)
    File.chmod!(real, 0o755)
    link = Path.join(base, "link")
    File.ln_s!(real, link)
    via = %{cfg | dir: Path.join(link, "d"), path: Path.join([link, "d", "c.sock"])}
    assert {:error, _} = start(via)
    refute File.exists?(Path.join(real, "d"))

    for m <- [0o777, 0o775] do
      File.chmod!(base, m)
      assert {:error, _} = start(cfg), Integer.to_string(m, 8)
      refute File.exists?(cfg.path)
    end

    # A sticky world-writable ancestor (like /tmp) cannot have our entry replaced: allowed.
    # (File.chmod drops the sticky bit; chmod(1) keeps it.)
    {_, 0} = System.cmd("chmod", ["1777", base])
    assert (File.lstat!(base).mode &&& 0o1000) != 0
    start!(cfg)
  end

  test "an existing directory writable or open to others fails closed", %{cfg: cfg} do
    File.mkdir!(cfg.dir)

    for m <- [0o770, 0o757, 0o755] do
      File.chmod!(cfg.dir, m)
      assert {:error, _} = start(cfg), Integer.to_string(m, 8)
      assert mode(cfg.dir) == m
    end
  end

  test "permission setup failure stops the ingress: no listener, directory stays 0700",
       %{cfg: cfg} do
    # mjolnir-rurh.9.11.3: "not in `id -G`" does not make chgrp fail. A new file takes its parent
    # directory's group on macOS (BSD semantics), and an owner may always "change" a file to the
    # group it already has. Under a wheel-owned temp tree, gid 0 was both "foreign" and the
    # socket's inherited group, so the chgrp was a permitted no-op and seal correctly verified it.
    # The control therefore proves its own premise: a gid the OS ACTUALLY refuses, measured by a
    # real chgrp of a sibling file in the same directory tree (errno recorded, gid unchanged).
    probe = Path.join(Path.dirname(cfg.dir), "chgrp-probe")
    File.write!(probe, "")
    inherited = File.lstat!(probe).gid

    attempts =
      for g <- Enum.uniq([0, 1, 2, 3, 4, 5, 8, 9, 29, 65_534, 4_000_000]), g != inherited do
        {g, File.chgrp(probe, g), File.lstat!(probe).gid}
      end

    File.rm!(probe)

    {foreign, _, _} =
      Enum.find(attempts, &match?({_, {:error, :eperm}, ^inherited}, &1)) ||
        flunk(
          "no gid is refused for uid #{File.lstat!(Path.dirname(cfg.dir)).uid} " <>
            "(inherited gid #{inherited}): #{inspect(attempts)}; a privileged identity can " <>
            "chgrp to any gid — the Linux distinct-identity custody run covers that case"
        )

    assert {:error, _} = start(%{cfg | group: foreign}), inspect(attempts)
    assert mode(cfg.dir) == 0o700

    assert {:error, _} =
             :gen_tcp.connect({:local, cfg.path}, 0, [:binary, active: false], 500)
  end

  test "child restart: the listener comes back sealed on a fresh inode", %{cfg: cfg} do
    sup = start!(cfg)
    first = File.lstat!(cfg.path).inode
    {_, bandit, _, _} = Supervisor.which_children(sup) |> List.keyfind(:bandit, 0)
    ref = Process.monitor(bandit)
    Process.exit(bandit, :kill)
    assert_receive {:DOWN, ^ref, _, _, _}

    wait = fn wait, n ->
      case Supervisor.which_children(sup) |> List.keyfind(:seal, 0) do
        {_, pid, _, _} when is_pid(pid) -> :ok
        _ when n > 0 -> Process.sleep(20) && wait.(wait, n - 1)
      end
    end

    wait.(wait, 100)
    refute File.lstat!(cfg.path).inode == first
    assert {mode(cfg.dir), mode(cfg.path) &&& 0o777} == {0o750, 0o660}
    assert [%{status: 200}] = exchange(open(cfg.path), req("GET", "/call", @host), ["GET"])
  end

  test "shutdown removes only the inode it owns: own socket gone, a replacement kept",
       %{cfg: cfg} do
    start!(cfg)
    stop_supervised!(CallIngress)
    refute File.exists?(cfg.path)

    start!(cfg)
    File.rm!(cfg.path)
    {:ok, l} = :gen_tcp.listen(0, [:binary, ifaddr: {:local, cfg.path}, active: false])
    stop_supervised!(CallIngress)
    assert {:ok, c} = :gen_tcp.connect({:local, cfg.path}, 0, [:binary, active: false], 500)
    :gen_tcp.close(c)
    :gen_tcp.close(l)
  end
end
