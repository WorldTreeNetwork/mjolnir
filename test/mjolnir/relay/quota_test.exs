defmodule Mjolnir.Relay.QuotaTest do
  use ExUnit.Case, async: true

  alias Mjolnir.Relay.Quota

  defp cfg(overrides \\ %{}) do
    %{
      per_min: 2,
      fail_per_min: 60,
      fail_burst: 2,
      inflight: 1,
      inflight_global: 2,
      max_owners: 2
    }
    |> Map.merge(overrides)
  end

  defp blank, do: %{owners: %{}, global: 0, config: nil}

  test "limits off is not a bucket" do
    assert Quota.config(%{}) == :off
    assert Quota.config(%{"MJOLNIR_RELAY_LIMITS" => "false"}) == :off
  end

  test "full flag without the phase refuses instead of skipping payload" do
    assert Quota.config(%{"MJOLNIR_RELAY_LIMITS" => "true"}) == {:error, 503, "relay_unavailable"}
  end

  test "owner cap 0 and 4097 are refused and 1 and 4096 parse" do
    base = phase_map()
    assert {:ok, _} = Quota.parse(Map.put(base, "MJOLNIR_RELAY_MAX_OWNERS", "1"))
    assert {:ok, _} = Quota.parse(Map.put(base, "MJOLNIR_RELAY_MAX_OWNERS", "4096"))
    assert Quota.parse(Map.put(base, "MJOLNIR_RELAY_MAX_OWNERS", "0")) == {:error, 503, "relay_unavailable"}
    assert Quota.parse(Map.put(base, "MJOLNIR_RELAY_MAX_OWNERS", "4097")) == {:error, 503, "relay_unavailable"}
  end

  test "success, attempt, and inflight are taken together and refunded once" do
    c = cfg()
    {{:ok, _}, held} = Quota.decide(blank(), "a", 0, c)
    {{:error, 503, "mint_busy"}, _} = Quota.decide(held, "a", 0, c)
    {released, :ok} = Quota.finish(held, "a", 0, c, :error)
    {{:ok, _}, again} = Quota.decide(released, "a", 0, c)
    {done, :ok} = Quota.finish(again, "a", 0, c, :ok)
    row = done.owners["a"]
    assert row.success == 1
    assert row.attempt == 1
    assert row.inflight == 0
    assert done.global == 0
  end

  test "a second owner is refused at the cap and the first row stays" do
    c = cfg(%{max_owners: 1, inflight: 4})
    {{:ok, _}, held} = Quota.decide(blank(), "a", 0, c)
    assert {{:error, 503, "relay_unavailable"}, _} = Quota.decide(held, "b", 0, c)
    assert Map.has_key?(held.owners, "a")
  end

  test "a lower rate clamps residue and does not grant a fresh burst" do
    c = cfg(%{per_min: 2, fail_burst: 2, inflight: 4})
    {{:ok, _}, once} = Quota.decide(blank(), "a", 0, c)
    {{:ok, _}, held} = Quota.decide(once, "a", 0, c)
    slower = cfg(%{per_min: 1, fail_burst: 1})
    {{:error, 429, "mint_limited"}, next} = Quota.decide(held, "a", 0, slower)
    assert next.owners["a"].success == 0
  end

  defp phase_map do
    %{
      "MJOLNIR_RELAY_LIMITS" => "true",
      "MJOLNIR_RELAY_LIMITS_PHASE" => "mint_iroh",
      "MJOLNIR_RELAY_MINT_PER_MIN" => "120",
      "MJOLNIR_RELAY_MINT_FAIL_PER_MIN" => "60",
      "MJOLNIR_RELAY_MINT_FAIL_BURST" => "10",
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
  end
end
