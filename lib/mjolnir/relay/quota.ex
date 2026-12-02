defmodule Mjolnir.Relay.Quota do
  @moduledoc false

  # Mint gates for the `mint_iroh` and `owner_book` phases. `mint_iroh` also
  # caps Iroh sessions in the relay process. `owner_book` is the relay's owner
  # book on both transports; the mint accepts exactly the configurations the
  # relay accepts for it (sessions 1..64, pulls 1..u32::MAX, room breakout
  # 64, every number and burst within u64) and gates mints the same way. Snapshot export is not
  # part of either phase. `MJOLNIR_RELAY_LIMITS=true` with any other phase
  # refuses new mints. Unset limits stay off. The server is supervised with
  # the application. A request does not start it and cannot take it down.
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

  @doc "The owner-table ceiling both configuration paths enforce."
  def max_owners, do: 4096

  def child_spec(opts) do
    %{
      id: __MODULE__,
      start: {__MODULE__, :start_link, [opts]},
      restart: :permanent,
      type: :worker
    }
  end

  def start_link(opts \\ []) do
    {nonce_fun, opts} = Keyword.pop(opts, :nonce_fun, &strong_nonce/0)

    GenServer.start_link(
      __MODULE__,
      %{
        owners: %{},
        global: 0,
        config: nil,
        open: %{},
        clock: nil,
        last: nil,
        nonce_fun: nonce_fun
      },
      Keyword.put_new(opts, :name, __MODULE__)
    )
  end

  defp strong_nonce, do: :crypto.strong_rand_bytes(16)

  def checkout(env, owner, caller \\ self()) do
    case config(env) do
      :off ->
        :off

      {:error, status, code} ->
        {:error, status, code}

      {:ok, cfg} ->
        case Process.whereis(__MODULE__) do
          pid when is_pid(pid) -> GenServer.call(pid, {:gate, owner, caller, cfg})
          nil -> {:error, 503, "relay_unavailable"}
        end
    end
  end

  def settle(ticket, outcome) when is_reference(ticket) do
    if pid = Process.whereis(__MODULE__), do: GenServer.call(pid, {:settle, ticket, outcome})
    :ok
  end

  def settle(_, _), do: :ok

  @doc false
  def observe(now) when is_integer(now) do
    GenServer.call(__MODULE__, {:observe, now})
  end

  @doc false
  def clear_clock do
    if pid = Process.whereis(__MODULE__), do: GenServer.call(pid, :clear_clock)
    :ok
  end

  def config(%{raw: raw}) when is_map(raw), do: config(raw)

  def config(%{limits: limits} = env) when is_binary(limits) or is_nil(limits) do
    classify(limits, env)
  end

  def config(map) when is_map(map) do
    classify(Map.get(map, "MJOLNIR_RELAY_LIMITS"), map)
  end

  defp classify(limits, map) do
    cond do
      limits != "true" ->
        :off

      Map.get(map, "MJOLNIR_RELAY_LIMITS_PHASE") == "mint_iroh" ->
        parse(map)

      Map.get(map, "MJOLNIR_RELAY_LIMITS_PHASE") == "owner_book" ->
        parse_owner_book(map)

      true ->
        {:error, 503, "relay_unavailable"}
    end
  end

  @u64_max 18_446_744_073_709_551_615
  # The relay's pull counter is a u32 (`admission::MAX_PULLS`).
  @max_pulls 4_294_967_295

  # Same refusals as the relay's `Limits::owner_book_from`.
  def parse_owner_book(map) do
    with {:ok, cfg} <- parse(map),
         %{} = ints <- ints(map),
         true <- Enum.all?(ints, fn {_key, n} -> n <= @u64_max end),
         true <- ints["MJOLNIR_RELAY_MAX_SESSIONS"] in 1..64,
         true <- ints["MJOLNIR_RELAY_MAX_PULLS"] <= @max_pulls,
         true <- ints["MJOLNIR_RELAY_ROOM_BREAKOUT"] == 64,
         true <-
           burst_bytes(ints["MJOLNIR_RELAY_INGRESS_BPS"], ints["MJOLNIR_RELAY_BURST_MS"]) <=
             @u64_max,
         true <-
           burst_bytes(ints["MJOLNIR_RELAY_EGRESS_BPS"], ints["MJOLNIR_RELAY_BURST_MS"]) <=
             @u64_max do
      {:ok, cfg}
    else
      _ -> {:error, 503, "relay_unavailable"}
    end
  end

  defp ints(map) do
    Enum.reduce_while(@required, %{}, fn key, acc ->
      case Integer.parse(to_string(Map.get(map, key, ""))) do
        {n, ""} when n > 0 -> {:cont, Map.put(acc, key, n)}
        _ -> {:halt, :bad}
      end
    end)
  end

  def parse(map) do
    ints = ints(map)

    cond do
      ints == :bad ->
        {:error, 503, "relay_unavailable"}

      ints["MJOLNIR_RELAY_MAX_OWNERS"] > 4096 ->
        {:error, 503, "relay_unavailable"}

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
        {{:error, 503, "relay_unavailable"}, bump(state, :refused_owner_table_full)}

      true ->
        row = Map.get(state.owners, owner, fresh(cfg, now))
        row = refill(row, now)

        cond do
          row.success < 1 ->
            {{:error, 429, "mint_limited"}, put_row(state, owner, bump(row, :refused_limited))}

          row.attempt < 1 ->
            {{:error, 429, "mint_attempt_limited"},
             put_row(state, owner, bump(row, :refused_attempt))}

          row.inflight >= cfg.inflight or state.global >= cfg.inflight_global ->
            {{:error, 503, "mint_busy"}, put_row(state, owner, bump(row, :refused_busy))}

          true ->
            row = %{
              row
              | success: row.success - 1,
                attempt: row.attempt - 1,
                inflight: row.inflight + 1
            }

            row = bump(row, :admitted)

            {{:ok, row}, %{put_row(state, owner, row) | global: state.global + 1}}
        end
    end
  end

  def finish(state, owner, now, cfg, outcome) do
    state = adopt(state, cfg, now)

    case state.owners do
      %{^owner => row} ->
        row = refill(row, now)
        row = apply_outcome(row, outcome)
        row = %{row | inflight: max(row.inflight - 1, 0)}
        {%{put_row(state, owner, row) | global: max(state.global - 1, 0)}, :ok}

      _ ->
        {state, :ok}
    end
  end

  defp apply_outcome(row, :ok) do
    bump(%{row | attempt: min(row.attempt_burst, row.attempt + 1)}, :ok)
  end

  defp apply_outcome(row, :error) do
    bump(%{row | success: min(row.success_burst, row.success + 1)}, :failed)
  end

  defp apply_outcome(row, :cancel) do
    bump(%{row | success: min(row.success_burst, row.success + 1)}, :cancelled)
  end

  # Cumulative counters for the snapshot. They never feed a decision. A row or
  # state built without them (older callers, tests) starts them at zero.
  defp bump(map, key), do: Map.update(map, key, 1, &(&1 + 1))

  defp fresh(cfg, now) do
    %{
      success: cfg.per_min,
      success_burst: cfg.per_min,
      success_rate: cfg.per_min,
      success_numer: 0,
      attempt: cfg.fail_burst,
      attempt_burst: cfg.fail_burst,
      attempt_rate: cfg.fail_per_min,
      attempt_numer: 0,
      inflight: 0,
      at: now,
      admitted: 0,
      ok: 0,
      failed: 0,
      cancelled: 0,
      refused_limited: 0,
      refused_attempt: 0,
      refused_busy: 0
    }
  end

  defp adopt(state, cfg, now) do
    if state.config == cfg do
      state
    else
      owners =
        Map.new(state.owners, fn {owner, row} ->
          {owner, clamp(refill(row, now), cfg)}
        end)

      %{state | owners: owners, config: cfg}
    end
  end

  defp clamp(row, cfg) do
    %{
      row
      | success: min(row.success, cfg.per_min),
        success_burst: cfg.per_min,
        success_rate: cfg.per_min,
        attempt: min(row.attempt, cfg.fail_burst),
        attempt_burst: cfg.fail_burst,
        attempt_rate: cfg.fail_per_min
    }
  end

  defp refill(row, now) do
    now = max(now, row.at)
    elapsed = now - row.at
    success_numer = row.success_numer + row.success_rate * elapsed
    attempt_numer = row.attempt_numer + row.attempt_rate * elapsed

    %{
      row
      | success: min(row.success_burst, row.success + div(success_numer, 60_000)),
        attempt: min(row.attempt_burst, row.attempt + div(attempt_numer, 60_000)),
        success_numer: rem(success_numer, 60_000),
        attempt_numer: rem(attempt_numer, 60_000),
        at: now
    }
  end

  defp put_row(state, owner, row), do: %{state | owners: Map.put(state.owners, owner, row)}

  @doc """
  A consistent copy for the snapshot, taken in one call. Every row is refilled
  to now at the rates it last adopted and, when `cfg` (the policy captured for
  this snapshot) differs from the adopted one, clamped to `cfg`: exactly what
  `adopt/3` would do at the next mint. The result is a temporary copy; no row
  is stored back and no decision changes. No IO.

  Snapshot identity lives here, with the accounts it describes: a 128-bit
  `process_nonce` drawn once per incarnation from `:crypto.strong_rand_bytes/1`
  (lowercase hex), and a `snapshot_id` taken from a counter of this
  incarnation with each copy. An exporter restart keeps both, so the same
  nonce always names one cumulative counter space and no id repeats within it.
  If the draw fails, `process_nonce` is latched `:failed` for the incarnation:
  every copy is refused (`{:error, :nonce_unavailable}`), and mint decisions
  are unaffected. Returns `{:ok, copy}` or `{:error, reason}`.
  """
  def export_copy(server \\ __MODULE__, cfg, timeout) do
    GenServer.call(server, {:export_copy, cfg}, timeout)
  end

  @doc false
  def set_next_snapshot_id(server, id),
    do: :sys.replace_state(server, &%{&1 | next_snapshot_id: id})

  @export_fields ~w(admitted ok failed cancelled refused_limited refused_attempt refused_busy
                    inflight success success_burst success_numer attempt attempt_burst attempt_numer)a

  @record_bytes 32 + 8 * length(@export_fields)
  @u64 0x1_0000_0000_0000_0000

  @doc "Export field order inside a copy record."
  def export_fields, do: @export_fields

  @doc "Bytes per copy record: a 32-byte owner id and #{length(@export_fields)} big-endian u64 fields."
  def record_bytes, do: @record_bytes

  defp u64?(n), do: is_integer(n) and n >= 0 and n < @u64

  # One fixed record per canonical owner, appended in place with a single
  # binary construction; the refilled and clamped values are computed as
  # locals (`export_values/3`), so no row map, list or tuple is built per row.
  # A key that is not a canonical 32-byte base58 id is only counted: its
  # length is checked before it is decoded, so an oversized key costs
  # nothing. A counter outside u64 marks the copy as overflowed (the whole
  # snapshot fails), never saturated.
  defp pack_record(owner, row, now, policy, {bin, bad, overflow}) do
    with {:ok, raw} <- canonical_id(owner),
         {:ok, s, sb, sn, a, ab, an} <- export_values(row, now, policy),
         ad = Map.get(row, :admitted, 0),
         ok = Map.get(row, :ok, 0),
         fa = Map.get(row, :failed, 0),
         ca = Map.get(row, :cancelled, 0),
         rl = Map.get(row, :refused_limited, 0),
         ra = Map.get(row, :refused_attempt, 0),
         rb = Map.get(row, :refused_busy, 0),
         inf = Map.get(row, :inflight, 0),
         true <-
           u64?(ad) and u64?(ok) and u64?(fa) and u64?(ca) and u64?(rl) and u64?(ra) and
             u64?(rb) and u64?(inf) and u64?(s) and u64?(sb) and u64?(sn) and u64?(a) and
             u64?(ab) and u64?(an) do
      {<<bin::binary, raw::binary, ad::64, ok::64, fa::64, ca::64, rl::64, ra::64, rb::64,
         inf::64, s::64, sb::64, sn::64, a::64, ab::64, an::64>>, bad, overflow}
    else
      :error -> {bin, bad + 1, overflow}
      _ -> {bin, bad, true}
    end
  end

  @doc false
  # The success and attempt buckets exactly as `refill/2` then (when the
  # captured policy differs from the adopted one) `clamp/2` would leave them.
  def export_values(row, now, policy) do
    now = max(now, row.at)
    elapsed = now - row.at
    success_numer = row.success_numer + row.success_rate * elapsed
    attempt_numer = row.attempt_numer + row.attempt_rate * elapsed
    success = min(row.success_burst, row.success + div(success_numer, 60_000))
    attempt = min(row.attempt_burst, row.attempt + div(attempt_numer, 60_000))
    sn = rem(success_numer, 60_000)
    an = rem(attempt_numer, 60_000)

    case policy do
      nil ->
        {:ok, success, row.success_burst, sn, attempt, row.attempt_burst, an}

      cfg ->
        {:ok, min(success, cfg.per_min), cfg.per_min, sn, min(attempt, cfg.fail_burst),
         cfg.fail_burst, an}
    end
  end

  @doc false
  # Reference for tests: the same values through the map-building path.
  def export_values_reference(row, now, policy) do
    r = refill(row, now)
    r = if policy, do: clamp(r, policy), else: r

    {:ok, r.success, r.success_burst, r.success_numer, r.attempt, r.attempt_burst,
     r.attempt_numer}
  end

  defp canonical_id(owner) when is_binary(owner) and byte_size(owner) in 32..44 do
    with {:ok, raw} <- Mjolnir.Base58.decode(owner, 32),
         ^owner <- Mjolnir.Base58.encode(raw) do
      {:ok, raw}
    else
      _ -> :error
    end
  end

  defp canonical_id(_), do: :error

  @impl true
  def init(state) do
    {nonce_fun, state} = Map.pop(state, :nonce_fun)

    {:ok,
     Map.merge(state, %{
       process_nonce: draw_nonce(nonce_fun),
       next_snapshot_id: 1,
       export: %{failures: 0, open: %{}, exporters: %{}}
     })}
  end

  # Fail closed for this incarnation, never take the mint down.
  defp draw_nonce(fun) do
    case fun.() do
      <<_::128>> = bytes -> Base.encode16(bytes, case: :lower)
      _ -> :failed
    end
  rescue
    _ -> :failed
  catch
    _, _ -> :failed
  end

  @impl true
  def handle_call({:gate, owner, caller, cfg}, _from, state) do
    {state, now} = stamp(state)

    case decide(state, owner, now, cfg) do
      {{:ok, _row}, state} ->
        ref = Process.monitor(caller)
        ticket = make_ref()
        open = Map.put(state.open, ticket, %{ref: ref, owner: owner})
        {:reply, {:ok, ticket}, %{state | open: open}}

      {error, state} ->
        {:reply, error, state}
    end
  end

  def handle_call({:settle, ticket, outcome}, _from, state) do
    {state, now} = stamp(state)

    case Map.pop(state.open, ticket) do
      {nil, _} ->
        {:reply, :ok, state}

      {%{ref: ref, owner: owner}, open} ->
        Process.demonitor(ref, [:flush])
        {state, _} = finish(%{state | open: open}, owner, now, state.config, outcome)
        {:reply, :ok, state}
    end
  end

  def handle_call({:observe, now}, _from, state) when is_integer(now) do
    clock =
      case state.clock do
        n when is_integer(n) -> max(n, now)
        _ -> now
      end

    {:reply, clock, %{state | clock: clock}}
  end

  def handle_call({:export_copy, _cfg}, _from, %{process_nonce: :failed} = state),
    do: {:reply, {:error, :nonce_unavailable}, state}

  def handle_call({:export_copy, _cfg}, _from, %{next_snapshot_id: id} = state)
      when id >= 0xFFFF_FFFF_FFFF_FFFF,
      do: {:reply, {:error, :id_exhausted}, state}

  def handle_call({:export_copy, cfg}, _from, state) do
    {state, now} = stamp(state)

    # The size bound is checked before any copy work: at most `max_owners/0`
    # rows of exactly `record_bytes/0` each.
    if map_size(state.owners) > max_owners() do
      {:reply, {:error, :owner_table_overflow}, state}
    else
      policy = if state.config == cfg, do: nil, else: cfg

      {rows, unexportable, overflow} =
        :maps.fold(
          fn owner, row, acc -> pack_record(owner, row, now, policy, acc) end,
          {<<>>, 0, false},
          state.owners
        )

      global = state.global
      refused = Map.get(state, :refused_owner_table_full, 0)

      if overflow or not u64?(global) or not u64?(refused) do
        {:reply, {:error, :counter_overflow}, state}
      else
        copy = %{
          process_nonce: state.process_nonce,
          snapshot_id: state.next_snapshot_id,
          global: global,
          refused_owner_table_full: refused,
          export_failures: state.export.failures,
          owners: map_size(state.owners),
          unexportable: unexportable,
          # Exact size: appending left spare capacity (up to about 2x).
          rows: :binary.copy(rows)
        }

        {:reply, {:ok, copy}, %{state | next_snapshot_id: state.next_snapshot_id + 1}}
      end
    end
  end

  def handle_call(:clear_clock, _from, state) do
    {:reply, :ok, %{state | clock: nil, last: nil}}
  end

  # -- export attempt accounting ---------------------------------------------
  #
  # `export_failures` belongs to this incarnation (one nonce, one cumulative
  # counter space), not to an exporter. An exporter registers once (monitored),
  # opens each attempt `{exporter_id, n}` when it is requested, and settles it
  # once as `:sent`, `:off` or `:failed`. Only an open attempt can settle; a
  # repeat or late settlement finds nothing and is ignored. When an exporter
  # dies, its open attempts become failures. The open set is capped at
  # `@export_open_max`; past it the oldest open attempt is settled as failed.
  # Casts only: the exporter never waits on this process. No quota decision
  # reads any of it.

  @export_open_max 64

  @impl true
  def handle_cast({:export_register, eid, pid}, state) do
    ref = Process.monitor(pid)
    {:noreply, put_in(state.export.exporters[ref], eid)}
  end

  def handle_cast({:export_open, eid, n}, state) do
    open = state.export.open

    {open, evicted} =
      if map_size(open) >= @export_open_max do
        oldest = open |> Map.keys() |> Enum.min_by(fn {_, m} -> m end)
        {Map.delete(open, oldest), 1}
      else
        {open, 0}
      end

    export = %{
      state.export
      | open: Map.put(open, {eid, n}, true),
        failures: state.export.failures + evicted
    }

    {:noreply, %{state | export: export}}
  end

  def handle_cast({:export_settle, eid, n, outcome}, state) do
    case Map.pop(state.export.open, {eid, n}) do
      {nil, _} ->
        {:noreply, state}

      {true, open} ->
        failed = if outcome == :failed, do: 1, else: 0
        export = %{state.export | open: open, failures: state.export.failures + failed}
        {:noreply, %{state | export: export}}
    end
  end

  @impl true
  # An exporter died: every attempt it still had open is settled as failed,
  # once. Its casts all arrived before this DOWN (one sender, in order).
  def handle_info({:DOWN, ref, :process, _, _}, %{export: %{exporters: ex}} = state)
      when is_map_key(ex, ref) do
    {eid, exporters} = Map.pop(ex, ref)
    {gone, open} = Map.split_with(state.export.open, fn {{e, _}, _} -> e == eid end)

    export = %{
      state.export
      | exporters: exporters,
        open: open,
        failures: state.export.failures + map_size(gone)
    }

    {:noreply, %{state | export: export}}
  end

  def handle_info({:DOWN, ref, :process, _, _}, state) do
    {state, now} = stamp(state)

    case Enum.find(state.open, fn {_ticket, row} -> row.ref == ref end) do
      {ticket, %{owner: owner}} ->
        {state, _} =
          finish(
            %{state | open: Map.delete(state.open, ticket)},
            owner,
            now,
            state.config,
            :cancel
          )

        {:noreply, state}

      nil ->
        {:noreply, state}
    end
  end

  defp stamp(state) do
    sample =
      case state.clock do
        n when is_integer(n) -> n
        _ -> System.monotonic_time(:millisecond)
      end

    now =
      case state.last do
        n when is_integer(n) -> max(sample, n)
        _ -> sample
      end

    {%{state | last: now}, now}
  end
end
