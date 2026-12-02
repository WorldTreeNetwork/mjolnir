defmodule Mjolnir.Relay.QuotaExportTest do
  use ExUnit.Case, async: true

  alias Mjolnir.Relay.{Quota, QuotaExport}
  alias Mjolnir.Relay.QuotaExport.Assembler

  @moduletag :tmp_dir
  @nonce "00112233445566778899aabbccddeeff"

  defp env(phase \\ "owner_book", overrides \\ %{}) do
    %{
      "MJOLNIR_RELAY_LIMITS" => "true",
      "MJOLNIR_RELAY_LIMITS_PHASE" => phase,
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
    |> Map.merge(overrides)
  end

  defp owner(n), do: Mjolnir.Base58.encode(<<n::256>>)

  defp quota do
    name = :"quota_#{System.unique_integer([:positive])}"
    {:ok, pid} = Quota.start_link(name: name)
    pid
  end

  # A sink that keeps lines (prefix and newline included), may sleep, may fail.
  defp sink(opts \\ []) do
    agent = start_supervised!({Agent, fn -> [] end}, id: make_ref())
    delay = Keyword.get(opts, :delay, 0)
    fail_at = Keyword.get(opts, :fail_at)

    fun = fn line ->
      Process.sleep(delay)
      n = Agent.get(agent, &length/1)

      if n == fail_at do
        {:error, :refused}
      else
        Agent.update(agent, &[line | &1])
        :ok
      end
    end

    {{:fun, fun}, fn -> agent |> Agent.get(& &1) |> Enum.reverse() end}
  end

  # A namespace of the three worker names (production uses fixed atoms), so
  # async tests never share holders. Tests sharing one pass it explicitly.
  defp slot do
    u = System.unique_integer([:positive])
    %{build: :"qe_build_#{u}", io: :"qe_io_#{u}", out: :"qe_out_#{u}"}
  end

  defp holder(names, kind), do: Process.whereis(Map.fetch!(names, kind))

  # Processes doing export work right now (a QuotaExport frame on their
  # stack). The VM-wide process count is not usable: other async test
  # modules spawn processes concurrently.
  defp export_processes do
    Enum.count(Process.list(), fn p ->
      case Process.info(p, :current_stacktrace) do
        {:current_stacktrace, st} -> Enum.any?(st, &(elem(&1, 0) == QuotaExport))
        _ -> false
      end
    end)
  end

  # The quota incarnation's counters: O, S and (no live exporter) F = O - S.
  defp owned(q) do
    {nonce, ref} = :persistent_term.get(Quota.export_key(q))
    o = :atomics.get(ref, 1)
    s = :atomics.get(ref, 2)
    %{nonce: nonce, opened: o, succeeded: s, failures: o - s}
  end

  defp exporter(quota, sink, ctx, opts \\ []) do
    opts =
      Keyword.merge(
        [
          name: :"export_#{System.unique_integer([:positive])}",
          names: Keyword.get_lazy(opts, :names, &slot/0),
          period: :manual,
          quota: quota,
          sink: sink,
          env: env(),
          state_dir: ctx.tmp_dir,
          write_timeout: 200,
          # The production default: generation IO fsyncs (F_FULLFSYNC on
          # macOS), which a loaded full suite can slow past a second.
          snapshot_deadline: 5_000,
          final_deadline: 500
        ],
        opts
      )

    {:ok, pid} = QuotaExport.start_link(opts)
    # Tests stop exporters with :shutdown; that must not take the test down.
    Process.unlink(pid)
    pid
  end

  defp gate(quota, owner, cfg), do: GenServer.call(quota, {:gate, owner, self(), cfg})

  # One tick, then wait for it to finish building and writing.
  defp run(ex) do
    QuotaExport.tick(ex)
    QuotaExport.settle(ex, 10_000)
  end

  defp wait_until(fun, timeout \\ 3_000) do
    until = System.monotonic_time(:millisecond) + timeout

    Stream.repeatedly(fn -> fun.() end)
    |> Enum.find(fn ok ->
      ok or System.monotonic_time(:millisecond) > until or (Process.sleep(5) && false)
    end)
  end

  defp settle(quota, ticket, outcome), do: GenServer.call(quota, {:settle, ticket, outcome})

  defp cfg(overrides \\ %{}) do
    {:ok, cfg} = Quota.config(env("owner_book", overrides))
    cfg
  end

  # Gates left open (never settled) need room under the in-flight caps.
  defp open_cfg, do: cfg(%{"MJOLNIR_RELAY_MINT_INFLIGHT_GLOBAL" => "100000"})

  # Strip prefix and newline; assemble every complete snapshot.
  defp assemble(lines) do
    {done, _} =
      Enum.reduce(lines, {[], Assembler.new()}, fn framed, {done, acc} ->
        body =
          framed |> String.replace_prefix(QuotaExport.prefix(), "") |> String.trim_trailing("\n")

        case Assembler.push(acc, body) do
          {:ok, nil, acc} -> {done, acc}
          {:ok, snapshot, acc} -> {[snapshot | done], acc}
          {:error, _reason, acc} -> {done, acc}
        end
      end)

    Enum.reverse(done)
  end

  test "counters follow every outcome and never change a decision" do
    c = cfg(%{"MJOLNIR_RELAY_MINT_PER_MIN" => "2", "MJOLNIR_RELAY_MINT_FAIL_BURST" => "2"})
    state = %{owners: %{}, global: 0, config: nil}
    {{:ok, _}, state} = Quota.decide(state, "a", 0, c)
    {{:ok, _}, state} = Quota.decide(state, "a", 0, c)
    {{:error, 429, "mint_limited"}, state} = Quota.decide(state, "a", 0, c)
    {state, :ok} = Quota.finish(state, "a", 0, c, :ok)
    {state, :ok} = Quota.finish(state, "a", 0, c, :cancel)
    row = state.owners["a"]

    assert {row.admitted, row.ok, row.cancelled, row.failed, row.refused_limited, row.inflight} ==
             {2, 1, 1, 0, 1, 0}

    assert row.admitted == row.ok + row.failed + row.cancelled + row.inflight
    # Same decisions as before the counters: the success token is back, the attempt spent.
    assert {row.success, row.attempt} == {1, 1}
    full = cfg(%{"MJOLNIR_RELAY_MAX_OWNERS" => "1"})
    {{:error, 503, "relay_unavailable"}, state} = Quota.decide(state, "b", 0, full)
    assert state.refused_owner_table_full == 1
  end

  test "the copy is consistent and leaves the quota process unchanged" do
    q = quota()
    c = cfg()
    {:ok, t1} = gate(q, owner(1), c)
    {:ok, _t2} = gate(q, owner(1), c)
    :ok = settle(q, t1, :ok)
    before = :sys.get_state(q)
    {:ok, copy} = Quota.export_copy(q, c, 5_000)
    after_copy = :sys.get_state(q)
    # Only the clock stamp and the snapshot id counter move.
    assert Map.drop(before, [:last, :next_snapshot_id, :export]) ==
             Map.drop(after_copy, [:last, :next_snapshot_id, :export])

    assert after_copy.next_snapshot_id == before.next_snapshot_id + 1
    [{_, row}] = records(copy.rows)
    assert {row.admitted, row.ok, row.inflight} == {2, 1, 1}
    assert copy.global == 1
    assert QuotaExport.nonce?(copy.process_nonce) and copy.snapshot_id == 1
  end

  test "phases: off, mint_iroh and invalid export nothing and touch no file", ctx do
    q = quota()

    for env <- [
          %{},
          env("mint_iroh"),
          env("full"),
          env("owner_book", %{"MJOLNIR_RELAY_MAX_OWNERS" => "4097"})
        ] do
      {sink, lines} = sink()
      ex = exporter(q, sink, ctx, env: env)
      stats = run(ex)
      # One requested attempt, read successfully, off: nothing else.
      assert stats.issued == 1 and stats.off == 1 and stats.failures == 0 and stats.sent == 0
      assert lines.() == []
    end

    assert File.ls!(ctx.tmp_dir) == []
  end

  test "4096 owners: bounded lines, consistent rows, assembled whole", ctx do
    q = quota()
    c = open_cfg()

    tickets =
      for n <- 1..4096 do
        {:ok, ticket} = gate(q, owner(n), c)
        ticket
      end

    tickets |> Enum.take(3000) |> Enum.each(&settle(q, &1, :ok))
    {:error, 503, "relay_unavailable"} = gate(q, owner(5000), c)
    {sink, lines} = sink()
    ex = exporter(q, sink, ctx)
    stats = run(ex)
    assert stats.sent == 1 and stats.failures == 0, "failed: #{inspect(stats.last_failure)}"
    lines = lines.()

    assert Enum.all?(
             lines,
             &(byte_size(&1) <= QuotaExport.batch_max() + byte_size(QuotaExport.prefix()) + 1)
           )

    total = lines |> Enum.map(&byte_size/1) |> Enum.sum()
    assert total <= QuotaExport.snapshot_max()
    [snapshot] = assemble(lines)
    assert length(snapshot.owners) == 4096
    assert snapshot.complete["owner_table_full"] == true
    assert snapshot.complete["refused_owner_table_full"] == 1
    assert snapshot.complete["inflight_global"] == 1096

    for row <- snapshot.owners do
      assert row["admitted"] == row["ok"] + row["failed"] + row["cancelled"] + row["inflight"]
    end

    refute Enum.any?(lines, &String.contains?(&1, ["token", "jwk", "eyJ", "sub"]))
    IO.puts("MINT_SNAPSHOT_4096 lines=#{length(lines)} bytes=#{total}")
  end

  test "owner keys that are not canonical ids are counted, never emitted", ctx do
    q = quota()
    c = cfg()
    odd = ["a\"b", "\\", <<0, 1, 2>>, String.duplicate("z", 500), "ünïcode", owner(1) <> " "]
    Enum.each(odd, fn key -> {:ok, _} = gate(q, key, c) end)
    {:ok, _} = gate(q, owner(7), c)
    {sink, lines} = sink()
    ex = exporter(q, sink, ctx)
    run(ex)
    [snapshot] = assemble(lines.())
    assert Enum.map(snapshot.owners, & &1["owner"]) == [owner(7)]
    assert snapshot.complete["owners_unexportable"] == length(odd)
    assert Enum.all?(lines.(), &String.printable?/1)
  end

  test "concurrent mints during snapshots: every snapshot is self-consistent", ctx do
    q = quota()

    c =
      cfg(%{"MJOLNIR_RELAY_MINT_INFLIGHT_GLOBAL" => "500", "MJOLNIR_RELAY_MINT_INFLIGHT" => "8"})

    {sink, lines} = sink()
    ex = exporter(q, sink, ctx)

    workers =
      for w <- 1..40 do
        Task.async(fn ->
          for i <- 1..60 do
            case gate(q, owner(rem(w * 7 + i, 25) + 1), c) do
              {:ok, ticket} -> settle(q, ticket, Enum.at([:ok, :error, :cancel], rem(i, 3)))
              {:error, _, _} -> :ok
            end
          end
        end)
      end

    for _ <- 1..15, do: run(ex)
    Task.await_many(workers, 30_000)
    run(ex)
    snapshots = assemble(lines.())
    assert length(snapshots) == 16

    for snapshot <- snapshots, row <- snapshot.owners do
      assert row["admitted"] == row["ok"] + row["failed"] + row["cancelled"] + row["inflight"]
    end

    final = List.last(snapshots)
    assert final.complete["inflight_global"] == 0
    assert Enum.sum(Enum.map(final.owners, & &1["inflight"])) == 0
    assert final.snapshot_id == 16
  end

  test "a failing writer fails that snapshot once and drops the rest", ctx do
    q = quota()
    c = open_cfg()
    for n <- 1..300, do: {:ok, _} = gate(q, owner(n), c)
    {sink, lines} = sink(fail_at: 2)
    ex = exporter(q, sink, ctx)
    stats = run(ex)
    assert stats.failures == 1 and stats.sent == 0
    assert length(lines.()) == 2
    assert assemble(lines.()) == []
  end

  test "a slow writer: one line outstanding, later snapshots wait, two pending, drops counted",
       ctx do
    q = quota()
    c = open_cfg()
    for n <- 1..300, do: {:ok, _} = gate(q, owner(n), c)
    {sink, lines} = sink(delay: 600)
    ex = exporter(q, sink, ctx, write_timeout: 100)
    QuotaExport.tick(ex)

    assert wait_until(fn ->
             s = QuotaExport.stats(ex)
             s.failures == 1 and s.writer_busy
           end)

    # While the writer holds its line, snapshots queue: at most two, the oldest
    # dropped and counted; nothing new is handed to the writer.
    for _ <- 1..3 do
      QuotaExport.tick(ex)
      assert wait_until(fn -> not QuotaExport.stats(ex).building end)
    end

    stats = QuotaExport.stats(ex)
    assert stats.pending == 2 and stats.failures == 2 and stats.issued == 4 and stats.writer_busy
    assert length(lines.()) == 0
    # When the slow line lands, the newest pending snapshots go out whole.
    Process.sleep(700)
    stats = QuotaExport.settle(ex, 20_000)
    assert stats.pending == 0
    assert stats.issued == stats.sent + stats.failures
  end

  test "shutdown with a hung writer returns by its deadline", ctx do
    q = quota()
    for n <- 1..50, do: {:ok, _} = gate(q, owner(n), open_cfg())
    {sink, _} = sink(delay: 10_000)
    ex = exporter(q, sink, ctx, write_timeout: 50, final_deadline: 300)
    run(ex)
    started = System.monotonic_time(:millisecond)
    GenServer.stop(ex, :shutdown, 5_000)
    took = System.monotonic_time(:millisecond) - started
    assert took < 1_000, "shutdown took #{took} ms"
  end

  test "orderly shutdown sends a final complete snapshot", ctx do
    q = quota()
    for n <- 1..20, do: {:ok, _} = gate(q, owner(n), cfg())
    {sink, lines} = sink()
    ex = exporter(q, sink, ctx)
    GenServer.stop(ex, :shutdown, 5_000)
    [snapshot] = assemble(lines.())
    assert length(snapshot.owners) == 20
  end

  test "restart: a new quota incarnation gets a new generation and zero totals", ctx do
    q = quota()
    {:ok, t} = gate(q, owner(1), cfg())
    :ok = settle(q, t, :ok)
    {sink, lines} = sink()
    ex = exporter(q, sink, ctx)
    run(ex)
    run(ex)
    [a, b] = assemble(lines.())
    assert a.process_generation == b.process_generation
    assert b.snapshot_id == a.snapshot_id + 1
    GenServer.stop(q)
    q2 = quota()
    {sink2, lines2} = sink()
    ex2 = exporter(q2, sink2, ctx)
    run(ex2)
    [c] = assemble(lines2.())
    assert c.process_generation > b.process_generation
    assert c.owners == []
    assert File.read!(Path.join(ctx.tmp_dir, "quota-generation")) == "#{c.process_generation}\n"
    _ = ex
  end

  test "generation record failures refuse export, never repeat", ctx do
    dir = ctx.tmp_dir
    record = Path.join(dir, "quota-generation")
    {:ok, g1} = QuotaExport.next_generation(dir)
    {:ok, g2} = QuotaExport.next_generation(dir)
    assert g2 > g1
    File.write!(record, "garbage")
    assert QuotaExport.next_generation(dir) == {:error, :corrupt}
    assert File.read!(record) == "garbage"
    File.write!(record, "#{0xFFFF_FFFF_FFFF_FFFF}\n")
    assert QuotaExport.next_generation(dir) == {:error, :exhausted}
    File.write!(record, "#{g2}\n")
    # A directory where an old fixed temp name lived is no obstacle: temp
    # names are unique and nobody else's file is touched.
    File.mkdir!(Path.join(dir, "quota-generation.tmp"))
    assert {:ok, _} = QuotaExport.next_generation(dir)
    assert File.dir?(Path.join(dir, "quota-generation.tmp"))
    File.write!(record, "#{g2}\n")
    File.chmod!(record, 0o666)
    assert QuotaExport.next_generation(dir) == {:error, :permissions}
    File.chmod!(record, 0o600)
    {:ok, g3} = QuotaExport.next_generation(dir)
    assert g3 > g2
    # An exporter that cannot get a generation exports nothing and counts it.
    q = quota()
    File.write!(record, "garbage")
    {sink, lines} = sink()
    ex = exporter(q, sink, ctx)
    stats = run(ex)
    assert stats.failures == 1 and stats.sent == 0 and lines.() == []
  end

  test "snapshot id exhaustion fails closed", ctx do
    q = quota()
    {sink, _} = sink()
    ex = exporter(q, sink, ctx)
    Quota.set_next_snapshot_id(q, 0xFFFF_FFFF_FFFF_FFFF)
    stats = run(ex)
    assert stats.failures == 1 and stats.sent == 0
  end

  # -- review 0a36bf13 regressions ---------------------------------------------

  test "R2: shutdown is bounded by one deadline with the quota process suspended", ctx do
    q = quota()
    {sink, _} = sink()
    ex = exporter(q, sink, ctx, final_deadline: 300, snapshot_deadline: 5_000)
    :sys.suspend(q)
    started = System.monotonic_time(:millisecond)
    GenServer.stop(ex, :shutdown, 5_000)
    took = System.monotonic_time(:millisecond) - started
    :sys.resume(q)
    assert took < 700, "shutdown took #{took} ms"
  end

  test "R2: shutdown during an active tick is handled at once and bounded", ctx do
    q = quota()
    {sink, _} = sink()
    ex = exporter(q, sink, ctx, final_deadline: 300, snapshot_deadline: 5_000)
    :sys.suspend(q)
    QuotaExport.tick(ex)
    assert wait_until(fn -> QuotaExport.stats(ex).building end)
    # The exporter still answers while its build waits on the quota process.
    assert %{building: true} = QuotaExport.stats(ex)
    started = System.monotonic_time(:millisecond)
    GenServer.stop(ex, :shutdown, 5_000)
    took = System.monotonic_time(:millisecond) - started
    :sys.resume(q)
    assert took < 700, "shutdown took #{took} ms"
  end

  test "R2: an ordinary tick's whole snapshot is bounded, not just each line", ctx do
    q = quota()
    {sink, _} = sink()
    ex = exporter(q, sink, ctx, snapshot_deadline: 200)
    :sys.suspend(q)
    QuotaExport.tick(ex)

    assert wait_until(
             fn ->
               s = QuotaExport.stats(ex)
               s.failures == 1 and not s.building
             end,
             1_500
           )

    :sys.resume(q)
  end

  test "R3/M3: an output worker per line; a stop neither kills nor queues behind it", ctx do
    q = quota()
    s = slot()
    {sink, lines} = sink()

    for reason <- [:normal, :shutdown, {:shutdown, :x}] do
      ex = exporter(q, sink, ctx, names: s)
      GenServer.stop(ex, reason, 2_000)
    end

    # Each stop sent its final snapshot; no output worker is left.
    assert length(assemble(lines.())) == 3 and holder(s, :out) == nil

    # A worker blocked mid-line is never killed by a stop; it keeps its line
    # and its name, and a new exporter's line is refused, not queued.
    for n <- 1..20, do: {:ok, _} = gate(q, owner(n), open_cfg())
    {slow, _} = sink(delay: 1_000)
    ex = exporter(q, slow, ctx, names: s, write_timeout: 50, final_deadline: 200)
    QuotaExport.tick(ex)
    assert wait_until(fn -> holder(s, :out) != nil end)
    blocked = holder(s, :out)
    started = System.monotonic_time(:millisecond)
    GenServer.stop(ex, :normal, 2_000)
    assert System.monotonic_time(:millisecond) - started < 700
    assert holder(s, :out) == blocked and Process.alive?(blocked)
    ex2 = exporter(q, sink, ctx, names: s, final_deadline: 1)
    assert %{failures: 1, sent: 0, last_failure: {:write, {:error, :out_busy}}} = run(ex2)
    assert holder(s, :out) == blocked
    assert wait_until(fn -> holder(s, :out) == nil end, 3_000)
  end

  test "R3: repeated start and stop leaves no processes behind", ctx do
    q = quota()
    {sink, _} = sink()
    shared = slot()
    before = export_processes()

    for _ <- 1..100 do
      ex = exporter(q, sink, ctx, env: %{}, names: shared)
      GenServer.stop(ex, :normal, 2_000)
    end

    Process.sleep(50)
    assert wait_until(fn -> export_processes() - before <= 2 end, 2_000), "export processes grew"
  end

  test "R4: a lower policy with no new mint is reported coherently", ctx do
    q = quota()
    {:ok, t} = gate(q, owner(1), cfg())
    :ok = settle(q, t, :ok)
    before = :sys.get_state(q)

    lower =
      env("owner_book", %{
        "MJOLNIR_RELAY_MINT_PER_MIN" => "1",
        "MJOLNIR_RELAY_MINT_FAIL_BURST" => "2"
      })

    {sink, lines} = sink()
    ex = exporter(q, sink, ctx, env: lower)
    run(ex)
    [snapshot] = assemble(lines.())
    [row] = snapshot.owners
    assert snapshot.complete["per_min"] == 1
    assert row["success_burst"] == 1 and row["success"] <= 1
    assert row["attempt_burst"] == 2 and row["attempt"] <= 2
    # The quota process itself is unchanged: no row was clamped or stored.
    after_export = :sys.get_state(q)

    assert Map.drop(before, [:last, :next_snapshot_id, :export]) ==
             Map.drop(after_export, [:last, :next_snapshot_id, :export])

    assert after_export.owners[owner(1)].success_burst == 120
  end

  test "R4: the phase and policy are read once per attempt", ctx do
    q = quota()
    {sink, lines} = sink()
    # mint_iroh numbers pass Quota.config but the phase is not owner_book.
    ex = exporter(q, sink, ctx, env: env("mint_iroh"))
    assert %{issued: 1, off: 1, sent: 0, failures: 0} = run(ex)
    assert lines.() == []
    assert QuotaExport.phase(env("mint_iroh")) == :off
    assert {:ok, %{per_min: 120}} = QuotaExport.phase(env())
  end

  test "R5: a counter beyond u64 fails the snapshot once instead of saturating", ctx do
    q = quota()
    {:ok, _} = gate(q, owner(1), cfg())
    {:ok, copy} = Quota.export_copy(q, cfg(), 5_000)
    # The quota process refuses a copy with any counter outside u64.
    :sys.replace_state(q, fn st ->
      %{
        st
        | owners:
            Map.new(st.owners, fn {o, r} -> {o, %{r | admitted: 0x1_0000_0000_0000_0000}} end)
      }
    end)

    assert Quota.export_copy(q, cfg(), 5_000) == {:error, :counter_overflow}
    {sink, lines} = sink()
    ex = exporter(q, sink, ctx)
    assert %{failures: 1, sent: 0} = run(ex)
    assert lines.() == []

    assert QuotaExport.encode(Map.put(copy, :export_failures, 0x1_0000_0000_0000_0000), cfg(), 1) ==
             {:error, :counter_overflow}

    assert {:ok, _} = QuotaExport.encode(copy, cfg(), 1)
  end

  test "R5: duplicate owners and oversized sequences are rejected", ctx do
    q = quota()
    {:ok, _} = gate(q, owner(1), cfg())
    {:ok, copy} = Quota.export_copy(q, cfg(), 5_000)
    # The same owner twice, with a matching marker.
    {:ok, dups} =
      QuotaExport.encode(%{copy | rows: copy.rows <> copy.rows, snapshot_id: 2}, cfg(), 1)

    assert feed_all(dups) == {:error, :duplicate_owner}
    # Owners out of order across batches are rejected the same way.
    rows = pack(for n <- 1..200, do: {owner(n), elem(hd(records(copy.rows)), 1)})
    {:ok, ordered} = QuotaExport.encode(%{copy | rows: rows, snapshot_id: 3}, cfg(), 1)
    assert {:ok, _} = feed_all(ordered)
    swapped = [Enum.at(ordered, 1), Enum.at(ordered, 0) | Enum.drop(ordered, 2)]
    assert {:error, _} = feed_all(swapped)
    # 1024 padded 32 KiB batches under one identity: refused at the 4 MiB cap.
    row =
      Enum.map_join(QuotaExport.row_keys(), ",", fn
        "owner" -> ~s("owner":"#{owner(1)}")
        k -> ~s("#{k}":0)
      end)

    result =
      Enum.reduce_while(0..1023, Assembler.new(), fn i, acc ->
        body =
          ~s({"format":2,"kind":"mint_quota","units":"mints","process_nonce":"#{@nonce}","process_generation":1,"snapshot_id":1,"batch_index":#{i},"total_batches":1025,"owners":[{#{row}}]})

        case Assembler.push(
               acc,
               body <> String.duplicate(" ", QuotaExport.batch_max() - byte_size(body))
             ) do
          {:ok, nil, acc} -> {:cont, acc}
          {:error, reason, _} -> {:halt, {:error, reason, i}}
        end
      end)

    assert {:error, reason, at} = result
    assert reason in [:too_large, :duplicate_owner]
    assert at * QuotaExport.batch_max() <= QuotaExport.snapshot_max()
    _ = ctx
  end

  test "R1: a generation failure is latched for the whole incarnation", ctx do
    q = quota()
    record = Path.join(ctx.tmp_dir, "quota-generation")
    File.write!(record, "corrupt")
    {sink, lines} = sink()
    ex = exporter(q, sink, ctx)
    assert run(ex).failures == 1

    {:ok, _} =
      QuotaExport.next_generation(Path.join(ctx.tmp_dir, "elsewhere") |> tap(&File.mkdir_p!/1))

    File.write!(record, "5\n")
    File.chmod!(record, 0o600)
    stats = run(ex)
    assert stats.failures == 2 and stats.sent == 0
    assert lines.() == []
    # A new quota incarnation may allocate again.
    GenServer.stop(q)
    q2 = quota()
    ex2 = exporter(q2, sink, ctx)
    assert run(ex2).sent == 1
  end

  test "accepted race: 1000 caller deaths around manual cancels settle exactly once" do
    q = quota()

    c =
      cfg(%{
        "MJOLNIR_RELAY_MINT_PER_MIN" => "10000",
        "MJOLNIR_RELAY_MINT_FAIL_BURST" => "10000",
        "MJOLNIR_RELAY_MINT_INFLIGHT" => "10000",
        "MJOLNIR_RELAY_MINT_INFLIGHT_GLOBAL" => "10000"
      })

    o = owner(1)

    for i <- 1..1000 do
      caller = spawn(fn -> receive do: (:done -> :ok) end)
      {:ok, t} = GenServer.call(q, {:gate, o, caller, c})

      if rem(i, 2) == 0 do
        Process.exit(caller, :kill)
        settle(q, t, :cancel)
      else
        settle(q, t, :cancel)
        Process.exit(caller, :kill)
      end

      settle(q, t, :ok)
    end

    Process.sleep(50)
    {:ok, %{rows: bin}} = Quota.export_copy(q, c, 5_000)
    [{_, row}] = records(bin)

    assert Map.take(row, [:admitted, :ok, :failed, :cancelled, :inflight]) ==
             %{admitted: 1000, ok: 0, failed: 0, cancelled: 1000, inflight: 0}
  end

  # -- review 82be1b93 / option A: per-incarnation nonce identity --------------

  defp quota_with(opts) do
    {:ok, pid} = Quota.start_link([name: :"quota_#{System.unique_integer([:positive])}"] ++ opts)
    pid
  end

  test "R1: every line carries the incarnation's nonce; exporter restarts keep it and never repeat an id",
       ctx do
    q = quota()
    {:ok, t} = gate(q, owner(1), cfg())
    :ok = settle(q, t, :ok)
    nonce = :sys.get_state(q).process_nonce
    assert QuotaExport.nonce?(nonce)
    {sink, lines} = sink()
    ex = exporter(q, sink, ctx)
    run(ex)
    run(ex)
    assert Enum.all?(lines.(), &String.contains?(&1, ~s("process_nonce":"#{nonce}")))
    # The exporter crashes (no terminate); the quota process lives on.
    Process.exit(ex, :kill)
    {sink2, lines2} = sink()
    ex2 = exporter(q, sink2, ctx)
    run(ex2)
    {:ok, t} = gate(q, owner(1), cfg())
    :ok = settle(q, t, :ok)
    run(ex2)
    snapshots = assemble(lines.()) ++ assemble(lines2.())
    assert Enum.map(snapshots, & &1.process_nonce) |> Enum.uniq() == [nonce]
    ids = Enum.map(snapshots, & &1.snapshot_id)
    assert ids == [1, 2, 3, 4]
    # One nonce is one cumulative counter space: totals only grow across the restart.
    admitted = Enum.map(snapshots, fn s -> hd(s.owners)["admitted"] end)
    assert admitted == [1, 1, 1, 2]
  end

  test "R1: storage rollback and a clock floor below the record repeat the generation, never the identity",
       ctx do
    record = Path.join(ctx.tmp_dir, "quota-generation")
    # A record 100 s ahead of the wall clock models a clock that went back.
    ahead = System.os_time(:millisecond) + 100_000
    File.write!(record, "#{ahead}\n")
    File.chmod!(record, 0o600)
    saved = File.read!(record)

    export_once = fn ->
      q = quota()
      {sink, lines} = sink()
      ex = exporter(q, sink, ctx)
      run(ex)
      GenServer.stop(ex, :normal)
      GenServer.stop(q)
      # The orderly stop sent a final snapshot too; the tick's comes first.
      [snapshot, _final] = assemble(lines.())
      snapshot
    end

    a = export_once.()
    # Storage rolls back to the earlier record (a lost rename, a disk restore).
    File.write!(record, saved)
    b = export_once.()
    assert a.process_generation == ahead + 1 and b.process_generation == ahead + 1
    assert a.snapshot_id == b.snapshot_id
    # The identity is (nonce, snapshot_id): distinct, from no store and no clock.
    assert a.process_nonce != b.process_nonce
  end

  test "R1: a failed nonce draw refuses export for the incarnation and leaves minting alone",
       ctx do
    for bad <- [fn -> raise "no entropy" end, fn -> <<1, 2, 3>> end, fn -> exit(:boom) end] do
      q = quota_with(nonce_fun: bad)
      assert :sys.get_state(q).process_nonce == :failed
      assert {:ok, t} = gate(q, owner(1), cfg())
      :ok = settle(q, t, :ok)
      assert Quota.export_copy(q, cfg(), 1_000) == {:error, :nonce_unavailable}
      {sink, lines} = sink()
      ex = exporter(q, sink, ctx)
      stats = run(ex)
      assert stats.failures == 1 and stats.sent == 0 and lines.() == []
      assert run(ex).failures == 2
      assert {:ok, _} = gate(q, owner(2), cfg())
    end
  end

  test "R1: the consumer refuses format 1, missing, invalid and mixed nonces", ctx do
    q = quota()
    row = elem(hd(base_rows(q)), 1)
    rows = for n <- 1..200, do: {owner(n), row}
    {:ok, copy} = Quota.export_copy(q, cfg(), 5_000)
    {:ok, lines} = QuotaExport.encode(%{copy | rows: pack(rows)}, cfg(), 7)
    assert length(lines) > 2
    assert {:ok, %{process_generation: 7}} = feed_all(lines)
    nonce = copy.process_nonce
    v1 = Enum.map(lines, &String.replace(&1, ~s("format":2), ~s("format":1)))
    assert feed_all(v1) == {:error, :header}
    missing = Enum.map(lines, &String.replace(&1, ~s("process_nonce":"#{nonce}",), ""))
    assert feed_all(missing) == {:error, :schema}

    for bad <- [
          String.upcase(nonce),
          String.slice(nonce, 0, 31),
          nonce <> "0",
          "zz" <> String.slice(nonce, 2, 30)
        ] do
      assert feed_all(Enum.map(lines, &String.replace(&1, nonce, bad))) == {:error, :nonce}
    end

    other = "ffffffffffffffffffffffffffffffff"
    [first | rest] = lines

    assert feed_all([first | Enum.map(rest, &String.replace(&1, nonce, other))]) ==
             {:error, :mixed}

    # Old-schema lines never merge into a new sequence either.
    assert feed_all([first, hd(tl(v1)) | tl(tl(lines))]) == {:error, :header}
    _ = ctx
  end

  defp base_rows(q) do
    {:ok, _} = gate(q, owner(1), cfg())
    {:ok, copy} = Quota.export_copy(q, cfg(), 5_000)
    records(copy.rows)
  end

  # Decode / build the compact copy's fixed records.
  defp records(rows) do
    for <<raw::binary-32, f::binary-size(112) <- rows>> do
      values = for <<v::64 <- f>>, do: v
      {Mjolnir.Base58.encode(raw), Map.new(Enum.zip(Quota.export_fields(), values))}
    end
  end

  defp pack(list) do
    for {o, row} <- list, into: <<>> do
      {:ok, raw} = Mjolnir.Base58.decode(o, 32)
      fields = for k <- Quota.export_fields(), into: <<>>, do: <<Map.fetch!(row, k)::64>>
      <<raw::binary, fields::binary>>
    end
  end

  test "stdout shared with Logger: foreign lines skip, splices and partial writes reject the whole snapshot",
       ctx do
    q = quota()
    row = elem(hd(base_rows(q)), 1)
    rows = for n <- 1..200, do: {owner(n), row}
    {:ok, copy} = Quota.export_copy(q, cfg(), 5_000)
    {:ok, lines} = QuotaExport.encode(%{copy | rows: pack(rows)}, cfg(), 1)
    raw = Enum.map(lines, &(QuotaExport.prefix() <> &1))
    log = "12:00:00.000 [info] something else"
    [l0, l1 | tail] = raw

    feed = fn input ->
      Enum.reduce_while(input, Assembler.new(), fn line, acc ->
        case Assembler.feed(acc, line) do
          {:ok, nil, acc} -> {:cont, acc}
          {:ok, snapshot, _} -> {:halt, {:ok, snapshot}}
          {:error, reason, _} -> {:halt, {:error, reason}}
        end
      end)
      |> case do
        %Assembler{} -> :no_snapshot
        other -> other
      end
    end

    # Whole Logger lines between batches are someone else's: skipped.
    assert {:ok, %{owners: o}} = feed.([log, l0, log, l1, log | tail])
    assert length(o) == 200
    # Logger output written into the middle of a mint line: it no longer parses.
    cut = div(byte_size(l1), 2)
    spliced = binary_part(l1, 0, cut) <> log <> binary_part(l1, cut, byte_size(l1) - cut)
    assert feed.([l0, spliced | tail]) == {:error, :schema}
    # A partial mint line, its remainder on a later line: rejected, never merged.
    assert {:error, _} =
             feed.([
               l0,
               binary_part(l1, 0, cut),
               binary_part(l1, cut, byte_size(l1) - cut) | tail
             ])

    # Logger text before the prefix on the same line.
    assert feed.([l0, log <> l1 | tail]) == {:error, :spliced}
    # A missing batch (its line lost) also rejects the snapshot.
    assert {:error, :incomplete} = feed.([l0 | tail])
    _ = ctx
  end

  test "sync_dir fsyncs the directory itself and checks every return", ctx do
    assert QuotaExport.sync_dir(ctx.tmp_dir) == :ok

    assert QuotaExport.sync_dir(Path.join(ctx.tmp_dir, "missing")) ==
             {:error, {:sync_dir, :open, :enoent}}

    # A failing directory sync fails the allocation; the record still advanced
    # on disk but is not used, and the exporter latches the failure.
    failing = fn _ -> {:error, {:sync_dir, :sync, :eio}} end

    assert QuotaExport.next_generation(ctx.tmp_dir, failing) ==
             {:error, {:sync_dir, :sync, :eio}}

    q = quota()
    {sink, lines} = sink()
    ex = exporter(q, sink, ctx, dir_sync: failing)
    assert run(ex).failures == 1
    assert run(ex).failures == 2
    assert lines.() == []
  end

  test "a directory sync that never returns is abandoned at the snapshot deadline", ctx do
    q = quota()
    {sink, lines} = sink()
    hang = fn _ -> Process.sleep(:infinity) end
    ex = exporter(q, sink, ctx, dir_sync: hang, snapshot_deadline: 200, final_deadline: 300)
    QuotaExport.tick(ex)
    assert wait_until(fn -> QuotaExport.stats(ex).failures == 1 end, 1_500)
    refute QuotaExport.stats(ex).building
    # Shutdown with the same hang in the final build stays bounded.
    started = System.monotonic_time(:millisecond)
    GenServer.stop(ex, :shutdown, 5_000)
    took = System.monotonic_time(:millisecond) - started
    assert took < 700, "shutdown took #{took} ms"
    assert lines.() == []
  end

  test "the build heap cap is enforced; the worst 4096-owner build fits the default", ctx do
    q = quota()
    for n <- 1..4096, do: {:ok, _} = gate(q, owner(n), open_cfg())
    big = 0xFFFF_FFFF_FFFF_FFFE

    counters =
      ~w(admitted ok failed cancelled refused_limited refused_attempt refused_busy inflight)a

    :sys.replace_state(q, fn st ->
      owners =
        Map.new(st.owners, fn {o, r} -> {o, Enum.reduce(counters, r, &Map.put(&2, &1, big))} end)

      %{st | owners: owners}
    end)

    {sink, _} = sink()
    tight = exporter(q, sink, ctx, build_heap_words: div(1024 * 1024, 8))
    stats = run(tight)
    assert stats.failures == 1 and stats.sent == 0
    assert Process.alive?(tight)
    {sink, lines} = sink()
    ex = exporter(q, sink, ctx)
    assert %{sent: 1, failures: 0} = run(ex)
    [snapshot] = assemble(lines.())
    assert length(snapshot.owners) == 4096
  end

  # -- parent decision: compact copy + exporter backstop ----------------------

  @max_u64 0xFFFF_FFFF_FFFF_FFFF

  defp worst_quota do
    q = quota()
    for n <- 1..4096, do: {:ok, _} = gate(q, owner(n), open_cfg())

    :sys.replace_state(q, fn st ->
      owners =
        Map.new(st.owners, fn {o, r} ->
          {o, Enum.reduce(Quota.export_fields(), r, &Map.put(&2, &1, @max_u64))}
        end)

      %{st | owners: owners, global: @max_u64} |> Map.put(:refused_owner_table_full, @max_u64)
    end)

    q
  end

  test "compact copy: one binary of fixed records, size known before the copy", ctx do
    assert Quota.record_bytes() == 144
    assert QuotaExport.row_fields() == Quota.export_fields()
    q = worst_quota()
    {:ok, copy} = Quota.export_copy(q, open_cfg(), 5_000)
    assert byte_size(copy.rows) == 4096 * 144
    assert :binary.referenced_byte_size(copy.rows) == 4096 * 144
    # The quota process's own transient heap growth during a worst-case copy,
    # from its GC events: generational sizing around its existing state plus
    # O(1) per-row garbage, no per-row structure retained.
    {:total_heap_size, base} = Process.info(q, :total_heap_size)
    :erlang.trace(q, true, [:garbage_collection])
    {:ok, _} = Quota.export_copy(q, cfg(%{"MJOLNIR_RELAY_MINT_PER_MIN" => "1"}), 5_000)
    :erlang.trace(q, false, [:garbage_collection])

    peak =
      Stream.repeatedly(fn ->
        receive do
          {:trace, ^q, _, info} -> info[:heap_block_size] + info[:old_heap_block_size]
        after
          100 -> nil
        end
      end)
      |> Enum.take_while(& &1)
      |> Enum.max(fn -> base end)

    assert (peak - base) * 8 <= 4 * 1024 * 1024, "quota heap grew #{(peak - base) * 8} bytes"
    assert copy.owners == 4096 and copy.unexportable == 0
    # Everything but the one shared binary is a handful of words.
    assert :erts_debug.flat_size(Map.delete(copy, :rows)) < 64
    # The whole worst-case snapshot stays under the derived bound.
    {:ok, lines} =
      QuotaExport.encode(Map.put(copy, :export_failures, @max_u64 - 1), open_cfg(), @max_u64 - 1)

    bytes = Enum.sum(Enum.map(lines, &byte_size/1))

    assert bytes <= QuotaExport.snapshot_bound() and
             QuotaExport.snapshot_bound() < 4 * 1024 * 1024

    assert {:ok, %{owners: o}} = feed_all(lines)
    assert length(o) == 4096
    _ = ctx
  end

  test "compact copy values equal refill then clamp through the map path" do
    {:ok, policy} = Quota.config(env("owner_book", %{"MJOLNIR_RELAY_MINT_PER_MIN" => "7"}))

    for _ <- 1..2_000 do
      r = fn -> Enum.random([0, 1, 59_999, 60_000, 123_456_789, @max_u64]) end
      burst = Enum.random([1, 7, 120, @max_u64])

      row = %{
        at: Enum.random([0, 1_000]),
        success: min(r.(), burst),
        success_burst: burst,
        success_numer: rem(r.(), 60_000),
        success_rate: Enum.random([1, 120, 60_000]),
        attempt: min(r.(), burst),
        attempt_burst: burst,
        attempt_numer: rem(r.(), 60_000),
        attempt_rate: Enum.random([1, 60, 60_000])
      }

      now = Enum.random([0, 500, 1_000, 10_000_000])

      for p <- [nil, policy] do
        assert Quota.export_values(row, now, p) == Quota.export_values_reference(row, now, p)
      end
    end
  end

  test "compact copy: huge and invalid owner keys are counted, never decoded or copied", ctx do
    q = quota()
    {:ok, t} = gate(q, owner(1), cfg())
    :ok = settle(q, t, :ok)
    huge = String.duplicate("z", 10 * 1024 * 1024)
    hex = String.duplicate("ab", 32)
    row = :sys.get_state(q).owners[owner(1)]
    noncanonical = "1" <> owner(1)

    :sys.replace_state(q, fn st ->
      bad = for k <- [huge, hex, "short", noncanonical, :atom, {:tuple}], into: %{}, do: {k, row}
      %{st | owners: Map.merge(st.owners, bad)}
    end)

    {time, {:ok, copy}} = :timer.tc(fn -> Quota.export_copy(q, cfg(), 5_000) end)
    assert copy.owners == 7 and copy.unexportable == 6
    assert byte_size(copy.rows) == 144
    assert time < 200_000, "copy took #{time} us"
    {sink, lines} = sink()
    ex = exporter(q, sink, ctx)
    run(ex)
    [snapshot] = assemble(lines.())
    assert snapshot.complete["owners_unexportable"] == 6 and length(snapshot.owners) == 1
  end

  test "worst-case build fits the default build backstop; a tighter one fails it, counted", ctx do
    q = worst_quota()
    {sink, _} = sink()
    tight = exporter(q, sink, ctx, build_heap_words: div(1024 * 1024, 8))
    assert %{failures: 1, sent: 0} = run(tight)
    assert Process.alive?(tight) and Process.alive?(q)
    {sink, lines} = sink()
    # About 50 ms alone; the test helper's 1 s deadline is too tight under a
    # loaded full suite (seen once), and this test is about the heap cap.
    ex = exporter(q, sink, ctx, snapshot_deadline: 10_000)
    stats = run(ex)
    assert %{sent: 1, failures: 0} = stats, "failed: #{inspect(stats.last_failure)}"
    assert [%{owners: o}] = assemble(lines.())
    assert length(o) == 4096
  end

  test "exporter backstop: retained snapshots stay inside it; past it only the exporter dies",
       ctx do
    q = worst_quota()
    # A writer that never finishes: one transmitting, two pending, one dropped.
    {sink, _} = sink(delay: 60_000)
    ex = exporter(q, sink, ctx, write_timeout: 60_000, snapshot_deadline: 60_000)

    assert {:max_heap_size, %{size: words, include_shared_binaries: true}} =
             Process.info(ex, :max_heap_size)

    assert words == QuotaExport.exporter_heap_words()

    for _ <- 1..4 do
      QuotaExport.tick(ex)
      assert wait_until(fn -> not QuotaExport.stats(ex).building end, 10_000)
    end

    stats = QuotaExport.stats(ex)
    assert stats.pending == 2 and stats.transmitting and stats.failures == 1
    held = ex |> Process.info(:binary) |> elem(1) |> Enum.map(&elem(&1, 1)) |> Enum.sum()
    assert held <= 3 * QuotaExport.snapshot_bound(), "exporter holds #{held} bytes"
    assert Process.alive?(ex)
    # Below what three snapshots need, the backstop kills the exporter, never
    # the quota process or the slot.
    s = slot()
    {sink, _} = sink(delay: 60_000)

    small =
      exporter(q, sink, ctx,
        names: s,
        exporter_heap_words: div(2 * 1024 * 1024, 8),
        write_timeout: 60_000,
        snapshot_deadline: 60_000
      )

    mon = Process.monitor(small)

    for _ <- 1..3 do
      try do
        QuotaExport.tick(small)
      catch
        :exit, _ -> :exporter_gone
      end

      Process.sleep(300)
    end

    assert_receive {:DOWN, ^mon, :process, _, :killed}, 10_000
    assert Process.alive?(q)
    # The line it had handed over stays owned by its output worker.
    writer = holder(s, :out)
    assert writer && Process.alive?(writer)
  end

  test "blocked quota: repeated ticks keep one build, a bounded mailbox and process count", ctx do
    q = quota()
    {sink, _} = sink()
    s = slot()
    ex = exporter(q, sink, ctx, names: s, snapshot_deadline: 100, final_deadline: 300)
    :sys.suspend(q)
    before = export_processes()

    for _ <- 1..50 do
      :ok = QuotaExport.tick(ex)
      Process.sleep(5)
    end

    builds = holder(s, :build)
    assert wait_until(fn -> export_processes() - before <= 2 end, 2_000), "export processes grew"
    assert {:message_queue_len, n} = Process.info(ex, :message_queue_len)
    assert n <= 3
    assert wait_until(fn -> not QuotaExport.stats(ex).building end, 1_000)
    stats = QuotaExport.stats(ex)
    assert stats.issued >= 1 and stats.issued == stats.failures and stats.sent == 0
    _ = builds
    :sys.resume(q)
    GenServer.stop(ex, :shutdown)
  end

  test "blocked fsync: one IO process and one dirty IO thread, held until the syscall returns",
       ctx do
    fifo = Path.join(ctx.tmp_dir, "fifo")
    {_, 0} = System.cmd("mkfifo", [fifo])
    # Whatever happens, unblock the reader so the VM can exit: an O_RDWR open
    # of a FIFO never blocks, and closing it gives the reader EOF.
    unblock = fn -> System.cmd("sh", ["-c", "exec 3<>\"$1\"; exec 3>&-", "sh", fifo]) end
    on_exit(unblock)
    # Opening a FIFO with no writer blocks in a real dirty IO call (raw, so
    # the node's file server stays free, as in the product code).
    blocked = fn _dir -> :file.read_file(fifo, [:raw]) && :ok end
    q = quota()
    s = slot()
    {sink, lines} = sink()

    ex =
      exporter(q, sink, ctx,
        names: s,
        dir_sync: blocked,
        snapshot_deadline: 150,
        final_deadline: 300
      )

    QuotaExport.tick(ex)
    assert wait_until(fn -> holder(s, :io) != nil end)
    io = holder(s, :io)
    before = export_processes()

    for _ <- 1..20 do
      :ok = QuotaExport.tick(ex)
      Process.sleep(20)
    end

    # Every tick after the first fails at once: the slot is held by the IO.
    assert holder(s, :io) == io
    assert wait_until(fn -> export_processes() - before <= 1 end, 2_000), "export processes grew"
    stats = QuotaExport.stats(ex)
    # Ticks during our own build are skipped; every attempt after it failed.
    assert stats.failures == stats.issued and stats.issued >= 5
    # Shutdown does not wait for it.
    started = System.monotonic_time(:millisecond)
    GenServer.stop(ex, :shutdown, 5_000)
    assert System.monotonic_time(:millisecond) - started < 700
    assert lines.() == []
    assert Process.alive?(io)
    # The syscall returns: the IO process ends and the slot frees.
    unblock.()
    assert wait_until(fn -> holder(s, :build) == nil and holder(s, :io) == nil end, 3_000)
    {sink, lines} = sink()
    ex2 = exporter(q, sink, ctx, names: s)
    assert %{sent: 1} = run(ex2)
    assert [_] = assemble(lines.())
  end

  # -- parent decision: the export-side relay.env read is bounded --------------

  defp env_text(map), do: Enum.map_join(map, "", fn {k, v} -> "#{k}=#{v}\n" end)

  test "config read from a real file: off reads nothing else, owner_book exports", ctx do
    path = Path.join(ctx.tmp_dir, "relay.env")
    File.write!(path, env_text(env("mint_iroh")))
    state_dir = Path.join(ctx.tmp_dir, "state") |> tap(&File.mkdir_p!/1)
    q = quota()
    {sink, lines} = sink()
    ex = exporter(q, sink, ctx, env: nil, env_path: path, state_dir: state_dir)
    assert %{issued: 1, off: 1, sent: 0, failures: 0} = run(ex)
    assert File.ls!(state_dir) == [] and lines.() == []
    # A missing file is a successful read of nothing: off.
    File.rm!(path)
    assert %{issued: 2, off: 2, failures: 0} = run(ex)
    File.write!(path, env_text(env()))
    assert %{issued: 3, sent: 1, failures: 0} = run(ex)
    assert [%{snapshot_id: 1}] = assemble(lines.())
    assert File.ls!(state_dir) == ["quota-generation"]
  end

  test "config read stall: bounded ticks, restart and shutdown; node file IO goes on; clean recovery",
       ctx do
    fifo = Path.join(ctx.tmp_dir, "relay.env")
    {_, 0} = System.cmd("mkfifo", [fifo])
    unblock = fn -> System.cmd("sh", ["-c", "exec 3<>\"$1\"; exec 3>&-", "sh", fifo]) end
    on_exit(unblock)
    state_dir = Path.join(ctx.tmp_dir, "state") |> tap(&File.mkdir_p!/1)
    q = quota()
    s = slot()
    {sink, lines} = sink()
    opts = [names: s, env: nil, env_path: fifo, state_dir: state_dir, final_deadline: 300]
    ex = exporter(q, sink, ctx, [snapshot_deadline: 150] ++ opts)

    # The read blocks in a real dirty IO call (open of a FIFO with no writer).
    :ok = QuotaExport.tick(ex)
    assert wait_until(fn -> holder(s, :io) != nil end)
    io = holder(s, :io)
    before = export_processes()

    for _ <- 1..50 do
      :ok = QuotaExport.tick(ex)
      Process.sleep(5)
    end

    assert wait_until(fn -> not QuotaExport.stats(ex).building end, 1_000)
    stats = QuotaExport.stats(ex)
    assert stats.issued >= 2 and stats.failures == stats.issued
    assert stats.sent == 0 and stats.off == 0
    assert holder(s, :io) == io and Process.alive?(io)
    assert wait_until(fn -> export_processes() - before <= 1 end, 2_000), "export processes grew"
    # The counter sees the blocked holder itself.
    assert export_processes() >= 1
    assert {:message_queue_len, n} = Process.info(ex, :message_queue_len)
    assert n <= 3

    # The rest of the node's file IO is not held by it.
    probe = Path.join(ctx.tmp_dir, "probe")

    {t, _} =
      :timer.tc(fn ->
        File.write!(probe, "x")
        "x" = File.read!(probe)
        _ = File.ls!(ctx.tmp_dir)
        {_, 0} = System.cmd("true", [])
      end)

    assert t < 1_000_000, "node file IO took #{t} us"

    # Exporter crash and restart: the slot is still held; attempts fail, counted.
    Process.exit(ex, :kill)
    ex2 = exporter(q, sink, ctx, [snapshot_deadline: 150] ++ opts)
    assert %{issued: 1, failures: 1, sent: 0} = run(ex2)
    # Shutdown (with its final attempt) returns by its deadline.
    started = System.monotonic_time(:millisecond)
    GenServer.stop(ex2, :shutdown, 5_000)
    assert System.monotonic_time(:millisecond) - started < 700
    assert holder(s, :io) == io
    assert lines.() == [] and File.ls!(state_dir) == []

    # The read returns: the IO process ends, the slot frees. Its stale result
    # went to a build that is gone and is applied nowhere.
    unblock.()
    assert wait_until(fn -> holder(s, :build) == nil and holder(s, :io) == nil end, 3_000)
    File.rm!(fifo)
    File.write!(fifo, env_text(env()))
    # Every failed attempt of the stalled and the restarted exporter is in the
    # quota's count, once; none is still open.
    owned = owned(q)
    assert owned.failures == stats.failures + 2
    {sink3, lines3} = sink()
    ex3 = exporter(q, sink3, ctx, opts)
    assert %{issued: 1, sent: 1, failures: 0, off: 0} = run(ex3)
    # No copy ever ran during the stall: the first snapshot id is 1; one
    # generation record, no temp files. The marker carries the quota's
    # cumulative failures, not this new exporter's zero.
    [snapshot] = assemble(lines3.())
    assert snapshot.snapshot_id == 1
    assert snapshot.complete["export_failures"] == owned.failures
    assert File.ls!(state_dir) == ["quota-generation"]

    assert File.read!(Path.join(state_dir, "quota-generation")) ==
             "#{snapshot.process_generation}\n"
  end

  # -- review 687b83e8: M1 counter lifetime, M2 file input caps, M3 output ---

  # A sink that fails while `flag` is true.
  defp flaky_sink do
    flag = :atomics.new(1, [])
    {sink, lines} = sink()
    {:fun, ok} = sink

    fun = fn line ->
      if :atomics.get(flag, 1) == 1, do: {:error, :probe}, else: ok.(line)
    end

    {{:fun, fun}, lines, fn on -> :atomics.put(flag, 1, if(on, do: 1, else: 0)) end}
  end

  test "M1: export_failures is the quota incarnation's; exporter restarts never lower it", ctx do
    q = quota()
    {:ok, t} = gate(q, owner(1), cfg())
    :ok = settle(q, t, :ok)
    s = slot()
    {sink, lines, failing} = flaky_sink()

    # The review's probe: fail, succeed, kill the exporter, restart, succeed.
    failing.(true)
    ex = exporter(q, sink, ctx, names: s, final_deadline: 1)
    assert %{failures: 1} = run(ex)
    failing.(false)
    assert %{sent: 1} = run(ex)
    Process.exit(ex, :kill)
    ex = exporter(q, sink, ctx, names: s, final_deadline: 1)
    assert %{sent: 1, failures: 0} = run(ex)

    # Then 20 more restarts with mixed outcomes and kills.
    last =
      Enum.reduce(1..20, ex, fn i, ex ->
        failing.(rem(i, 3) == 0)
        run(ex)
        failing.(false)
        run(ex)
        if rem(i, 2) == 0, do: Process.exit(ex, :kill), else: GenServer.stop(ex, :normal)
        exporter(q, sink, ctx, names: s, final_deadline: 1)
      end)

    GenServer.stop(last, :normal)
    snapshots = assemble(lines.())
    assert Enum.map(snapshots, & &1.process_nonce) |> Enum.uniq() |> length() == 1
    failures = Enum.map(snapshots, & &1.complete["export_failures"])
    assert hd(failures) == 1 and Enum.at(failures, 1) == 1
    assert failures == Enum.sort(failures), "export_failures went backwards: #{inspect(failures)}"
    ids = Enum.map(snapshots, & &1.snapshot_id)
    assert ids == Enum.sort(ids) and ids == Enum.uniq(ids)
    assert owned(q).failures >= List.last(failures)
  end

  test "M1: open attempts of a killed exporter transfer once; late settlements count nothing",
       ctx do
    q = quota()
    for n <- 1..10, do: {:ok, _} = gate(q, owner(n), open_cfg())
    s = slot()
    # A writer that never finishes: one transmitting, two pending.
    {sink, _} = sink(delay: 60_000)
    ex = exporter(q, sink, ctx, names: s, write_timeout: 60_000, snapshot_deadline: 60_000)

    for _ <- 1..3 do
      QuotaExport.tick(ex)
      assert wait_until(fn -> not QuotaExport.stats(ex).building end, 5_000)
    end

    assert %{pending: 2, transmitting: true, failures: 0, open: 3} = QuotaExport.stats(ex)
    assert %{opened: 3, succeeded: 0} = owned(q)
    # While it lives, its three open attempts are not failures (F = O - S - L).
    Process.exit(ex, :kill)
    # Dead: nobody can settle them; they are failures, once, by arithmetic.
    assert owned(q).failures == 3
    # The writer still holds its line (and name); the next exporter's marker
    # carries the 3, and its own attempts are opened and settled once.
    assert holder(s, :out) != nil
    {sink2, lines2} = sink()
    ex2 = exporter(q, sink2, ctx, names: slot(), final_deadline: 1)
    assert %{sent: 1} = run(ex2)
    assert [%{complete: %{"export_failures" => 3}}] = assemble(lines2.())
    assert %{opened: 4, succeeded: 1, failures: 3} = owned(q)
  end

  test "M2: config and generation reads are capped before anything is kept", ctx do
    assert QuotaExport.config_max() == 64 * 1024
    big = Path.join(ctx.tmp_dir, "relay.env")
    File.write!(big, "IGNORED=" <> :binary.copy("x", 24 * 1024 * 1024))
    exact = Path.join(ctx.tmp_dir, "exact")
    File.write!(exact, :binary.copy("a", QuotaExport.config_max()))
    assert {:ok, text} = QuotaExport.read_capped(exact, QuotaExport.config_max())
    assert byte_size(text) == QuotaExport.config_max()
    assert QuotaExport.read_capped(big, QuotaExport.config_max()) == {:error, :too_large}
    assert QuotaExport.read_env(big) == {:error, :config_too_large}

    # Through the production path (slot IO process): the attempt fails, counted,
    # and what that process holds stays near the cap, never the file.
    q = quota()
    s = slot()
    {sink, lines} = sink()
    ex = exporter(q, sink, ctx, names: s, env: nil, env_path: big)
    assert %{issued: 1, failures: 1, sent: 0, off: 0} = run(ex)
    assert lines.() == []
    me = self()

    # The same reader in a plain process, as the io worker runs it.
    spawn(fn ->
      result = QuotaExport.read_env(big)
      {:binary, bins} = Process.info(self(), :binary)
      {:memory, mem} = Process.info(self(), :memory)
      send(me, {:held, result, Enum.sum(Enum.map(bins, &elem(&1, 1))), mem})
    end)

    assert_receive {:held, {:error, :config_too_large}, bins, mem}, 5_000
    assert bins <= 2 * QuotaExport.config_max() + 8 * 1024, "reader held #{bins} binary bytes"
    assert mem <= 1024 * 1024, "reader memory #{mem}"
    assert holder(s, :io) == nil

    # An endless FIFO stream stops at the cap.
    fifo = Path.join(ctx.tmp_dir, "stream")
    {_, 0} = System.cmd("mkfifo", [fifo])

    port =
      Port.open({:spawn_executable, "/bin/sh"}, [
        :binary,
        args: ["-c", "yes 0123456789 > \"$1\"", "sh", fifo]
      ])

    {t, result} = :timer.tc(fn -> QuotaExport.read_capped(fifo, QuotaExport.config_max()) end)
    assert result == {:error, :too_large} and t < 2_000_000
    Port.close(port)

    # The generation record is capped too: a 1 MiB record is refused.
    state_dir = Path.join(ctx.tmp_dir, "state") |> tap(&File.mkdir_p!/1)
    record = Path.join(state_dir, "quota-generation")
    File.write!(record, :binary.copy("9", 1024 * 1024))
    File.chmod!(record, 0o600)
    assert QuotaExport.next_generation(state_dir) == {:error, {:read, :too_large}}
  end

  # An IO server that queues requests and replies only once released.
  defp io_server do
    spawn(fn ->
      receive do
        :release -> :ok
      end

      io_serve([])
    end)
  end

  defp io_serve(got) do
    receive do
      {:io_request, from, ref, req} ->
        data =
          case req do
            {:put_chars, :unicode, d} -> d
            {:put_chars, d} -> d
            {:put_chars, _enc, d} -> d
            _ -> ""
          end

        send(from, {:io_reply, ref, :ok})
        io_serve([IO.iodata_to_binary(data) | got])

      {:lines, to} ->
        send(to, {:lines, Enum.reverse(got)})
        io_serve(got)
    end
  end

  # An exporter whose group leader is `gl`, with the default sink: the
  # production `:standard_io` path, resolved to that group leader.
  defp exporter_with_gl(gl, q, ctx, opts) do
    me = self()

    spawn(fn ->
      Process.group_leader(self(), gl)
      send(me, {:exporter, exporter(q, {:device, :standard_io}, ctx, opts)})
    end)

    assert_receive {:exporter, ex}, 5_000
    ex
  end

  test "M3: a blocked group leader holds at most one exporter request across 100 restarts; recovery",
       ctx do
    q = quota()
    {:ok, t} = gate(q, owner(1), cfg())
    :ok = settle(q, t, :ok)
    s = slot()
    device = io_server()
    max_queue = :counters.new(1, [])
    first = exporter_with_gl(device, q, ctx, names: s, write_timeout: 20, final_deadline: 50)
    run(first)
    holder = holder(s, :out)
    assert holder != nil
    GenServer.stop(first, :normal)

    for _ <- 1..100 do
      ex = exporter_with_gl(device, q, ctx, names: s, write_timeout: 20, final_deadline: 50)
      run(ex)
      GenServer.stop(ex, :normal)
      {:message_queue_len, n} = Process.info(device, :message_queue_len)
      if n > :counters.get(max_queue, 1), do: :counters.put(max_queue, 1, n)
    end

    assert :counters.get(max_queue, 1) == 1
    assert holder(s, :out) == holder
    # Every attempt behind the held request failed and is counted once: the
    # first exporter's tick (its stop makes no final attempt while its own
    # line is out), then 100 ticks and 100 final attempts.
    assert owned(q).failures == 201

    # The IO server answers: the held line completes, the name frees, and the
    # next exporter's snapshot goes out whole.
    send(device, :release)
    assert wait_until(fn -> holder(s, :out) == nil end)
    ex = exporter_with_gl(device, q, ctx, names: s, final_deadline: 1)
    assert %{sent: 1} = run(ex)
    send(device, {:lines, self()})
    assert_receive {:lines, got}
    # The one line held since the first exporter, then one whole snapshot.
    assert length(got) == 1 + 2
    [snapshot] = got |> tl() |> Enum.map(&String.trim_trailing(&1, "\n")) |> assemble()
    assert snapshot.complete["export_failures"] == 201
  end

  test "M3: IO server death ends the request with an error; a raising sink is its own failure",
       ctx do
    q = quota()
    s = slot()
    device = spawn(fn -> receive do: (:die -> exit(:gone)) end)
    ex = exporter_with_gl(device, q, ctx, names: s, write_timeout: 50, final_deadline: 50)
    run(ex)
    assert holder(s, :out) != nil
    send(device, :die)
    assert wait_until(fn -> holder(s, :out) == nil end)
    GenServer.stop(ex, :normal)
    raising = {:fun, fn _ -> raise "sink broke" end}
    ex = exporter(q, raising, ctx, names: s)
    assert %{failures: 1, sent: 0} = run(ex)
    assert holder(s, :out) == nil
  end

  # -- review c2542cca probes, against the unified lifecycle ------------------

  defp name_of(pid) do
    {:registered_name, name} = Process.info(pid, :registered_name)
    name
  end

  test "probe 1: suspended Quota over 500 ticks and 50 exporter restarts holds one copy request, no accounting messages",
       ctx do
    q = quota()
    qn = name_of(q)
    {:ok, t} = gate(q, owner(1), cfg())
    :ok = settle(q, t, :ok)
    s = slot()
    {sink, lines} = sink()
    :sys.suspend(q)
    first = exporter(qn, sink, ctx, names: s, snapshot_deadline: 100, final_deadline: 100)
    :ok = QuotaExport.tick(first)
    assert wait_until(fn -> holder(s, :build) != nil end)
    build = holder(s, :build)
    max_len = :counters.new(1, [])

    Enum.reduce(1..50, first, fn _, ex ->
      for _ <- 1..10, do: :ok = QuotaExport.tick(ex)
      {:message_queue_len, n} = Process.info(q, :message_queue_len)
      if n > :counters.get(max_len, 1), do: :counters.put(max_len, 1, n)
      GenServer.stop(ex, :normal, 2_000)
      exporter(qn, sink, ctx, names: s, snapshot_deadline: 100, final_deadline: 100)
    end)
    |> GenServer.stop(:normal, 2_000)

    assert :counters.get(max_len, 1) == 1
    assert {:messages, [{:"$gen_call", _, {:export_copy, _}}]} = Process.info(q, :messages)
    assert holder(s, :build) == build
    # Every attempt after the first failed closed; all counted in the block.
    # (ticks during an exporter's own pending build are skipped, not attempts)
    %{opened: o, succeeded: 0} = owned(q)
    assert o > 400
    :sys.resume(q)
    # The held request is answered; its build ends and the name frees.
    assert wait_until(fn -> holder(s, :build) == nil end, 3_000)
    ex = exporter(qn, sink, ctx, names: s)
    assert %{sent: 1} = run(ex)
    assert [%{complete: %{"export_failures" => f}}] = assemble(lines.())
    assert f == o
  end

  test "probe 2: Quota-only restart starts a new nonce and block; old attempts never touch it",
       ctx do
    q = quota()
    qn = name_of(q)
    s = slot()
    hold = :atomics.new(1, [])

    blocking =
      {:fun,
       fn _ ->
         Stream.repeatedly(fn -> :atomics.get(hold, 1) end)
         |> Enum.find(&(&1 == 1 || (Process.sleep(10) && false)))

         :ok
       end}

    ex = exporter(qn, blocking, ctx, names: s, write_timeout: 60_000, snapshot_deadline: 60_000)
    QuotaExport.tick(ex)
    assert wait_until(fn -> QuotaExport.stats(ex).writer_busy end)
    old = owned(qn)
    assert %{opened: 1, succeeded: 0} = old
    {_, old_ref} = :persistent_term.get(Quota.export_key(qn))

    # Quota alone restarts (as one_for_one would); the exporter survives.
    Process.unlink(q)
    Process.exit(q, :kill)
    q2 = wait_until(fn -> Process.whereis(qn) == nil end) && quota_named(qn)
    new = owned(q2)
    assert new.nonce != old.nonce and new.opened == 0
    # The old attempt settles in its own block or nowhere: release the write.
    :atomics.put(hold, 1, 1)
    assert wait_until(fn -> not QuotaExport.stats(ex).writer_busy end)
    assert :atomics.get(old_ref, 2) == 1
    assert %{opened: 0, succeeded: 0} = owned(q2)
    # The exporter dies; nothing moves in the new block.
    Process.exit(ex, :kill)
    assert %{opened: 0, succeeded: 0} = owned(q2)
    {sink, lines} = sink()
    ex2 = exporter(qn, sink, ctx, names: slot(), final_deadline: 1)
    assert %{sent: 1} = run(ex2)
    [snapshot] = assemble(lines.())
    assert snapshot.process_nonce == new.nonce and snapshot.snapshot_id == 1
    assert snapshot.complete["export_failures"] == 0
  end

  defp quota_named(name) do
    {:ok, pid} = Quota.start_link(name: name)
    pid
  end

  test "probe 3: supervised restarts with stuck raw IO and stuck output keep one actual holder each",
       ctx do
    # The production shape: Quota and exporter siblings, one_for_one.
    fifo = Path.join(ctx.tmp_dir, "relay.env")
    {_, 0} = System.cmd("mkfifo", [fifo])
    unblock = fn -> System.cmd("sh", ["-c", "exec 3<>\"$1\"; exec 3>&-", "sh", fifo]) end
    on_exit(unblock)
    u = System.unique_integer([:positive])
    qn = :"sup_quota_#{u}"
    en = :"sup_export_#{u}"
    s = slot()
    device = io_server()

    children = [
      {Quota, [name: qn]},
      {QuotaExport,
       [
         name: en,
         quota: qn,
         names: s,
         env: nil,
         env_path: fifo,
         period: :manual,
         state_dir: ctx.tmp_dir,
         snapshot_deadline: 100,
         final_deadline: 100
       ]}
    ]

    me = self()

    spawn(fn ->
      # Output goes to this group leader, inherited by the supervised exporter.
      Process.group_leader(self(), device)
      {:ok, sup} = Supervisor.start_link(children, strategy: :one_for_one, max_restarts: 1_000)
      Process.unlink(sup)
      send(me, {:sup, sup})
    end)

    assert_receive {:sup, sup}
    :ok = QuotaExport.tick(en)
    assert wait_until(fn -> holder(s, :io) != nil end)
    io = holder(s, :io)
    before = export_processes()

    for i <- 1..30 do
      victim = if rem(i, 5) == 0, do: qn, else: en
      restart(victim)
      :ok = QuotaExport.tick(en)
    end

    assert holder(s, :io) == io and Process.alive?(io)
    assert wait_until(fn -> export_processes() - before <= 2 end, 2_000), "export processes grew"
    # The read returns; then a real env lets the supervised exporter export,
    # and its output request blocks at the group leader: one, across restarts.
    unblock.()
    assert wait_until(fn -> holder(s, :io) == nil end, 3_000)
    File.rm!(fifo)
    File.write!(fifo, env_text(env()))
    :ok = QuotaExport.tick(en)
    assert wait_until(fn -> holder(s, :out) != nil end, 3_000)
    out = holder(s, :out)
    max_queue = :counters.new(1, [])

    for _ <- 1..30 do
      restart(en)
      :ok = QuotaExport.tick(en)
      Process.sleep(20)
      {:message_queue_len, n} = Process.info(device, :message_queue_len)
      if n > :counters.get(max_queue, 1), do: :counters.put(max_queue, 1, n)
    end

    assert :counters.get(max_queue, 1) == 1 and holder(s, :out) == out
    send(device, :release)
    assert wait_until(fn -> holder(s, :out) == nil end)
    Supervisor.stop(sup)
  end

  # Kill a supervised child and wait for its replacement.
  defp restart(name) do
    old = Process.whereis(name)
    Process.exit(old, :kill)
    assert wait_until(fn -> Process.whereis(name) not in [nil, old] end)
  end

  test "probe 4: the 3505 ms shutdown repro returns within the absolute 2 s", ctx do
    q = quota()
    {:ok, t} = gate(q, owner(1), cfg())
    :ok = settle(q, t, :ok)
    {sink, _} = sink(delay: 1_000)

    ex =
      exporter(q, sink, ctx,
        final_deadline: 2_000,
        write_timeout: 2_000,
        dir_sync: fn _ -> Process.sleep(1_500) && :ok end
      )

    {us, :ok} = :timer.tc(fn -> GenServer.stop(ex, :normal, 6_000) end)
    took = div(us, 1000)
    assert took <= 2_000 + 250, "stop took #{took} ms"
  end

  test "late results of failed attempts never settle success; O is checked before u64 wraps",
       ctx do
    q = quota()
    {:ok, t} = gate(q, owner(1), cfg())
    :ok = settle(q, t, :ok)
    # A line that times out, then lands: the attempt stays failed.
    {slow, _} = sink(delay: 300)
    ex = exporter(q, slow, ctx, write_timeout: 50, final_deadline: 1)
    assert %{failures: 1, sent: 0} = run(ex)
    Process.sleep(400)
    assert %{opened: 1, succeeded: 0, failures: 1} = owned(q)
    assert %{failures: 1, sent: 0, open: 0} = QuotaExport.stats(ex)
    GenServer.stop(ex, :normal)
    # A build that times out on a suspended Quota, then completes: ignored.
    {sink, lines} = sink()
    ex = exporter(q, sink, ctx, snapshot_deadline: 100, final_deadline: 1)
    :sys.suspend(q)
    :ok = QuotaExport.tick(ex)
    assert wait_until(fn -> QuotaExport.stats(ex).failures == 1 end)
    :sys.resume(q)
    Process.sleep(200)
    assert %{failures: 1, sent: 0, pending: 0, transmitting: false} = QuotaExport.stats(ex)
    assert lines.() == []
    GenServer.stop(ex, :normal)
    before = owned(q)
    # Exhaustion: O at u64 max refuses the attempt without touching a cell.
    {_, ref} = :persistent_term.get(Quota.export_key(q))
    :atomics.put(ref, 1, 0xFFFF_FFFF_FFFF_FFFF)
    ex = exporter(q, sink, ctx, final_deadline: 1)
    assert %{failures: 1, last_failure: :attempts_exhausted, issued: 1} = run(ex)
    assert :atomics.get(ref, 1) == 0xFFFF_FFFF_FFFF_FFFF
    assert :atomics.get(ref, 2) == before.succeeded
  end

  # -- review dd688585 (D1): no new phase after expiry or exporter death -------

  @traced [
    {QuotaExport, :encode, 3},
    {QuotaExport, :next_generation, 2},
    {QuotaExport, :io_worker, 3}
  ]

  # Trace an exporter and everything it spawns (builds, their io workers).
  defp trace_exporter(ex) do
    for mfa <- @traced, do: :erlang.trace_pattern(mfa, true, [:local])
    on_exit(fn -> for mfa <- @traced, do: :erlang.trace_pattern(mfa, false, [:local]) end)
    :erlang.trace(ex, true, [:call, :set_on_spawn])
  end

  defp traced_calls do
    Stream.repeatedly(fn ->
      receive do
        {:trace, _pid, :call, {m, f, args}} -> {m, f, length(args)}
      after
        0 -> nil
      end
    end)
    |> Enum.take_while(& &1)
  end

  test "D1 control: tracing sees generation, io and encode of an ordinary attempt", ctx do
    q = quota()
    {sink, _} = sink()
    ex = exporter(q, sink, ctx, final_deadline: 1)
    trace_exporter(ex)
    assert %{sent: 1} = run(ex)
    calls = traced_calls()

    for {m, f, a} <- @traced, do: assert({m, f, a} in calls, "#{f}/#{a} not traced")
  end

  for {label, deadline_opts, tick?} <- [
        {"default 2 s shutdown", [final_deadline: 2_000], false},
        {"100 ms tick, then stop", [snapshot_deadline: 100, final_deadline: 100], true}
      ] do
    @tag timeout: 30_000
    test "D1: a late Quota reply after #{label} starts no generation, io or encode", ctx do
      q = quota()
      {:ok, t} = gate(q, owner(1), cfg())
      :ok = settle(q, t, :ok)
      s = slot()
      state_dir = Path.join(ctx.tmp_dir, "state") |> tap(&File.mkdir_p!/1)
      {sink, lines} = sink()
      :sys.suspend(q)
      ex = exporter(q, sink, ctx, [names: s, state_dir: state_dir] ++ unquote(deadline_opts))
      trace_exporter(ex)

      if unquote(tick?) do
        :ok = QuotaExport.tick(ex)
        assert wait_until(fn -> QuotaExport.stats(ex).failures == 1 end)
      end

      {us, :ok} = :timer.tc(fn -> GenServer.stop(ex, :normal, 6_000) end)
      assert div(us, 1000) <= Keyword.fetch!(unquote(deadline_opts), :final_deadline) + 250
      build = holder(s, :build)
      assert build != nil and Process.alive?(build)
      # Still pending, uncapped, unlinked: never killed.
      assert {:max_heap_size, %{size: 0}} = Process.info(build, :max_heap_size)
      assert {:links, []} = Process.info(build, :links)
      :sys.resume(q)
      # The request completes; the expired build ends without a next phase.
      assert wait_until(fn -> holder(s, :build) == nil end, 3_000)
      Process.sleep(100)
      assert holder(s, :io) == nil and holder(s, :out) == nil
      assert File.ls!(state_dir) == []
      assert lines.() == []
      calls = traced_calls()
      refute Enum.any?(calls, &(&1 in @traced)), "late phase ran: #{inspect(calls)}"
    end
  end

  test "D1: delayed io and output workers start nothing once expired or orphaned" do
    name = :"d1_io_#{System.unique_integer([:positive])}"
    past = System.monotonic_time(:millisecond) - 1
    future = System.monotonic_time(:millisecond) + 10_000
    dead = spawn(fn -> :ok end)
    ref = Process.monitor(dead)
    assert_receive {:DOWN, ^ref, _, _, _}
    me = self()

    op = fn ->
      send(me, {:ran, Process.whereis(name) == self()})
      :done
    end

    out_sink =
      {:fun,
       fn _ ->
         send(me, {:ran, true})
         :ok
       end}

    run_in = fn f ->
      Task.async(f) |> Task.await()
    end

    # Expired before start, and orphaned (exporter gone): nothing runs, no claim.
    for input <- [%{until: past, exporter: me}, %{until: future, exporter: dead}] do
      assert run_in.(fn -> QuotaExport.io_worker(input, name, op) end) == {:error, :deadline}
      refute_received {:ran, _}
      assert Process.whereis(name) == nil

      assert run_in.(fn ->
               QuotaExport.out_worker(
                 input,
                 name,
                 out_sink,
                 "x"
               )
             end) ==
               {:error, :deadline}

      refute_received {:ran, _}
    end

    # Live and in time: it claims first, then acts.
    assert run_in.(fn -> QuotaExport.io_worker(%{until: future, exporter: me}, name, op) end) ==
             :done

    assert_received {:ran, true}
  end

  test "D1: a multi-line snapshot in flight at shutdown dispatches no line past the bound", ctx do
    q = quota()
    for n <- 1..4096, do: {:ok, _} = gate(q, owner(n), open_cfg())
    {sink, lines} = sink(delay: 100)

    ex =
      exporter(q, sink, ctx,
        write_timeout: 2_000,
        snapshot_deadline: 60_000,
        final_deadline: 500
      )

    :ok = QuotaExport.tick(ex)
    assert wait_until(fn -> QuotaExport.stats(ex).transmitting end, 10_000)
    {us, :ok} = :timer.tc(fn -> GenServer.stop(ex, :normal, 5_000) end)
    took = div(us, 1000)
    assert took <= 500 + 250, "stop took #{took} ms"
    at_stop = length(lines.())
    Process.sleep(1_000)
    # At most the one line already handed over completes after the stop.
    assert length(lines.()) <= at_stop + 1
    assert length(lines.()) < 35
  end

  defp feed_all(lines) do
    Enum.reduce_while(lines, Assembler.new(), fn line, acc ->
      case Assembler.push(acc, line) do
        {:ok, nil, acc} -> {:cont, acc}
        {:ok, snapshot, _} -> {:halt, {:ok, snapshot}}
        {:error, reason, _} -> {:halt, {:error, reason}}
      end
    end)
  end

  describe "assembler" do
    setup ctx do
      q = quota()
      for n <- 1..400, do: {:ok, _} = gate(q, owner(n), open_cfg())
      {sink, lines} = sink()
      ex = exporter(q, sink, ctx)
      run(ex)
      run(ex)

      bodies =
        Enum.map(lines.(), fn l ->
          l |> String.replace_prefix(QuotaExport.prefix(), "") |> String.trim_trailing("\n")
        end)

      half = div(length(bodies), 2)
      %{first: Enum.take(bodies, half), second: Enum.drop(bodies, half)}
    end

    defp feed(lines) do
      Enum.reduce_while(lines, Assembler.new(), fn line, acc ->
        case Assembler.push(acc, line) do
          {:ok, nil, acc} -> {:cont, acc}
          {:ok, snapshot, _} -> {:halt, {:ok, snapshot}}
          {:error, reason, _} -> {:halt, {:error, reason}}
        end
      end)
      |> case do
        {:ok, _} = ok -> ok
        {:error, _} = err -> err
        %Assembler{} -> {:error, :incomplete}
      end
    end

    test "accepts a whole snapshot and rejects partial, mixed, duplicate, malformed", %{
      first: first,
      second: second
    } do
      assert {:ok, %{owners: owners}} = feed(first)
      assert length(owners) == 400
      assert length(first) >= 3
      assert feed(List.delete_at(first, 1)) == {:error, :incomplete}
      assert feed(Enum.drop(first, -1)) == {:error, :incomplete}
      assert feed(List.replace_at(first, 1, Enum.at(second, 1))) == {:error, :mixed}
      assert feed(List.insert_at(first, 2, Enum.at(first, 1))) == {:error, :duplicate}
      marker = List.last(first)
      tampered = String.replace(marker, ~s("owners":400), ~s("owners":401))
      assert feed(Enum.drop(first, -1) ++ [tampered]) == {:error, :incomplete}
      row_line = hd(first)

      assert feed([String.replace(row_line, ~s("units":"mints"), ~s("units":"bytes"))]) ==
               {:error, :header}

      assert feed([
               String.replace(row_line, ~s("admitted":), ~s("admitted":0,"admitted":),
                 global: false
               )
             ]) == {:error, :schema}

      assert feed([String.replace(row_line, ~s("ok":), ~s("extra":1,"ok":), global: false)]) ==
               {:error, :schema}

      assert feed([String.replace(row_line, ~r/"ok":\d+/, ~s("ok":-5), global: false)]) ==
               {:error, :schema}

      assert feed([String.replace(row_line, ~r/"ok":\d+/, ~s("ok":1.5), global: false)]) ==
               {:error, :schema}

      assert feed([String.replace(row_line, ~r/"ok":\d+/, ~s("ok":null), global: false)]) ==
               {:error, :schema}

      assert feed([String.replace(row_line, ~s("owners":[), ~s("owners":["x",), global: false)]) ==
               {:error, :schema}

      assert feed([
               String.replace(row_line, ~r/"owner":"[^"]+"/, ~s("owner":"abc"), global: false)
             ]) == {:error, :shape}

      assert feed(["not json"]) == {:error, :schema}
      assert feed([String.duplicate("x", QuotaExport.batch_max() + 1)]) == {:error, :too_large}
    end
  end
end
