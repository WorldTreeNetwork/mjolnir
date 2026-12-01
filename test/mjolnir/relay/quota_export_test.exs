defmodule Mjolnir.Relay.QuotaExportTest do
  use ExUnit.Case, async: true

  alias Mjolnir.Relay.{Quota, QuotaExport}
  alias Mjolnir.Relay.QuotaExport.Assembler

  @moduletag :tmp_dir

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

  defp exporter(quota, sink, ctx, opts \\ []) do
    opts =
      Keyword.merge(
        [
          name: :"export_#{System.unique_integer([:positive])}",
          period: :manual,
          quota: quota,
          sink: sink,
          env: env(),
          state_dir: ctx.tmp_dir,
          write_timeout: 200,
          snapshot_deadline: 1_000,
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
    copy = Quota.export_copy(q)
    after_copy = :sys.get_state(q)
    assert Map.delete(before, :last) == Map.delete(after_copy, :last)
    [{_, row}] = copy.rows
    assert {row.admitted, row.ok, row.inflight} == {2, 1, 1}
    assert copy.global == 1
    assert is_integer(copy.incarnation)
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
      stats = QuotaExport.tick(ex)
      assert stats.issued == 0 and stats.failures == 0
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
    stats = QuotaExport.tick(ex)
    assert stats.sent == 1 and stats.failures == 0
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
    QuotaExport.tick(ex)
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

    for _ <- 1..15, do: QuotaExport.tick(ex)
    Task.await_many(workers, 30_000)
    QuotaExport.tick(ex)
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
    stats = QuotaExport.tick(ex)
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
    stats = QuotaExport.tick(ex)
    assert stats.failures == 1 and stats.writer_busy
    # While busy, snapshots queue: at most two, the oldest dropped and counted.
    for _ <- 1..3, do: QuotaExport.tick(ex)
    stats = QuotaExport.stats(ex)
    assert stats.pending == 2
    assert stats.failures == 2
    # Only the first line was ever handed to the writer.
    Process.sleep(700)
    assert length(lines.()) <= 2
    assert stats.issued == 4
  end

  test "shutdown with a hung writer returns by its deadline", ctx do
    q = quota()
    for n <- 1..50, do: {:ok, _} = gate(q, owner(n), open_cfg())
    {sink, _} = sink(delay: 10_000)
    ex = exporter(q, sink, ctx, write_timeout: 50, final_deadline: 300)
    QuotaExport.tick(ex)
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
    QuotaExport.tick(ex)
    QuotaExport.tick(ex)
    [a, b] = assemble(lines.())
    assert a.process_generation == b.process_generation
    assert b.snapshot_id == a.snapshot_id + 1
    GenServer.stop(q)
    q2 = quota()
    {sink2, lines2} = sink()
    ex2 = exporter(q2, sink2, ctx)
    QuotaExport.tick(ex2)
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
    File.mkdir!(Path.join(dir, "quota-generation.tmp"))
    assert {:error, :tmp_not_a_file} = QuotaExport.next_generation(dir)
    assert File.read!(record) == "#{g2}\n"
    File.rmdir!(Path.join(dir, "quota-generation.tmp"))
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
    stats = QuotaExport.tick(ex)
    assert stats.failures == 1 and stats.sent == 0 and lines.() == []
  end

  test "snapshot id exhaustion fails closed", ctx do
    q = quota()
    {sink, _} = sink()
    ex = exporter(q, sink, ctx)
    QuotaExport.set_next_id(ex, 0xFFFF_FFFF_FFFF_FFFF)
    stats = QuotaExport.tick(ex)
    assert stats.failures == 1 and stats.sent == 0
  end

  describe "assembler" do
    setup ctx do
      q = quota()
      for n <- 1..400, do: {:ok, _} = gate(q, owner(n), open_cfg())
      {sink, lines} = sink()
      ex = exporter(q, sink, ctx)
      QuotaExport.tick(ex)
      QuotaExport.tick(ex)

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
