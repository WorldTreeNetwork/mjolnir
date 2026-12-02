defmodule Mjolnir.API.RelayMintRouterTest do
  use ExUnit.Case, async: false
  import Plug.Test
  import Plug.Conn

  alias Mjolnir.API.Router
  alias Mjolnir.Auth.{JwksCache, JwksStrategy}

  @opts Router.init([])
  @issuer "https://relay-mint.example"

  setup do
    dir = Path.join(System.tmp_dir!(), "relay-mint-router-#{System.unique_integer([:positive])}")
    File.mkdir_p!(dir)
    File.chmod!(dir, 0o700)
    owner = Mjolnir.Deploy.Owner.encode(<<7, 7>> <> :binary.copy(<<9>>, 30))
    key = JOSE.JWK.generate_key({:okp, :Ed25519})
    {_, map} = JOSE.JWK.to_map(JOSE.JWK.merge(key, %{"kid" => "mintKid1"}))
    map = Map.new(map, fn {k, v} -> {to_string(k), v} end) |> Map.put("alg", "EdDSA")
    key_path = Path.join(dir, "current.jwk")
    File.write!(key_path, Jason.encode!(map))
    File.chmod!(key_path, 0o600)
    env = Path.join(dir, "relay.env")

    File.write!(env, """
    MJOLNIR_RELAY_ENABLED=true
    MJOLNIR_RELAY_HOST=relay.test
    MJOLNIR_RELAY_TOKEN_MAX_TTL=3600
    """)

    original = %{
      auth: Application.get_env(:mjolnir, :auth),
      test_operator: Application.get_env(:mjolnir, :test_operator),
      key: Application.get_env(:mjolnir, :relay_mint_key_path),
      env: Application.get_env(:mjolnir, :relay_mint_env_path),
      uid: Application.get_env(:mjolnir, :relay_mint_uid)
    }

    Application.put_env(:mjolnir, :relay_mint_uid, File.stat!(key_path).uid)
    Application.put_env(:mjolnir, :relay_mint_key_path, key_path)
    Application.put_env(:mjolnir, :relay_mint_env_path, env)
    Application.put_env(:mjolnir, :test_operator, false)

    Application.put_env(:mjolnir, :auth,
      issuer: @issuer,
      bypass_localhost: false,
      require_audience: false
    )

    if Process.whereis(Mjolnir.Supervisor) && Process.whereis(JwksStrategy) do
      :ok = Supervisor.terminate_child(Mjolnir.Supervisor, JwksStrategy)

      on_exit(fn ->
        if Process.whereis(Mjolnir.Supervisor) && !Process.whereis(JwksStrategy) do
          Supervisor.restart_child(Mjolnir.Supervisor, JwksStrategy)
        end
      end)
    end

    on_exit(fn ->
      restore(:auth, original.auth)
      restore(:test_operator, original.test_operator)
      restore(:relay_mint_key_path, original.key)
      restore(:relay_mint_env_path, original.env)
      restore(:relay_mint_uid, original.uid)
      File.rm_rf(dir)
    end)

    {:ok, dir: dir, owner: owner}
  end

  test "an operator is forbidden on the user-only mint" do
    Application.put_env(:mjolnir, :test_operator, true)
    Application.put_env(:mjolnir, :auth, bypass_localhost: true)

    conn =
      conn(
        :post,
        "/api/relay/rooms/standup/participants/alice/token",
        Jason.encode!(%{"owner_id" => "nope"})
      )
      |> Map.put(:remote_ip, {127, 0, 0, 1})
      |> put_req_header("content-type", "application/json")
      |> put_req_header("x-owner-id", "also-nope")
      |> Router.call(@opts)

    assert conn.status == 403
    assert Jason.decode!(conn.resp_body)["error"] == "forbidden"
  end

  test "a user mint ignores x-owner-id and body owner_id and does not store the token", ctx do
    {private, public} = issuer_key()
    opts = JwksStrategy.init_opts(issuer: @issuer, auth_dir: ctx.dir)
    assert {:ok, _} = JwksCache.persist(%{"keys" => [public]}, opts)

    start_supervised!(
      {JwksStrategy,
       opts
       |> Keyword.put(:time_interval, 60_000)
       |> Keyword.put(:http_adapter, fn _ -> {:error, :econnrefused} end)}
    )

    token =
      Joken.generate_and_sign!(
        %{},
        %{"iss" => @issuer, "sub" => ctx.owner, "exp" => Joken.current_time() + 600},
        Joken.Signer.create("ES256", elem(JOSE.JWK.to_map(private), 1), %{"kid" => "A"})
      )

    conn =
      conn(
        :post,
        "/api/relay/rooms/standup/participants/alice/token",
        Jason.encode!(%{"owner_id" => "not-the-caller"})
      )
      |> Map.put(:remote_ip, {1, 2, 3, 4})
      |> put_req_header("content-type", "application/json")
      |> put_req_header("authorization", "Bearer " <> token)
      |> put_req_header("x-owner-id", "not-the-caller")
      |> Router.call(@opts)

    assert conn.status == 200
    assert get_resp_header(conn, "cache-control") == ["no-store"]
    body = Jason.decode!(conn.resp_body)
    assert body["root"] == "t/#{ctx.owner}/standup"
    assert body["kind"] == "protected"
    assert body["publish"] == "alice/**"
    refute body["root"] =~ "not-the-caller"
  end

  test "the root follows the JSON body, not a header or query kind", ctx do
    token = user_token(ctx)

    open =
      authed(ctx, token, "/api/relay/rooms/standup/participants/alice/token?kind=protected", %{
        "kind" => "open"
      })
      |> put_req_header("x-room-kind", "protected")
      |> Router.call(@opts)

    assert open.status == 200
    assert get_resp_header(open, "cache-control") == ["no-store"]
    body = Jason.decode!(open.resp_body)
    assert body["kind"] == "open"
    assert body["root"] == "t/#{ctx.owner}/~open/standup"

    header_only =
      authed(ctx, token, "/api/relay/rooms/standup/participants/alice/token?kind=open", %{})
      |> put_req_header("x-room-kind", "open")
      |> Router.call(@opts)

    assert header_only.status == 200
    ignored = Jason.decode!(header_only.resp_body)
    assert ignored["kind"] == "protected"
    assert ignored["root"] == "t/#{ctx.owner}/standup"
  end

  test "Bandit decodes one percent-escape before the product router", ctx do
    token = user_token(ctx)
    parent = self()

    {:ok, server} =
      Bandit.start_link(
        plug: {Mjolnir.API.RelayMintRouterTest.Observe, parent},
        ip: {127, 0, 0, 1},
        port: 0
      )

    {:ok, {_addr, port}} = ThousandIsland.listener_info(server)

    on_exit(fn ->
      if Process.alive?(server), do: Process.exit(server, :shutdown)
    end)

    for {path, room} <- [
          {"/api/relay/rooms/~open/participants/alice/token", "~open"},
          {"/api/relay/rooms/%7Eopen/participants/alice/token", "~open"},
          {"/api/relay/rooms/%257Eopen/participants/alice/token", "%257Eopen"}
        ] do
      {:ok, {{_, 400, _}, _, body}} =
        :httpc.request(
          :post,
          {~c"http://127.0.0.1:#{port}#{path}", [{~c"authorization", ~c"Bearer #{token}"}],
           ~c"application/json", ~c"{}"},
          [],
          []
        )

      assert Jason.decode!(body)["error"] == "bad_segment"

      assert_receive {:dispatched, _request_path,
                      ["api", "relay", "rooms", ^room, "participants", "alice", "token"]}
    end
  end

  test "marker spellings are bad room segments and do not mint an open root", ctx do
    token = user_token(ctx)

    for room <- ["~open", "%7Eopen", "%257Eopen"] do
      conn =
        authed(ctx, token, "/api/relay/rooms/#{room}/participants/alice/token", %{
          "kind" => "open"
        })
        |> Router.call(@opts)

      assert conn.status == 400
      assert Jason.decode!(conn.resp_body)["error"] == "bad_segment"
    end
  end

  # -- owner_book through the real route (final-status missing rows 2 and 3) --

  defp owner_book_env(ctx, per_min) do
    File.write!(Path.join(ctx.dir, "relay.env"), """
    MJOLNIR_RELAY_ENABLED=true
    MJOLNIR_RELAY_HOST=relay.test
    MJOLNIR_RELAY_TOKEN_MAX_TTL=3600
    MJOLNIR_RELAY_LIMITS=true
    MJOLNIR_RELAY_LIMITS_PHASE=owner_book
    MJOLNIR_RELAY_MINT_PER_MIN=#{per_min}
    MJOLNIR_RELAY_MINT_FAIL_PER_MIN=60
    MJOLNIR_RELAY_MINT_FAIL_BURST=10
    MJOLNIR_RELAY_MINT_INFLIGHT=4
    MJOLNIR_RELAY_MINT_INFLIGHT_GLOBAL=32
    MJOLNIR_RELAY_MAX_OWNERS=4096
    MJOLNIR_RELAY_MAX_SESSIONS=64
    MJOLNIR_RELAY_MAX_PULLS=48
    MJOLNIR_RELAY_INGRESS_BPS=32000000
    MJOLNIR_RELAY_EGRESS_BPS=64000000
    MJOLNIR_RELAY_BURST_MS=2000
    MJOLNIR_RELAY_ROOM_BREAKOUT=64
    """)
  end

  defp fresh_owner, do: Mjolnir.Deploy.Owner.encode(:crypto.strong_rand_bytes(32))

  defp mint(ctx, token, room) do
    authed(ctx, token, "/api/relay/rooms/#{room}/participants/alice/token", %{})
    |> Router.call(@opts)
  end

  test "owner_book on the real route: per-minute successes, then 429 mint_limited; another owner still mints",
       ctx do
    owner_book_env(ctx, 3)
    a = %{ctx | owner: fresh_owner()}
    token_a = user_token(a)
    b_token = user_token_for(a, fresh_owner())

    {{results, tokens}, log} =
      ExUnit.CaptureLog.with_log(fn ->
        results = for room <- ~w(r1 r2 r3 r4), do: mint(a, token_a, room)
        other = mint(a, b_token, "r1")

        tokens =
          for conn <- [other | results],
              conn.status == 200,
              do: Jason.decode!(conn.resp_body)["token"]

        {results ++ [other], tokens}
      end)

    assert Enum.map(results, & &1.status) == [200, 200, 200, 429, 200]
    assert Jason.decode!(Enum.at(results, 3).resp_body) == %{"error" => "mint_limited"}
    assert length(tokens) == 4 and Enum.all?(tokens, &is_binary/1)
    # No signing token reaches the log.
    refute Enum.any?(tokens, &String.contains?(log, &1))
  end

  test "owner_book on the real route: the mint export snapshot carries those cumulatives",
       ctx do
    owner_book_env(ctx, 2)
    a = %{ctx | owner: fresh_owner()}
    other = fresh_owner()
    token_a = user_token(a)
    b_token = user_token_for(a, other)

    # One exporter per Quota: pause the application's own while ours runs.
    if Process.whereis(Mjolnir.Supervisor) && Process.whereis(Mjolnir.Relay.QuotaExport) do
      :ok = Supervisor.terminate_child(Mjolnir.Supervisor, Mjolnir.Relay.QuotaExport)
      on_exit(fn -> Supervisor.restart_child(Mjolnir.Supervisor, Mjolnir.Relay.QuotaExport) end)
    end

    {tokens, log} =
      ExUnit.CaptureLog.with_log(fn ->
        conns = for room <- ~w(r1 r2 r3), do: mint(a, token_a, room)
        conns = conns ++ [mint(a, b_token, "r1")]
        assert Enum.map(conns, & &1.status) == [200, 200, 429, 200]
        for conn <- conns, conn.status == 200, do: Jason.decode!(conn.resp_body)["token"]
      end)

    agent = start_supervised!({Agent, fn -> [] end})
    u = System.unique_integer([:positive])
    state_dir = Path.join(ctx.dir, "state") |> tap(&File.mkdir_p!/1)

    {:ok, ex} =
      Mjolnir.Relay.QuotaExport.start_link(
        name: :"route_export_#{u}",
        quota: Mjolnir.Relay.Quota,
        names: %{build: :"rb_#{u}", io: :"ri_#{u}", out: :"ro_#{u}"},
        env_path: Path.join(ctx.dir, "relay.env"),
        state_dir: state_dir,
        period: :manual,
        final_deadline: 1,
        sink: {:fun, fn line -> Agent.update(agent, &[line | &1]) end}
      )

    Process.unlink(ex)
    on_exit(fn -> if Process.alive?(ex), do: GenServer.stop(ex, :normal) end)
    :ok = Mjolnir.Relay.QuotaExport.tick(ex)
    assert %{sent: 1} = Mjolnir.Relay.QuotaExport.settle(ex, 10_000)
    lines = agent |> Agent.get(& &1) |> Enum.reverse()

    {:ok, snapshot, _} =
      Enum.reduce(lines, {:ok, nil, Mjolnir.Relay.QuotaExport.Assembler.new()}, fn raw,
                                                                                   {_, _, acc} ->
        Mjolnir.Relay.QuotaExport.Assembler.feed(acc, String.trim_trailing(raw, "\n"))
      end)

    row = Enum.find(snapshot.owners, &(&1["owner"] == a.owner))

    assert Map.take(row, ~w(admitted ok failed cancelled refused_limited inflight)) ==
             %{
               "admitted" => 2,
               "ok" => 2,
               "failed" => 0,
               "cancelled" => 0,
               "refused_limited" => 1,
               "inflight" => 0
             }

    assert %{"admitted" => 1, "ok" => 1} = Enum.find(snapshot.owners, &(&1["owner"] == other))
    assert snapshot.complete["per_min"] == 2
    # No signing token in the export or the log.
    exported = Enum.join(lines)
    refute Enum.any?(tokens, &(String.contains?(exported, &1) or String.contains?(log, &1)))
  end

  # A second user on the same issuer key and JWKS strategy.
  defp user_token_for(_ctx, sub) do
    issuer = Process.get(:relay_router_issuer)

    Joken.generate_and_sign!(
      %{},
      %{"iss" => @issuer, "sub" => sub, "exp" => Joken.current_time() + 600},
      Joken.Signer.create("ES256", elem(JOSE.JWK.to_map(issuer), 1), %{"kid" => "A"})
    )
  end

  defp user_token(ctx) do
    {private, public} = issuer_key()
    Process.put(:relay_router_issuer, private)
    opts = JwksStrategy.init_opts(issuer: @issuer, auth_dir: ctx.dir)
    assert {:ok, _} = JwksCache.persist(%{"keys" => [public]}, opts)

    start_supervised!(
      {JwksStrategy,
       opts
       |> Keyword.put(:time_interval, 60_000)
       |> Keyword.put(:http_adapter, fn _ -> {:error, :econnrefused} end)}
    )

    Joken.generate_and_sign!(
      %{},
      %{"iss" => @issuer, "sub" => ctx.owner, "exp" => Joken.current_time() + 600},
      Joken.Signer.create("ES256", elem(JOSE.JWK.to_map(private), 1), %{"kid" => "A"})
    )
  end

  defp authed(_ctx, token, path, body) do
    conn(:post, path, Jason.encode!(body))
    |> Map.put(:remote_ip, {1, 2, 3, 4})
    |> put_req_header("content-type", "application/json")
    |> put_req_header("authorization", "Bearer " <> token)
  end

  defp issuer_key do
    private = JOSE.JWK.generate_key({:ec, :secp256r1})
    {_, public} = JOSE.JWK.to_public_map(private)
    {private, Map.merge(public, %{"kid" => "A", "alg" => "ES256", "use" => "sig"})}
  end

  defp restore(key, nil), do: Application.delete_env(:mjolnir, key)
  defp restore(key, value), do: Application.put_env(:mjolnir, key, value)
end

defmodule Mjolnir.API.RelayMintRouterTest.Observe do
  @behaviour Plug

  @impl true
  def init(parent), do: parent

  @impl true
  def call(conn, parent) do
    send(parent, {:dispatched, conn.request_path, conn.path_info})
    Mjolnir.API.Router.call(conn, Mjolnir.API.Router.init([]))
  end
end
