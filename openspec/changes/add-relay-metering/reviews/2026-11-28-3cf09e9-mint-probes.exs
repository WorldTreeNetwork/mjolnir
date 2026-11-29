ExUnit.start()
defmodule ReviewThrowingCurve do
  def ed25519_sign(_, _), do: throw(:review_throw)
end
defmodule ReviewFailingCurve do
  def ed25519_sign(_, _), do: raise("review injected crypto backend failure")
end
defmodule MintRereviewProbe do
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
  test "real negative clock initializes and refills across invalid and off intervals" do
    assert :sys.get_state(Quota).last == nil
    before = System.monotonic_time(:millisecond)
    assert before < 0
    e = Map.put(env(), "MJOLNIR_RELAY_MINT_FAIL_BURST", "1")
    {:ok, ticket} = Quota.checkout(e, "clock-owner")
    first = :sys.get_state(Quota).last
    assert first >= before and first <= System.monotonic_time(:millisecond)
    assert first < 0
    Quota.settle(ticket, :error)
    assert {:error, 429, "mint_attempt_limited"} = Quota.checkout(e, "clock-owner")
    assert :off = Quota.checkout(%{}, "clock-owner")
    assert {:error, 503, _} = Quota.checkout(Map.put(e, "MJOLNIR_RELAY_MAX_OWNERS", "4097"), "clock-owner")
    Process.sleep(650)
    assert {:ok, next} = Quota.checkout(e, "clock-owner")
    assert :sys.get_state(Quota).last > first
    Quota.settle(next, :ok)
    IO.puts("POSITIVE: real first sample #{first}; attempt refilled after 650ms")
  end
  test "scalar key refuses without leaking and thrown signer cleans surviving caller" do
    {c, o, _key, map} = fixture()
    File.write!(o[:key_path], "42")
    assert {:error, 503, _} = Mint.issue(c, "r", "p", %{}, o)
    assert :sys.get_state(Quota).global == 0
    File.write!(o[:key_path], Jason.encode!(map))
    old = :jose.curve25519_module()
    try do
      :jose.curve25519_module(ReviewThrowingCurve)
      assert catch_throw(Mint.issue(c, "r", "p", %{}, o)) == :review_throw
    after
      :jose.curve25519_module(old)
    end
    assert :sys.get_state(Quota).global == 0
    assert Process.get(:relay_mint_ticket) == nil
    assert :sys.get_state(Quota).owners[c.sub].attempt == 0
  end
end
