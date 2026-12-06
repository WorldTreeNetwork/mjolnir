defmodule Mjolnir.API.CallOriginPlugTest do
  # add-call-e2ee amendment §2 acceptance. Mutates app env; not async.
  use ExUnit.Case, async: false
  import Plug.Test
  import Plug.Conn

  alias Mjolnir.API.Router
  alias Mjolnir.CallPage

  @opts Router.init([])
  @build "0123456789abcdef0123"
  @call_host "call.example.test"
  @relays "https://relay-a.example.test:443 https://relay-b.example.test:4443"

  setup do
    dir = Path.join(System.tmp_dir!(), "call-page-#{System.unique_integer([:positive])}")
    write_fixture(dir)
    keys = [:call_origin, :call_relays, :call_page_dir, :call_ingress_peers, :auth]
    saved = Map.new(keys, &{&1, Application.get_env(:mjolnir, &1)})
    Application.put_env(:mjolnir, :call_origin, "https://#{@call_host}")
    Application.put_env(:mjolnir, :call_relays, @relays)
    Application.put_env(:mjolnir, :call_page_dir, dir)
    # Direct TLS is the supported arrangement under test; trusted-proxy mode is unsupported
    # (review 7751cdb2 R1b), so no ingress peer is configured by default.
    Application.delete_env(:mjolnir, :call_ingress_peers)
    # Auth would answer 401 to a non-local caller; that is how we see a request
    # reached (or did not reach) Auth.
    Application.put_env(:mjolnir, :auth, bypass_localhost: false)
    CallPage.forget(dir)

    on_exit(fn ->
      CallPage.forget(dir)
      File.rm_rf!(dir)

      Enum.each(saved, fn {k, v} ->
        if v == nil,
          do: Application.delete_env(:mjolnir, k),
          else: Application.put_env(:mjolnir, k, v)
      end)
    end)

    {:ok, dir: dir}
  end

  defp sha(b), do: Base.encode16(:crypto.hash(:sha256, b), case: :lower)
  defp entry(b), do: %{"sha256" => sha(b), "size" => byte_size(b)}

  defp headers_json do
    Jason.encode!(%{
      "schema" => "mjolnir-call-headers/1",
      "common" => %{
        "Content-Security-Policy" =>
          "default-src 'none'; script-src 'self'; connect-src {relays}; frame-ancestors 'none'",
        "Referrer-Policy" => "no-referrer",
        "X-Content-Type-Options" => "nosniff"
      },
      "shell" => %{"Cache-Control" => "no-store"},
      "asset" => %{"Cache-Control" => "public, max-age=31536000, immutable"}
    })
  end

  defp write_fixture(dir, opts \\ []) do
    adir = Path.join([dir, "assets", @build])
    File.mkdir_p!(adir)

    shell =
      ~s(<!doctype html><meta name="mjolnir-call-relays" content="__MJOLNIR_CALL_RELAYS__"><script type="module" src="/call/assets/#{@build}/boot.js"></script>)

    boot = "export const SENTINEL_BOOT = 1;\n"
    worklet = "registerProcessor('x', class {});\n"
    hjson = headers_json()
    File.write!(Path.join(dir, "index.html"), shell)
    File.write!(Path.join(dir, "security-headers.json"), hjson)
    File.write!(Path.join(adir, "boot.js"), boot)
    File.write!(Path.join(adir, "capture-worklet.js"), worklet)
    File.write!(Path.join(dir, "outside.js"), "outside")

    manifest = %{
      "schema" => "mjolnir-call-manifest/1",
      "build_id" => @build,
      "shell" => entry(shell),
      "headers" => entry(hjson),
      "assets" => [
        Map.merge(entry(boot), %{"name" => "boot.js", "type" => "text/javascript"}),
        Map.merge(entry(Keyword.get(opts, :worklet_bytes, worklet)), %{
          "name" => "capture-worklet.js",
          "type" => "text/javascript"
        })
      ]
    }

    File.write!(Path.join(dir, "manifest.json"), Jason.encode!(manifest))
  end

  # A request as the controller sees it. Default: carried by the trusted gateway (loopback peer,
  # gateway-overwritten X-Forwarded-Proto: https), raw Host header = `authority`. `:peer`, `:proto`
  # (nil = no header) and `:conn_host` (adapter-derived host, e.g. from an absolute-form target)
  # override that.
  defp req(method, path, authority, extra \\ [], opts \\ []) do
    host = authority |> String.split(":") |> hd()

    base =
      conn(method, path)
      |> Map.merge(%{
        host: Keyword.get(opts, :conn_host, host),
        remote_ip: Keyword.get(opts, :peer, {203, 0, 113, 9}),
        scheme: Keyword.get(opts, :scheme, :https),
        port: Keyword.get(opts, :port, 443)
      })
      |> raw_header("host", authority)

    base =
      case Keyword.get(opts, :proto, nil) do
        nil -> base
        p -> raw_header(base, "x-forwarded-proto", p)
      end

    extra
    |> Enum.reduce(base, fn {k, v}, acc -> raw_header(acc, k, v) end)
    |> Router.call(@opts)
  end

  # Appends without Plug.Test's validation, so a raw (or duplicated) Host header reaches the plug
  # as an HTTP/1.1 adapter would hand it over.
  defp raw_header(conn, k, v), do: %{conn | req_headers: conn.req_headers ++ [{k, v}]}

  defp denied?(conn), do: conn.status == 404 and conn.resp_body == "not found" and conn.halted

  test "GET and HEAD on /call and /call/ return the same shell with no redirect" do
    bodies =
      for path <- ["/call", "/call/"], method <- [:get, :head] do
        c = req(method, path, @call_host)
        assert c.status == 200
        assert get_resp_header(c, "location") == []
        assert [ct] = get_resp_header(c, "content-type")
        assert ct =~ "text/html"
        assert get_resp_header(c, "cache-control") == ["no-store"]
        {method, c.resp_body}
      end

    gets = for {:get, b} <- bodies, do: b
    assert [one, one] = gets
    assert one =~ ~s(content="https://relay-a.example.test:443 https://relay-b.example.test:4443")
  end

  test "the CSP connect-src is exactly the configured relays; misconfigured relays give 'none'" do
    c = req(:get, "/call", @call_host)
    [csp] = get_resp_header(c, "content-security-policy")

    assert csp =~
             "connect-src https://relay-a.example.test:443 https://relay-b.example.test:4443;"

    assert get_resp_header(c, "referrer-policy") == ["no-referrer"]

    Application.put_env(:mjolnir, :call_relays, "wss://relay.example.test:443")
    c = req(:get, "/call", @call_host)
    [csp] = get_resp_header(c, "content-security-policy")
    assert csp =~ "connect-src 'none';"
    refute c.resp_body =~ "wss://"
  end

  test "manifested assets are served with their manifest type; unmanifested names are 404" do
    c = req(:get, "/call/assets/#{@build}/boot.js", @call_host)
    assert c.status == 200
    assert c.resp_body =~ "SENTINEL_BOOT"
    assert get_resp_header(c, "content-type") == ["text/javascript; charset=utf-8"]
    assert get_resp_header(c, "cache-control") == ["public, max-age=31536000, immutable"]

    for path <- [
          "/call/assets/#{@build}/missing.js",
          "/call/assets/ffffffffffffffff0000/boot.js",
          "/call/assets/#{@build}/../outside.js",
          "/call/assets/#{@build}/manifest.json",
          "/call/index.html",
          "/call/manifest.json",
          "/call/security-headers.json"
        ] do
      assert denied?(req(:get, path, @call_host)), path
    end
  end

  test "every other path, method, query, upgrade and encoded variant on the call host is 404 before Auth" do
    for {method, path, hdrs} <- [
          {:get, "/api/vms", []},
          {:get, "/api/health", []},
          {:get, "/auth/login", []},
          {:get, "/term/x", []},
          {:get, "/", []},
          {:post, "/call", []},
          {:put, "/call", []},
          {:options, "/call", []},
          {:delete, "/call/", []},
          {:get, "/call?x=1", []},
          {:get, "/call", [{"upgrade", "websocket"}, {"connection", "Upgrade"}]},
          {:get, "/call", [{"connection", "keep-alive, Upgrade"}]},
          {:get, "/call/%2e%2e/api/vms", []},
          {:get, "/call//x", []},
          {:get, "/call/..%2Fapi", []},
          {:get, "/call\\x", []},
          {:get, "/call;x", []},
          {:get, "/%63all", []},
          {:get, "/call/assets/#{@build}/%62oot.js", []},
          {:get, "/call/assets/#{@build}//boot.js", []}
        ] do
      c = req(method, path, @call_host, hdrs)
      assert denied?(c), "#{method} #{path} -> #{c.status} #{inspect(c.resp_body)}"
      assert get_resp_header(c, "www-authenticate") == []
      assert get_resp_header(c, "set-cookie") == []
    end
  end

  test "a forged X-Forwarded-Host or Forwarded on the API host does not select the call origin" do
    for hdr <- [{"x-forwarded-host", @call_host}, {"forwarded", "host=#{@call_host}"}] do
      c = req(:get, "/call", "api.example.test", [hdr])
      assert denied?(c)
      refute c.resp_body =~ "mjolnir-call-relays"
    end
  end

  test "call paths on other hosts are refused with 404 before Auth; other routes still reach Auth" do
    assert denied?(req(:get, "/call", "api.example.test"))
    assert denied?(req(:get, "/call/assets/#{@build}/boot.js", "api.example.test"))
    assert req(:get, "/api/vms", "api.example.test").status == 401
  end

  test "with MJOLNIR_CALL_ORIGIN unset, no call route is served anywhere" do
    Application.delete_env(:mjolnir, :call_origin)

    for host <- [@call_host, "api.example.test", "localhost"] do
      assert denied?(req(:get, "/call", host))
    end
  end

  test "an explicit localhost test origin is honoured with its exact port (direct, no ingress)" do
    Application.put_env(:mjolnir, :call_origin, "http://localhost:4123")
    Application.delete_env(:mjolnir, :call_ingress_peers)
    assert req(:get, "/call", "localhost:4123", [], scheme: :http).status == 200
    assert denied?(req(:get, "/call", "localhost:4124", [], scheme: :http))
    # Omitted port means the scheme default (80), not "any port".
    assert denied?(req(:get, "/call", "localhost", [], scheme: :http))
    Application.put_env(:mjolnir, :call_origin, "http://localhost")
    assert req(:get, "/call", "localhost", [], scheme: :http).status == 200
    assert req(:get, "/call", "localhost:80", [], scheme: :http).status == 200
    assert denied?(req(:get, "/call", "localhost:4123", [], scheme: :http))
  end

  test "origins that are not canonical https (or explicit localhost http) are ignored" do
    for bad <- [
          "http://call.example.test",
          "https://call.example.test/call",
          "https://u:p@call.example.test",
          "https://call.example.test/?x=1",
          "https://call.example.test#f",
          "ftp://x",
          "https://call.example.test:99999",
          "https://call.example.test:65536",
          "https://call.example.test:0",
          "https://call.example.test:0443",
          "https://call.example.test:",
          "https://call.example.test:44a",
          "https://-call.example.test",
          "https://call..example.test",
          "https://call.example.test.",
          "https://call_x.example.test",
          "https://[::1]:443",
          " https://call.example.test",
          "https://call.example.test//",
          "HTTPS://call.example.test",
          "http://localhost:99999"
        ] do
      assert CallPage.parse_origin(bad) == nil, bad
    end
  end

  test "canonical origins resolve the default port and lowercase the host" do
    assert CallPage.parse_origin("https://call.example.test") ==
             {"https", "call.example.test", 443}

    assert CallPage.parse_origin("https://Call.Example.Test/") ==
             {"https", "call.example.test", 443}

    assert CallPage.parse_origin("https://call.example.test:443") ==
             {"https", "call.example.test", 443}

    assert CallPage.parse_origin("https://call.example.test:8443") ==
             {"https", "call.example.test", 8443}

    assert CallPage.parse_origin("http://localhost") == {"http", "localhost", 80}
    assert CallPage.parse_origin("http://127.0.0.1:65535") == {"http", "127.0.0.1", 65535}
  end

  test "the request origin must equal the configured origin exactly: scheme, host and port" do
    # Same host over plain HTTP (the gateway's :80 listener stamps proto=http): refused.
    assert denied?(req(:get, "/call", @call_host, [], scheme: :http))
    # Same host AND port, wrong scheme: only the scheme differs, and it must still be refused.
    assert denied?(req(:get, "/call", "#{@call_host}:443", [], scheme: :http))
    # Default https port is 443: explicit :443 is the same origin, any other port is not.
    assert req(:get, "/call", "#{@call_host}:443").status == 200

    for a <- [
          "#{@call_host}:4443",
          "#{@call_host}:80",
          "#{@call_host}:99999",
          "#{@call_host}:0",
          "#{@call_host}:",
          "#{@call_host}:443:443",
          "#{@call_host}.",
          "call.example.test.evil"
        ] do
      assert denied?(req(:get, "/call", a)), a
    end

    Application.put_env(:mjolnir, :call_origin, "https://#{@call_host}:8443")
    assert req(:get, "/call", "#{@call_host}:8443").status == 200
    assert denied?(req(:get, "/call", @call_host))
  end

  test "call-host origin mismatches never fall through to control-plane routes" do
    for path <- ["/api/vms", "/auth", "/term", "/unrelated"] do
      assert denied?(req(:get, path, @call_host, [], scheme: :http))
      assert denied?(req(:get, path, "#{@call_host}:4443"))
      assert denied?(req(:get, path, @call_host, [], scheme: :http, proto: "https"))
      assert denied?(req(:get, path, @call_host, [{"x-forwarded-proto", "https"}], scheme: :http))
      # Even a matching-origin request never reaches the API on the call host.
      assert denied?(req(:get, path, @call_host))
    end

    Application.put_env(:mjolnir, :call_ingress_peers, "not-an-ip")
    assert denied?(req(:get, "/api/vms", @call_host))
  end

  test "X-Forwarded-Proto and Forwarded never supply the scheme or authority, from anyone" do
    # A plain-http connection claiming https (a guest on 10.200.0.x, loopback, anyone): refused.
    for peer <- [{10, 200, 0, 7}, {127, 0, 0, 1}, {203, 0, 113, 9}] do
      assert denied?(
               req(:get, "/call", @call_host, [], peer: peer, scheme: :http, proto: "https")
             )
    end

    for hdr <- [
          {"forwarded", "proto=https;host=#{@call_host}"},
          {"x-forwarded-host", @call_host},
          {"x-forwarded-port", "443"}
        ] do
      assert denied?(req(:get, "/call", "api.example.test", [hdr]))
      assert denied?(req(:get, "/call", @call_host, [hdr], scheme: :http))
    end

    # An invalid ingress configuration fails closed: no call route at all.
    Application.put_env(:mjolnir, :call_ingress_peers, "127.0.0.1, not-an-ip")
    assert denied?(req(:get, "/call", @call_host))
  end

  # Review 7751cdb2 R1b: the gateway rewrites X-Forwarded-Proto only on a connection's FIRST request
  # and raw-copies the rest, so a later keep-alive/pipelined request can carry a client-written
  # value. Trusted-proxy mode is unsupported until a connection-level contract exists: a listed
  # ingress peer's X-Forwarded-Proto is never trusted, and its call-host requests are all denied.
  test "proxy mode is unsupported: a configured ingress peer's X-Forwarded-Proto is never trusted" do
    Application.put_env(:mjolnir, :call_ingress_peers, "127.0.0.1")

    for path <- ["/call", "/call/", "/call/assets/#{@build}/boot.js", "/api/vms"],
        proto <- ["https", "http", nil] do
      c = req(:get, path, @call_host, [], peer: {127, 0, 0, 1}, scheme: :http, proto: proto)
      assert denied?(c), "#{path} proto=#{inspect(proto)} -> #{c.status}"
    end

    # A second, client-written proto on a later keep-alive request looks exactly like this.
    c =
      req(:get, "/call", "#{@call_host}:443", [],
        peer: {127, 0, 0, 1},
        scheme: :http,
        proto: "https"
      )

    assert denied?(c)
  end

  test "the Host header and the adapter's host must agree (absolute-form target spoof)" do
    assert denied?(req(:get, "/call", "api.example.test", [], conn_host: @call_host))
    assert denied?(req(:get, "/call", @call_host, [], conn_host: "api.example.test"))
    # Two Host headers: refused.
    assert denied?(req(:get, "/call", @call_host, [{"host", @call_host}]))
  end

  test "every 404 carries the safe deny policy: wrong host, disabled origin, missing page", %{
    dir: dir
  } do
    check = fn c, label ->
      assert denied?(c), label
      [csp] = get_resp_header(c, "content-security-policy")
      assert csp =~ "default-src 'none'", label
      assert csp =~ "frame-ancestors 'none'", label
      refute csp =~ "unsafe", label
      assert get_resp_header(c, "cache-control") == ["no-store"], label
      assert get_resp_header(c, "x-content-type-options") == ["nosniff"], label
      assert get_resp_header(c, "referrer-policy") == ["no-referrer"], label
      assert get_resp_header(c, "cross-origin-opener-policy") == ["same-origin"], label
      assert get_resp_header(c, "cross-origin-resource-policy") == ["same-origin"], label
      assert [_] = get_resp_header(c, "permissions-policy"), label
      assert get_resp_header(c, "set-cookie") == [], label
    end

    check.(req(:get, "/call", "api.example.test"), "wrong host")
    check.(req(:post, "/call", @call_host), "call host, bad method")
    Application.delete_env(:mjolnir, :call_origin)
    check.(req(:get, "/call", @call_host), "disabled")
    Application.put_env(:mjolnir, :call_origin, "https://#{@call_host}")
    CallPage.forget(dir)
    File.rm!(Path.join(dir, "manifest.json"))
    check.(req(:get, "/call", @call_host), "missing page")
  end

  test "call responses never set cookies, including after a terminal cookie exists" do
    c = req(:get, "/call", @call_host, [{"cookie", "mj_term=SENTINEL_COOKIE"}])
    assert c.status == 200
    assert get_resp_header(c, "set-cookie") == []
    refute c.resp_body =~ "SENTINEL_COOKIE"
  end

  test "a manifest whose file bytes do not match is refused as a whole (closed set)", %{dir: dir} do
    CallPage.forget(dir)
    write_fixture(dir, worklet_bytes: "different")
    assert {:error, :asset_not_regular_or_size} = CallPage.load(dir)
    assert denied?(req(:get, "/call", @call_host))
  end

  test "a symlinked asset is refused", %{dir: dir} do
    target = Path.join([dir, "assets", @build, "boot.js"])
    File.rename!(target, target <> ".real")
    File.ln_s!(target <> ".real", target)
    assert {:error, _} = CallPage.load(dir)
  end

  # Parity over the REAL finalized build (clients/call-crypto/scripts/build-page.sh -> priv/call),
  # when one is present: the controller serves it closed, with exactly the shared policy headers
  # that page/serve-built.mjs serves (page/build.test.mjs checks that side).
  @built Path.expand("../../../priv/call", __DIR__)
  if File.exists?(Path.join(@built, "manifest.json")) do
    test "the real build loads closed and is served with exactly the shared header policy" do
      Application.put_env(:mjolnir, :call_page_dir, @built)
      CallPage.forget(@built)
      assert {:ok, page} = CallPage.load(@built)
      policy = Jason.decode!(File.read!(Path.join(@built, "security-headers.json")))
      relays = "https://relay-a.example.test:443 https://relay-b.example.test:4443"

      expect = fn kind ->
        policy["common"]
        |> Map.merge(policy[kind])
        |> Map.new(fn {k, v} -> {String.downcase(k), String.replace(v, "{relays}", relays)} end)
      end

      shell = req(:get, "/call/", @call_host)
      assert shell.status == 200
      for {k, v} <- expect.("shell"), do: assert(get_resp_header(shell, k) == [v], k)
      refute shell.resp_body =~ "__MJOLNIR_CALL_RELAYS__"

      manifest = Jason.decode!(File.read!(Path.join(@built, "manifest.json")))

      for %{"name" => name, "type" => type, "sha256" => sha} <- manifest["assets"] do
        c = req(:get, "/call/assets/#{page.build_id}/#{name}", @call_host)
        assert c.status == 200, name
        assert [ct] = get_resp_header(c, "content-type")
        assert String.starts_with?(ct, type), name
        assert Base.encode16(:crypto.hash(:sha256, c.resp_body), case: :lower) == sha, name
        for {k, v} <- expect.("asset"), do: assert(get_resp_header(c, k) == [v], "#{name} #{k}")
      end

      CallPage.forget(@built)
    end
  end
end
