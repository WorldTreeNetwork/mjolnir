defmodule Mjolnir.Relay.QuotaRepairTest do
  use ExUnit.Case, async: false

  alias Mjolnir.Relay.Quota

  setup do
    pid = Process.whereis(Quota)
    assert is_pid(pid)

    on_exit(fn ->
      if Process.alive?(pid), do: Quota.clear_clock()
    end)

    :ok
  end

  defp env(overrides \\ %{}) do
    %{
      "MJOLNIR_RELAY_LIMITS" => "true",
      "MJOLNIR_RELAY_LIMITS_PHASE" => "mint_iroh",
      "MJOLNIR_RELAY_MINT_PER_MIN" => "120",
      "MJOLNIR_RELAY_MINT_FAIL_PER_MIN" => "60",
      "MJOLNIR_RELAY_MINT_FAIL_BURST" => "120",
      "MJOLNIR_RELAY_MINT_INFLIGHT" => "4",
      "MJOLNIR_RELAY_MINT_INFLIGHT_GLOBAL" => "32",
      "MJOLNIR_RELAY_MAX_OWNERS" => "4096",
      "MJOLNIR_RELAY_MAX_SESSIONS" => "64",
      "MJOLNIR_RELAY_MAX_PULLS" => "48",
      "MJOLNIR_RELAY_INGRESS_BPS" => "32000000",
      "MJOLNIR_RELAY_EGRESS_BPS" => "64000000",
      "MJOLNIR_RELAY_BURST_MS" => "2000",
      "MJOLNIR_RELAY_ROOM_BREAKOUT" => "64"
    }
    |> Map.merge(overrides)
  end

  test "fractional credit survives 250ms observations of another owner" do
    {:ok, cfg} = Quota.config(Map.put(env(), "MJOLNIR_RELAY_MINT_PER_MIN", "1"))
    cfg = %{cfg | per_min: 1}
    {{:ok, _}, state} = Quota.decide(%{owners: %{}, global: 0, config: nil}, "a", 0, cfg)
    {state, :ok} = Quota.finish(state, "a", 0, cfg, :ok)

    state =
      Enum.reduce(1..240, state, fn n, state ->
        {_, state} = Quota.decide(state, "b", n * 250, cfg)
        state
      end)

    assert {:ok, _} = elem(Quota.decide(state, "a", 60_000, cfg), 0)
  end

  test "a later gate cannot move an account clock backwards" do
    {:ok, cfg} = Quota.config(env())
    cfg = %{cfg | per_min: 60}
    {{:ok, _}, state} = Quota.decide(%{owners: %{}, global: 0, config: nil}, "a", 1_000, cfg)
    {state, _} = Quota.finish(state, "a", 2_000, cfg, :ok)
    {{:ok, _}, state} = Quota.decide(state, "a", 1_000, cfg)
    assert state.owners["a"].at == 2_000
    {state, _} = Quota.finish(state, "a", 2_000, cfg, :ok)
    assert state.owners["a"].success < 60
  end

  test "settlement uses the current policy, not the ticket that was admitted" do
    {:ok, ticket} = Quota.checkout(env(), "policy-owner")
    small = Map.put(env(), "MJOLNIR_RELAY_MINT_FAIL_BURST", "1")
    {:ok, later} = Quota.checkout(small, "policy-owner")
    Quota.settle(ticket, :ok)
    state = :sys.get_state(Quota)
    assert state.config.fail_burst == 1
    assert state.owners["policy-owner"].attempt_burst == 1
    assert state.owners["policy-owner"].attempt <= 1
    Quota.settle(later, :error)
  end

  test "caller death spends the attempt and does not kill the quota server" do
    server = Process.whereis(Quota)
    ref = Process.monitor(server)
    parent = self()

    caller =
      spawn(fn ->
        send(parent, Quota.checkout(env(), "death-owner"))
        receive do: (:hold -> :ok)
      end)

    assert_receive {:ok, _ticket}
    Process.exit(caller, :kill)
    refute_receive {:DOWN, ^ref, :process, ^server, _}, 200
    assert Process.whereis(Quota) == server

    state = :sys.get_state(Quota)
    assert state.global == 0
    assert state.owners["death-owner"].attempt == 119
    assert state.owners["death-owner"].success == 120
  end

  test "concurrent checkouts admit 32 and a repeated settle does not move the count" do
    parent = self()

    children =
      for i <- 1..64 do
        spawn(fn ->
          result = Quota.checkout(env(), "owner#{rem(i, 8)}")
          send(parent, {self(), result})

          receive do
            :finish -> if match?({:ok, _}, result), do: Quota.settle(elem(result, 1), :ok)
          end
        end)
      end

    results =
      for _ <- children do
        receive do
          {pid, result} -> {pid, result}
        after
          3_000 -> flunk("timeout")
        end
      end

    try do
      assert Enum.count(results, fn {_, result} -> match?({:ok, _}, result) end) == 32
      state = :sys.get_state(Quota)
      assert state.global == 32

      assert Enum.all?(0..7, fn i -> state.owners["owner#{i}"].inflight == 4 end)
    after
      Enum.each(children, &send(&1, :finish))
      Process.sleep(100)

      Enum.each(results, fn {_, result} ->
        if match?({:ok, _}, result), do: Quota.settle(elem(result, 1), :error)
      end)
    end

    assert :sys.get_state(Quota).global == 0
  end

  test "off and invalid config keep the last row and a later window refills" do
    limited = Map.put(env(), "MJOLNIR_RELAY_MINT_FAIL_BURST", "1")
    {:ok, ticket} = Quota.checkout(limited, "retain-owner")
    Quota.settle(ticket, :error)
    assert {:error, 429, "mint_attempt_limited"} = Quota.checkout(limited, "retain-owner")
    assert :off = Quota.checkout(%{}, "retain-owner")

    assert {:error, 503, "relay_unavailable"} =
             Quota.checkout(Map.put(limited, "MJOLNIR_RELAY_MAX_OWNERS", "4097"), "retain-owner")

    Quota.observe(:sys.get_state(Quota).last + 1_000)

    assert {:ok, ticket} = Quota.checkout(limited, "retain-owner")
    Quota.settle(ticket, :ok)
    assert Map.has_key?(:sys.get_state(Quota).owners, "retain-owner")
  end

  test "a fresh gate stamps the real monotonic clock, including a negative one" do
    Quota.clear_clock()
    before = System.monotonic_time(:millisecond)
    {:ok, ticket} = Quota.checkout(env(), "clock-owner")
    after_ms = System.monotonic_time(:millisecond)
    last = :sys.get_state(Quota).last
    assert is_integer(last)
    assert last >= before and last <= after_ms
    Quota.settle(ticket, :ok)

    if after_ms < 0 do
      assert last < 0
    end
  end

  test "a negative injected clock refills and clear_clock returns to the real clock" do
    Quota.clear_clock()
    Quota.observe(-2_000_000)
    limited =
      env()
      |> Map.put("MJOLNIR_RELAY_MINT_FAIL_BURST", "1")
      |> Map.put("MJOLNIR_RELAY_MINT_FAIL_PER_MIN", "120")

    {:ok, ticket} = Quota.checkout(limited, "neg-owner")
    Quota.settle(ticket, :error)
    assert {:error, 429, "mint_attempt_limited"} = Quota.checkout(limited, "neg-owner")
    assert :sys.get_state(Quota).last == -2_000_000

    Quota.observe(-2_000_000 + 600)
    assert {:ok, ticket} = Quota.checkout(limited, "neg-owner")
    Quota.settle(ticket, :ok)
    assert :sys.get_state(Quota).last == -2_000_000 + 600

    Quota.clear_clock()
    before = System.monotonic_time(:millisecond)
    {:ok, ticket} = Quota.checkout(limited, "neg-owner")
    after_ms = System.monotonic_time(:millisecond)
    last = :sys.get_state(Quota).last
    assert last >= before and last <= after_ms
    Quota.settle(ticket, :ok)
  end

  test "a real wait refills an attempt across off and invalid config" do
    Quota.clear_clock()
    limited =
      env()
      |> Map.put("MJOLNIR_RELAY_MINT_FAIL_BURST", "1")
      |> Map.put("MJOLNIR_RELAY_MINT_FAIL_PER_MIN", "120")

    {:ok, ticket} = Quota.checkout(limited, "timer-owner")
    Quota.settle(ticket, :error)
    assert {:error, 429, "mint_attempt_limited"} = Quota.checkout(limited, "timer-owner")
    assert :off = Quota.checkout(%{}, "timer-owner")

    assert {:error, 503, "relay_unavailable"} =
             Quota.checkout(Map.put(limited, "MJOLNIR_RELAY_MAX_OWNERS", "4097"), "timer-owner")

    Process.sleep(650)

    assert {:ok, ticket} = Quota.checkout(limited, "timer-owner")
    Quota.settle(ticket, :ok)
    assert Map.has_key?(:sys.get_state(Quota).owners, "timer-owner")
    assert :sys.get_state(Quota).last != 0
  end
end
