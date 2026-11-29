defmodule Mjolnir.Relay.Quota do
  @moduledoc false

  # Mint gates for phase A. Payload, pulls, and WebTransport admission are not
  # enforced here. `MJOLNIR_RELAY_LIMITS=true` without
  # `MJOLNIR_RELAY_LIMITS_PHASE=mint_iroh` refuses new mints, so a full-flag
  # process does not pretend those dimensions are metered. Unset limits stay off.
  use GenServer

  @required ~w(
    MJOLNIR_RELAY_MINT_PER_MIN
    MJOLNIR_RELAY_MINT_FAIL_PER_MIN
    MJOLNIR_RELAY_MINT_FAIL_BURST
    MJOLNIR_RELAY_MINT_INFLIGHT
    MJOLNIR_RELAY_MINT_INFLIGHT_GLOBAL
    MJOLNIR_RELAY_MAX_OWNERS
    MJOLNIR_RELAY_MAX_SESSIONS
    MJOLNIR_RELAY_MAX_PULLS
    MJOLNIR_RELAY_INGRESS_BPS
    MJOLNIR_RELAY_EGRESS_BPS
    MJOLNIR_RELAY_BURST_MS
    MJOLNIR_RELAY_ROOM_BREAKOUT
  )

  def start_link(opts \\ []) do
    GenServer.start_link(__MODULE__, %{owners: %{}, global: 0, config: nil}, Keyword.put_new(opts, :name, __MODULE__))
  end

  def checkout(env, owner, caller \\ self()) do
    case config(env) do
      :off -> :off
      {:error, status, code} -> {:error, status, code}
      {:ok, cfg} ->
        pid = ensure!()
        GenServer.call(pid, {:gate, owner, caller, now(), cfg})
    end
  end

  def settle(ticket, outcome) when is_reference(ticket) do
    if pid = Process.whereis(__MODULE__), do: GenServer.call(pid, {:settle, ticket, outcome})
    :ok
  end

  def settle(_, _), do: :ok

  def config(%{raw: raw}) when is_map(raw), do: config(raw)

  def config(%{limits: limits} = env) when is_binary(limits) or is_nil(limits) do
    classify(limits, env)
  end

  def config(map) when is_map(map) do
    classify(Map.get(map, "MJOLNIR_RELAY_LIMITS"), map)
  end

  defp classify(limits, map) do
    cond do
      limits != "true" -> :off
      Map.get(map, "MJOLNIR_RELAY_LIMITS_PHASE") != "mint_iroh" -> {:error, 503, "relay_unavailable"}
      true -> parse(map)
    end
  end

  def parse(map) do
    ints =
      Enum.reduce_while(@required, %{}, fn key, acc ->
        case Integer.parse(to_string(Map.get(map, key, ""))) do
          {n, ""} when n > 0 -> {:cont, Map.put(acc, key, n)}
          _ -> {:halt, :bad}
        end
      end)

    cond do
      ints == :bad -> {:error, 503, "relay_unavailable"}
      ints["MJOLNIR_RELAY_MAX_OWNERS"] > 4096 -> {:error, 503, "relay_unavailable"}
      burst_bytes(ints["MJOLNIR_RELAY_INGRESS_BPS"], ints["MJOLNIR_RELAY_BURST_MS"]) < 1 ->
        {:error, 503, "relay_unavailable"}
      burst_bytes(ints["MJOLNIR_RELAY_EGRESS_BPS"], ints["MJOLNIR_RELAY_BURST_MS"]) < 1 ->
        {:error, 503, "relay_unavailable"}
      true ->
        owners = ints["MJOLNIR_RELAY_MAX_OWNERS"]
        {:ok,
         %{
           per_min: ints["MJOLNIR_RELAY_MINT_PER_MIN"],
           fail_per_min: ints["MJOLNIR_RELAY_MINT_FAIL_PER_MIN"],
           fail_burst: ints["MJOLNIR_RELAY_MINT_FAIL_BURST"],
           inflight: ints["MJOLNIR_RELAY_MINT_INFLIGHT"],
           inflight_global: ints["MJOLNIR_RELAY_MINT_INFLIGHT_GLOBAL"],
           max_owners: owners
         }}
    end
  end

  defp burst_bytes(bps, ms) do
    div(bps * ms, 8000)
  end

  def decide(state, owner, now, cfg) do
    state = adopt(state, cfg, now)
    owner_count = map_size(state.owners)
    known = Map.has_key?(state.owners, owner)

    cond do
      not known and owner_count >= cfg.max_owners ->
        {{:error, 503, "relay_unavailable"}, state}

      true ->
        row = Map.get(state.owners, owner, fresh(cfg, now))
        row = refill(row, cfg, now)
        cond do
          row.success < 1 ->
            {{:error, 429, "mint_limited"}, put_row(state, owner, row)}

          row.attempt < 1 ->
            {{:error, 429, "mint_attempt_limited"}, put_row(state, owner, row)}

          row.inflight >= cfg.inflight or state.global >= cfg.inflight_global ->
            {{:error, 503, "mint_busy"}, put_row(state, owner, row)}

          true ->
            row = %{row | success: row.success - 1, attempt: row.attempt - 1, inflight: row.inflight + 1}
            {{:ok, row}, %{put_row(state, owner, row) | global: state.global + 1}}
        end
    end
  end

  def finish(state, owner, now, cfg, outcome) do
    row = refill(Map.fetch!(state.owners, owner), cfg, now)
    row =
      case outcome do
        :ok -> %{row | attempt: min(row.attempt_burst, row.attempt + 1)}
        :error -> %{row | success: min(row.success_burst, row.success + 1)}
        :cancel ->
          %{row | attempt: min(row.attempt_burst, row.attempt + 1), success: min(row.success_burst, row.success + 1)}
      end
    row = %{row | inflight: row.inflight - 1}
    {%{put_row(state, owner, row) | global: state.global - 1}, :ok}
  end

  defp fresh(cfg, now) do
    %{
      success: cfg.per_min,
      success_burst: cfg.per_min,
      success_rate: cfg.per_min,
      attempt: cfg.fail_burst,
      attempt_burst: cfg.fail_burst,
      attempt_rate: cfg.fail_per_min,
      inflight: 0,
      at: now
    }
  end

  defp adopt(state, cfg, now) do
    owners =
      Map.new(state.owners, fn {owner, row} ->
        {owner, clamp(refill(row, cfg, now), cfg)}
      end)

    %{state | owners: owners, config: cfg}
  end

  defp clamp(row, cfg) do
    %{row | success: min(row.success, cfg.per_min), success_burst: cfg.per_min, success_rate: cfg.per_min,
      attempt: min(row.attempt, cfg.fail_burst), attempt_burst: cfg.fail_burst, attempt_rate: cfg.fail_per_min}
  end

  defp refill(row, cfg, now) do
    elapsed = max(now - row.at, 0)
    %{
      row
      | success: min(row.success_burst, row.success + div(row.success_rate * elapsed, 60_000)),
        attempt: min(row.attempt_burst, row.attempt + div(row.attempt_rate * elapsed, 60_000)),
        at: now,
        success_burst: cfg.per_min,
        success_rate: cfg.per_min,
        attempt_burst: cfg.fail_burst,
        attempt_rate: cfg.fail_per_min
    }
  end

  defp put_row(state, owner, row), do: %{state | owners: Map.put(state.owners, owner, row)}

  defp now, do: System.monotonic_time(:millisecond)

  defp ensure! do
    case Process.whereis(__MODULE__) do
      pid when is_pid(pid) -> pid
      nil ->
        {:ok, pid} = start_link()
        pid
    end
  end

  @impl true
  def init(state), do: {:ok, Map.put(state, :open, %{})}

  @impl true
  def handle_call({:gate, owner, caller, now, cfg}, _from, state) do
    case decide(state, owner, now, cfg) do
      {{:ok, _row}, state} ->
        ref = Process.monitor(caller)
        ticket = make_ref()
        open = Map.put(state.open, ticket, %{ref: ref, owner: owner, cfg: cfg})
        {:reply, {:ok, ticket}, %{state | open: open}}

      {error, state} ->
        {:reply, error, state}
    end
  end

  def handle_call({:settle, ticket, outcome}, _from, state) do
    case Map.pop(state.open, ticket) do
      {nil, _} ->
        {:reply, :ok, state}

      {%{ref: ref, owner: owner, cfg: cfg}, open} ->
        Process.demonitor(ref, [:flush])
        {state, _} = finish(%{state | open: open}, owner, now(), cfg, outcome)
        {:reply, :ok, state}
    end
  end

  @impl true
  def handle_info({:DOWN, ref, :process, _, _}, state) do
    case Enum.find(state.open, fn {_ticket, row} -> row.ref == ref end) do
      {ticket, %{owner: owner, cfg: cfg}} ->
        {state, _} = finish(%{state | open: Map.delete(state.open, ticket)}, owner, now(), cfg, :cancel)
        {:noreply, state}

      nil ->
        {:noreply, state}
    end
  end
end
