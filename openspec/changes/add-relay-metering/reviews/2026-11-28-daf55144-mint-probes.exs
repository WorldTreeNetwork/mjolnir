ExUnit.start()
defmodule ReviewFailingCurve do
  def ed25519_sign(_, _), do: raise("review injected crypto backend failure")
end
defmodule MintReviewProbe do
  use ExUnit.Case, async: false
  alias Mjolnir.Relay.{Quota, Mint}
  def env do
    %{"MJOLNIR_RELAY_LIMITS" => "true", "MJOLNIR_RELAY_LIMITS_PHASE" => "mint_iroh"}
    |> Map.merge(Map.new(~w(MINT_PER_MIN MINT_FAIL_PER_MIN MINT_FAIL_BURST MINT_INFLIGHT MINT_INFLIGHT_GLOBAL MAX_OWNERS MAX_SESSIONS MAX_PULLS INGRESS_BPS EGRESS_BPS BURST_MS ROOM_BREAKOUT), &{"MJOLNIR_RELAY_" <> &1, "120"}))
    |> Map.merge(%{"MJOLNIR_RELAY_MINT_INFLIGHT" => "4", "MJOLNIR_RELAY_MINT_INFLIGHT_GLOBAL" => "32", "MJOLNIR_RELAY_BURST_MS" => "8000"})
  end
  setup do
    if pid = Process.whereis(Quota), do: GenServer.stop(pid)
    {:ok, pid} = Quota.start_link()
    Process.unlink(pid)
    on_exit(fn -> if Process.alive?(pid), do: GenServer.stop(pid) end)
    :ok
  end
  test "fractional credit is lost on every 250ms observation including another owner" do
    {:ok, cfg} = Quota.config(env())
    cfg = %{cfg | per_min: 1}
    {{:ok, _}, s} = Quota.decide(%{owners: %{}, global: 0, config: nil}, "a", 0, cfg)
    {s, :ok} = Quota.finish(s, "a", 0, cfg, :ok)
    s = Enum.reduce(1..240, s, fn n, s -> {_, s} = Quota.decide(s, "b", n * 250, cfg); s end)
    assert s.owners["a"].success == 0
    IO.puts("DEFECT fractional: after 60 seconds at 1/min, owner a still has 0 tokens")
  end
  test "real concurrent reservations obey 4 owner and 32 global and settle once" do
    parent = self()
    children = for i <- 1..64 do
      spawn(fn -> r = Quota.checkout(env(), "owner#{rem(i, 8)}"); send(parent, {self(), r}); receive do :finish -> if match?({:ok, _}, r), do: Quota.settle(elem(r, 1), :ok) end end)
    end
    results = for _ <- children do receive do {p, r} -> {p, r} after 3000 -> flunk("timeout") end end
    assert Enum.count(results, fn {_, r} -> match?({:ok, _}, r) end) == 32
    s = :sys.get_state(Quota)
    assert s.global == 32
    assert Enum.all?(s.owners, fn {_, r} -> r.inflight == 4 end)
    Enum.each(children, &send(&1, :finish))
    Process.sleep(100)
    assert :sys.get_state(Quota).global == 0
    Enum.each(results, fn {_, r} -> if match?({:ok, _}, r), do: Quota.settle(elem(r, 1), :error) end)
    assert :sys.get_state(Quota).global == 0
  end
  test "monitored caller death wrongly refunds attempts" do
    parent = self()
    p = spawn(fn -> send(parent, Quota.checkout(env(), "a")); receive do :hold -> :ok end end)
    assert_receive {:ok, _}
    Process.exit(p, :kill)
    Process.sleep(50)
    s = :sys.get_state(Quota)
    assert s.global == 0
    assert s.owners["a"].attempt == 120
    IO.puts("DEFECT cancellation: attempt refunded to 120, expected 119")
  end
  test "old ticket restores obsolete capacity on settlement" do
    e = env()
    {:ok, a} = Quota.checkout(e, "a")
    small = Map.put(e, "MJOLNIR_RELAY_MINT_FAIL_BURST", "1")
    {:ok, b} = Quota.checkout(small, "a")
    Quota.settle(a, :ok)
    s = :sys.get_state(Quota)
    assert s.config.fail_burst == 1
    assert s.owners["a"].attempt_burst == 120
    Quota.settle(b, :error)
    IO.puts("DEFECT transition: old success settlement resets attempt capacity to 120 under current capacity 1")
  end
  test "live timer refill and off invalid retained state" do
    e = Map.put(env(), "MJOLNIR_RELAY_MINT_FAIL_BURST", "1")
    {:ok, t} = Quota.checkout(e, "a")
    Quota.settle(t, :error)
    assert {:error, 429, "mint_attempt_limited"} = Quota.checkout(e, "a")
    assert :off = Quota.checkout(%{}, "a")
    assert {:error, 503, _} = Quota.checkout(Map.put(e, "MJOLNIR_RELAY_MAX_OWNERS", "4097"), "a")
    Process.sleep(550)
    assert {:ok, t} = Quota.checkout(e, "a")
    Quota.settle(t, :ok)
    assert map_size(:sys.get_state(Quota).owners) == 1
  end
  def fixture do
    dir = Path.join(System.tmp_dir!(), "mint-review-#{System.unique_integer([:positive])}")
    File.mkdir_p!(dir)
    File.chmod!(dir, 0o700)
    key = JOSE.JWK.generate_key({:okp, :Ed25519}) |> JOSE.JWK.merge(%{"kid" => "review"})
    {_, map} = JOSE.JWK.to_map(key)
    map = Map.put(map, "alg", "EdDSA")
    path = Path.join(dir, "key.jwk")
    File.write!(path, Jason.encode!(map))
    File.chmod!(path, 0o600)
    ep = Path.join(dir, "relay.env")
    e = env() |> Map.put("MJOLNIR_RELAY_MINT_FAIL_BURST", "2") |> Map.merge(%{"MJOLNIR_RELAY_ENABLED" => "true", "MJOLNIR_RELAY_HOST" => "relay.test"})
    File.write!(ep, Enum.map_join(e, "\n", fn {k,v} -> k <> "=" <> v end))
    owner = Mjolnir.Deploy.Owner.encode(:binary.copy(<<17>>, 32))
    on_exit(fn -> File.rm_rf!(dir) end)
    {%{kind: :user, sub: owner, scopes: "relay:join"}, [env_path: ep, key_path: path, uid: File.stat!(path).uid], key, map}
  end
  test "real mint signatures and errors consume the correct buckets" do
    {c, o, key, map} = fixture()
    assert {:ok, result} = Mint.issue(c, "r", "p", %{}, o)
    assert {true, _, _} = JOSE.JWT.verify_strict(key, ["EdDSA"], result.token)
    assert :sys.get_state(Quota).owners[c.sub].success == 119
    File.write!(o[:key_path], Jason.encode!(Map.delete(map, "d")))
    assert {:error, 503, _} = Mint.issue(c, "r", "p", %{}, o)
    File.write!(o[:key_path], Jason.encode!(map))
    old_backend = :jose.curve25519_module()
    try do
      :jose.curve25519_module(ReviewFailingCurve)
      assert {:error, 503, _} = Mint.issue(c, "r", "p", %{}, o)
    after
      :jose.curve25519_module(old_backend)
    end
    assert {:error, 429, "mint_attempt_limited"} = Mint.issue(c, "r", "p", %{}, o)
    s = :sys.get_state(Quota)
    assert s.global == 0
    assert s.owners[c.sub].success == 119
    assert s.owners[c.sub].attempt == 0
  end
  test "real key JSON shape exception leaks reservation while caller lives" do
    {c, o, _, _} = fixture()
    File.write!(o[:key_path], "42")
    assert_raise FunctionClauseError, fn -> Mint.issue(c, "r", "p", %{}, o) end
    assert :sys.get_state(Quota).global == 1
    assert is_reference(Process.get(:relay_mint_ticket))
    IO.puts("DEFECT exception: real Mint.issue with JSON scalar key leaves global inflight=1 in surviving caller")
  end
  test "lazy server linked to first request dies with it and resets retained state" do
    GenServer.stop(Process.whereis(Quota))
    parent = self()
    p = spawn(fn -> send(parent, {:first, Quota.checkout(env(), "a"), Process.whereis(Quota)}); receive do :hold -> :ok end end)
    assert_receive {:first, {:ok, _}, server}
    ref = Process.monitor(server)
    Process.exit(p, :kill)
    assert_receive {:DOWN, ^ref, :process, ^server, :killed}
    assert Process.whereis(Quota) == nil
    IO.puts("DEFECT lifecycle: killing first requester kills the global quota server")
  end
  test "real mint preserves early errors, bare flag refuses, owner cap does not evict" do
    {c, o, _, _} = fixture()
    File.write!(o[:env_path], "MJOLNIR_RELAY_ENABLED=true\nMJOLNIR_RELAY_HOST=relay.test\nMJOLNIR_RELAY_LIMITS=true\n")
    assert {:error, 403, "forbidden"} = Mint.issue(%{c | scopes: ""}, "r", "p", %{}, o)
    assert {:error, 400, "bad_segment"} = Mint.issue(c, "bad/room", "p", %{}, o)
    assert {:error, 403, "forbidden"} = Mint.issue(%{c | sub: "invalid"}, "r", "p", %{}, o)
    assert {:error, 503, "relay_unavailable"} = Mint.issue(c, "r", "p", %{}, o)
    assert :sys.get_state(Quota).global == 0
    assert :sys.get_state(Quota).owners == %{}
    e = Map.put(env(), "MJOLNIR_RELAY_MAX_OWNERS", "1")
    {:ok, t} = Quota.checkout(e, "a")
    Quota.settle(t, :ok)
    assert {:error, 503, _} = Quota.checkout(e, "b")
    assert Map.keys(:sys.get_state(Quota).owners) == ["a"]
    for bad <- ["0", "-1", "1.5", "oops", ""] do
      assert {:error, 503, _} = Quota.config(Map.put(e, "MJOLNIR_RELAY_MINT_PER_MIN", bad))
    end
  end
  test "queued old observation moves time backwards and duplicates credit" do
    {:ok, c} = Quota.config(env())
    c = %{c | per_min: 60}
    {{:ok, _}, s} = Quota.decide(%{owners: %{}, global: 0, config: nil}, "a", 1000, c)
    {s, _} = Quota.finish(s, "a", 2000, c, :ok)
    {{:ok, _}, s} = Quota.decide(s, "a", 1000, c)
    assert s.owners["a"].at == 1000
    {s, _} = Quota.finish(s, "a", 2000, c, :ok)
    assert s.owners["a"].success == 60
    IO.puts("DEFECT time: queued checkout timestamp 1000 after completion at 2000 recredits same second")
  end

end
