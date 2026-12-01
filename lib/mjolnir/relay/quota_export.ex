defmodule Mjolnir.Relay.QuotaExport do
  @moduledoc """
  Mint quota snapshot, phase `owner_book` only. Design:
  `openspec/changes/add-relay-metering/carry/mint-export.md`.

  An event-driven process. Each tick captures the phase and policy once from
  `relay.env`, then builds the snapshot in a supervised task under one
  whole-snapshot deadline (quota copy, generation, encode). Lines go one at a
  time to a single writer process; each line has its own timeout message, so
  this process never blocks and handles shutdown at any point. At most two
  completed snapshots wait. A snapshot that is not fully written counts once in
  `export_failures`. `terminate/2` works under one absolute deadline for
  everything (in-flight build, current transmission, pending, final snapshot)
  and always reaps the writer. A snapshot never changes a quota row.
  """
  use GenServer

  alias Mjolnir.Relay.Quota

  @batch_max 32 * 1024
  @snapshot_max 4 * 1024 * 1024
  @row_max 512
  @pending 2
  @prefix "mint_quota_export "
  @format 2
  @u64 0x1_0000_0000_0000_0000
  @row_keys ~w(admitted ok failed cancelled refused_limited refused_attempt refused_busy inflight
               success success_burst success_numer attempt attempt_burst attempt_numer)a

  @defaults [
    period: 60_000,
    write_timeout: 2_000,
    snapshot_deadline: 5_000,
    final_deadline: 2_000,
    # Enforced heap cap of a build task, shared binaries included (words).
    build_heap_words: div(16 * 1024 * 1024, 8),
    quota: Quota,
    device: :standard_io
  ]

  def batch_max, do: @batch_max
  def snapshot_max, do: @snapshot_max
  def prefix, do: @prefix

  def child_spec(opts) do
    %{
      id: __MODULE__,
      start: {__MODULE__, :start_link, [opts]},
      restart: :permanent,
      shutdown: 4_000,
      type: :worker
    }
  end

  def start_link(opts \\ []) do
    {name, opts} = Keyword.pop(opts, :name, __MODULE__)
    GenServer.start_link(__MODULE__, opts, name: name)
  end

  @doc "Counters: `%{failures:, sent:, issued:, pending:, writer_busy:, building:, transmitting:}`. `issued` counts started attempts."
  def stats(server \\ __MODULE__), do: GenServer.call(server, :stats)

  @doc "Start one tick now (tests and operators). Returns at once; see `settle/2`."
  def tick(server \\ __MODULE__), do: GenServer.cast(server, :tick)

  @doc "Wait until no build, transmission, or pending snapshot remains, or `timeout`. Returns stats."
  def settle(server \\ __MODULE__, timeout \\ 15_000) do
    until = System.monotonic_time(:millisecond) + timeout

    Stream.repeatedly(fn -> stats(server) end)
    |> Enum.reduce_while(nil, fn stats, _ ->
      cond do
        not stats.building and not stats.transmitting and stats.pending == 0 -> {:halt, stats}
        System.monotonic_time(:millisecond) > until -> {:halt, stats}
        true -> Process.sleep(5) && {:cont, nil}
      end
    end)
  end

  # -- process ---------------------------------------------------------------

  @impl true
  def init(opts) do
    Process.flag(:trap_exit, true)
    opts = Keyword.merge(@defaults, opts)
    opts = Keyword.put_new_lazy(opts, :env_path, &env_path/0)
    opts = Keyword.put_new_lazy(opts, :state_dir, &state_dir/0)
    sink = Keyword.get(opts, :sink, {:device, opts[:device]})
    {:ok, tasks} = Task.Supervisor.start_link()
    writer = spawn_link(fn -> writer_loop(sink) end)

    state = %{
      opts: opts,
      tasks: tasks,
      writer: writer,
      # Ref of the line the writer holds, until it answers (even after a timeout).
      busy: nil,
      pending: :queue.new(),
      # %{task:, timer:} while a snapshot is being built.
      building: nil,
      # %{snapshot:, lines:, ref:, until:} while a snapshot is being written.
      current: nil,
      issued: 0,
      failures: 0,
      sent: 0,
      # {process_nonce, generation | :failed}, the ordering hint for one nonce
      generation: nil
    }

    if opts[:period] != :manual, do: Process.send_after(self(), :tick, opts[:period])
    {:ok, state}
  end

  @impl true
  def handle_call(:stats, _from, state), do: {:reply, public_stats(state), state}

  @impl true
  def handle_cast(:tick, state), do: {:noreply, start_build(state)}

  @impl true
  def handle_info(:tick, state) do
    Process.send_after(self(), :tick, state.opts[:period])
    {:noreply, start_build(state)}
  end

  def handle_info({ref, result}, %{building: %{task: %Task{ref: ref}} = b} = state) do
    Process.demonitor(ref, [:flush])
    Process.cancel_timer(b.timer)
    state = %{state | building: nil}

    state =
      case result do
        {:ok, snapshot, generation} ->
          state |> Map.put(:generation, generation) |> enqueue(snapshot) |> pump()

        {:error, _reason, generation} ->
          fail(%{state | generation: generation})
      end

    {:noreply, state}
  end

  def handle_info({:build_timeout, ref}, %{building: %{task: %Task{ref: ref} = task}} = state) do
    abandon(task)
    {:noreply, fail(%{state | building: nil})}
  end

  def handle_info({:DOWN, ref, :process, _, _}, %{building: %{task: %Task{ref: ref}} = b} = state) do
    Process.cancel_timer(b.timer)
    {:noreply, fail(%{state | building: nil})}
  end

  def handle_info({:written, ref, result}, %{busy: ref} = state) do
    {:noreply, state |> Map.put(:busy, nil) |> line_done(ref, result) |> pump()}
  end

  def handle_info({:line_timeout, ref}, %{current: %{ref: ref}} = state) do
    # The writer keeps the line (busy stays set); this snapshot is lost.
    {:noreply, fail(%{state | current: nil})}
  end

  def handle_info({:EXIT, writer, reason}, %{writer: writer} = state) do
    {:stop, {:writer_exited, reason}, %{state | writer: nil}}
  end

  def handle_info(_msg, state), do: {:noreply, state}

  @impl true
  def terminate(_reason, state) do
    until = deadline(state.opts[:final_deadline])

    # An unfinished build is discarded (its id was issued: count it).
    state =
      case state.building do
        nil ->
          state

        b ->
          abandon(b.task)
          Process.cancel_timer(b.timer)
          fail(%{state | building: nil})
      end

    # Finish what is being written and what is pending, then one final snapshot.
    state = finish_sync(state, until)

    state =
      if state.busy == nil and remaining(until) > 0 do
        case capture(state.opts) do
          {:ok, cfg} ->
            case build_now(state, cfg, until) do
              {:ok, snapshot, state} -> finish_sync(enqueue(state, snapshot), until)
              {:error, state} -> state
            end

          :off ->
            state
        end
      else
        state
      end

    stop_writer(state, until)
    :ok
  end

  defp public_stats(state) do
    %{
      failures: state.failures,
      sent: state.sent,
      issued: state.issued,
      pending: :queue.len(state.pending),
      writer_busy: state.busy != nil,
      building: state.building != nil,
      transmitting: state.current != nil
    }
  end

  # -- phase -----------------------------------------------------------------

  # The phase and policy, read once per attempt.
  @doc false
  def capture(opts) do
    with {:ok, env} <- current_env(opts),
         true <- owner_book?(env),
         {:ok, cfg} <- Quota.config(env) do
      {:ok, cfg}
    else
      _ -> :off
    end
  end

  defp current_env(opts) do
    case Keyword.get(opts, :env) do
      env when is_map(env) -> {:ok, env}
      nil -> read_env(opts[:env_path])
    end
  end

  defp owner_book?(env) do
    Map.get(env, "MJOLNIR_RELAY_LIMITS") == "true" and
      Map.get(env, "MJOLNIR_RELAY_LIMITS_PHASE") == "owner_book"
  end

  # The mint's own env reading (`Mjolnir.Relay.Mint`), for the phase only.
  @doc false
  def read_env(path) do
    case File.read(path) do
      {:ok, text} ->
        map =
          text
          |> String.split("\n", trim: true)
          |> Enum.reduce(%{}, fn line, acc ->
            case String.split(line, "=", parts: 2) do
              [k, v] -> Map.put(acc, String.trim(k), unquote_env(v))
              _ -> acc
            end
          end)

        {:ok, map}

      {:error, _} ->
        {:error, :no_env}
    end
  end

  defp unquote_env(value) do
    trimmed = String.trim(to_string(value))

    case trimmed do
      <<quote::utf8, rest::binary>> when quote in [?", ?'] ->
        size = byte_size(rest)

        if size > 0 and binary_part(rest, size - 1, 1) == <<quote>>,
          do: binary_part(rest, 0, size - 1),
          else: trimmed

      _ ->
        trimmed
    end
  end

  defp env_path do
    Application.get_env(:mjolnir, :relay_mint_env_path) || "/etc/mjolnir-relay/relay.env"
  end

  defp state_dir do
    Application.get_env(:mjolnir, :relay_quota_state_dir) || "/var/lib/mjolnir/relay-mint"
  end

  # -- build -----------------------------------------------------------------

  defp fail(state), do: %{state | failures: state.failures + 1}

  # One constructing at a time; a tick during a build is skipped.
  defp start_build(%{building: b} = state) when b != nil, do: state

  defp start_build(state) do
    case capture(state.opts) do
      {:ok, cfg} ->
        until = deadline(state.opts[:snapshot_deadline])
        task = spawn_build(state, cfg, until)
        timer = Process.send_after(self(), {:build_timeout, task.ref}, remaining(until))
        %{state | building: %{task: task, timer: timer}, issued: state.issued + 1}

      :off ->
        state
    end
  end

  # Synchronous build for `terminate/2`, bounded by `until`. A task that is
  # still running at the deadline is abandoned, never awaited.
  defp build_now(state, cfg, until) do
    task = spawn_build(state, cfg, until)
    state = %{state | issued: state.issued + 1}

    case Task.yield(task, remaining(until)) do
      {:ok, {:ok, snapshot, generation}} ->
        {:ok, snapshot, %{state | generation: generation}}

      {:ok, {:error, _, generation}} ->
        {:error, fail(%{state | generation: generation})}

      {:exit, _} ->
        {:error, fail(state)}

      nil ->
        abandon(task)
        {:error, fail(state)}
    end
  end

  defp spawn_build(state, cfg, until) do
    input = %{
      quota: state.opts[:quota],
      state_dir: state.opts[:state_dir],
      dir_sync: Keyword.get(state.opts, :dir_sync, &sync_dir/1),
      heap: state.opts[:build_heap_words],
      cfg: cfg,
      until: until,
      failures: state.failures,
      generation: state.generation
    }

    Task.Supervisor.async_nolink(state.tasks, fn -> build_task(input) end)
  end

  # Kill without waiting: a task stuck in a dirty IO call (an fsync) dies
  # only when that call returns, and nothing here may wait for it. A late
  # reply or DOWN is dropped by the catch-all `handle_info/2`.
  defp abandon(%Task{pid: pid, ref: ref}) do
    Process.demonitor(ref, [:flush])
    Process.exit(pid, :kill)
    :ok
  end

  # Runs in a task: copy, generation, encode. Returns the generation latch too.
  # The heap cap (shared binaries included) is enforced by the VM: past it the
  # task is killed and the attempt counts as one failure.
  defp build_task(input) do
    Process.flag(:max_heap_size, %{
      size: input.heap,
      kill: true,
      error_logger: false,
      include_shared_binaries: true
    })

    with {:ok, copy} <- copy(input),
         {:ok, generation, latch} <-
           generation(input.generation, copy.process_nonce, input.state_dir, input.dir_sync) do
      %{snapshot_id: id, process_nonce: nonce} = copy

      case encode(copy, input.cfg, generation, input.failures) do
        {:ok, lines} ->
          {:ok, %{id: id, nonce: nonce, generation: generation, lines: lines}, latch}

        {:error, reason} ->
          {:error, reason, latch}
      end
    else
      {:error, reason, latch} -> {:error, reason, latch}
      {:error, reason} -> {:error, reason, input.generation}
    end
  end

  defp copy(input) do
    timeout = remaining(input.until)

    try do
      if timeout > 0,
        do: Quota.export_copy(input.quota, input.cfg, timeout),
        else: {:error, :deadline}
    catch
      :exit, reason -> {:error, {:copy, reason}}
    end
  end

  # The ordering hint for one nonce: reuse it, a latched failure, or allocate.
  # A failure is latched for the nonce (until the quota restarts).
  defp generation({nonce, :failed} = latch, nonce, _dir, _sync),
    do: {:error, :generation_failed, latch}

  defp generation({nonce, generation} = latch, nonce, _dir, _sync),
    do: {:ok, generation, latch}

  defp generation(_latch, nonce, dir, sync) when is_binary(nonce) do
    case next_generation(dir, sync) do
      {:ok, generation} -> {:ok, generation, {nonce, generation}}
      {:error, reason} -> {:error, {:generation, reason}, {nonce, :failed}}
    end
  end

  @doc """
  An ordering hint recorded in `dir/quota-generation`: `max(last + 1,
  wall-clock ms)`. It is not identity (identity is `process_nonce` plus
  `snapshot_id`); storage rollback or a clock step can repeat it. The record
  must be a regular file of this user, not group- or other-writable, holding
  only digits. It is replaced by an exclusive 0600 temp file with a unique
  name, synced, renamed over the record, and the directory is synced with
  `sync_dir/1`. Any failure is an error.
  """
  def next_generation(dir, sync \\ &sync_dir/1) do
    path = Path.join(dir, "quota-generation")

    tmp =
      Path.join(dir, "quota-generation.#{System.pid()}.#{System.unique_integer([:positive])}.tmp")

    with {:ok, previous} <- read_generation(path),
         {:ok, next} <- advance(previous),
         :ok <- write_synced(tmp, "#{next}\n"),
         :ok <- rename(tmp, path),
         :ok <- sync.(dir) do
      {:ok, next}
    end
  end

  defp rename(tmp, path) do
    case File.rename(tmp, path) do
      :ok ->
        :ok

      {:error, reason} ->
        File.rm(tmp)
        {:error, {:rename, reason}}
    end
  end

  @doc """
  fsync a directory in the VM, no external program: `:file.open/2` with
  `:directory` (OTP 23+) opens the directory itself and `:file.sync/1` calls
  fsync on that descriptor (`F_FULLFSYNC` on macOS). Every step's return is
  checked. The call runs on a dirty IO scheduler and cannot be interrupted;
  its time bound is the build deadline, at which the build is abandoned.
  """
  def sync_dir(dir) do
    case :file.open(dir, [:read, :raw, :directory]) do
      {:ok, fd} ->
        result = :file.sync(fd)
        closed = :file.close(fd)

        case {result, closed} do
          {:ok, :ok} -> :ok
          {:ok, {:error, reason}} -> {:error, {:sync_dir, :close, reason}}
          {{:error, reason}, _} -> {:error, {:sync_dir, :sync, reason}}
        end

      {:error, reason} ->
        {:error, {:sync_dir, :open, reason}}
    end
  end

  defp read_generation(path) do
    case File.lstat(path) do
      {:error, :enoent} ->
        {:ok, nil}

      {:error, reason} ->
        {:error, {:read, reason}}

      {:ok, %File.Stat{type: :regular, mode: mode, uid: uid}} ->
        cond do
          Bitwise.band(mode, 0o022) != 0 -> {:error, :permissions}
          uid != own_uid() -> {:error, :permissions}
          true -> parse_generation(File.read(path))
        end

      {:ok, _} ->
        {:error, :permissions}
    end
  end

  defp parse_generation({:ok, text}) do
    digits = String.trim_trailing(text, "\n")

    if digits =~ ~r/\A(0|[1-9][0-9]{0,19})\z/ do
      case Integer.parse(digits) do
        {n, ""} when n < 0xFFFF_FFFF_FFFF_FFFF -> {:ok, n}
        {_, ""} -> {:error, :exhausted}
        _ -> {:error, :corrupt}
      end
    else
      {:error, :corrupt}
    end
  end

  defp parse_generation({:error, reason}), do: {:error, {:read, reason}}

  defp advance(previous) do
    now = System.os_time(:millisecond)
    next = if previous, do: max(previous + 1, now), else: max(now, 1)
    if next < 0xFFFF_FFFF_FFFF_FFFF, do: {:ok, next}, else: {:error, :exhausted}
  end

  defp write_synced(tmp, text) do
    with {:ok, io} <- File.open(tmp, [:write, :exclusive, :binary, :raw]),
         :ok <- File.chmod(tmp, 0o600),
         :ok <- :file.write(io, text),
         :ok <- :file.sync(io),
         :ok <- File.close(io) do
      :ok
    else
      {:error, reason} -> {:error, {:write, reason}}
    end
  end

  defp own_uid do
    case File.stat("/proc/self") do
      {:ok, %File.Stat{uid: uid}} -> uid
      _ -> own_uid_fallback()
    end
  end

  defp own_uid_fallback do
    probe = Path.join(System.tmp_dir!(), "mj-uid-#{System.unique_integer([:positive])}")

    try do
      File.write!(probe, "")
      File.stat!(probe).uid
    after
      File.rm(probe)
    end
  end

  # -- encode ----------------------------------------------------------------

  @doc """
  Encode a copy. Counters are BEAM integers; a value at or above 2^64 cannot be
  represented in the u64 schema, so the whole snapshot fails (`:counter_overflow`,
  counted once) instead of saturating one counter and breaking
  `admitted = ok + failed + cancelled + inflight`. Checked before any field is
  turned into text.
  """
  def encode(copy, cfg, generation, failures) do
    cond do
      not nonce?(copy.process_nonce) -> {:error, :nonce}
      overflow?(copy, failures) -> {:error, :counter_overflow}
      true -> encode_checked(copy, cfg, generation, failures)
    end
  end

  @doc false
  def nonce?(nonce), do: is_binary(nonce) and nonce =~ ~r/\A[0-9a-f]{32}\z/

  defp overflow?(copy, failures) do
    big = fn n -> not (is_integer(n) and n >= 0 and n < @u64) end

    big.(failures) or big.(copy.snapshot_id) or big.(copy.global) or
      big.(copy.refused_owner_table_full) or
      Enum.any?(copy.rows, fn {_owner, row} -> Enum.any?(@row_keys, &big.(Map.get(row, &1))) end)
  end

  # The copy is turned into row binaries first and then dropped, and the heap
  # collected, so the copied terms and the output lines never coexist.
  defp encode_checked(copy, cfg, generation, failures) do
    head = {copy.process_nonce, generation, copy.snapshot_id}
    %{refused_owner_table_full: refused_full, global: global} = copy
    table_full = length(copy.rows) >= cfg.max_owners

    {rows, unexportable} =
      copy.rows
      |> Enum.sort_by(&elem(&1, 0))
      |> Enum.reduce({[], 0}, fn {owner, row}, {acc, bad} ->
        if canonical_owner?(owner), do: {[row_json(owner, row) | acc], bad}, else: {acc, bad + 1}
      end)

    rows = Enum.reverse(rows)
    :erlang.garbage_collect()

    if Enum.any?(rows, &(byte_size(&1) > @row_max)) do
      {:error, :row_too_large}
    else
      batches = pack(rows)
      total = length(batches) + 1
      owners = length(rows)

      complete = %{
        owners: owners,
        max_owners: cfg.max_owners,
        owner_table_full: table_full,
        owners_unexportable: unexportable,
        refused_owner_table_full: refused_full,
        inflight_global: global,
        per_min: cfg.per_min,
        fail_per_min: cfg.fail_per_min,
        fail_burst: cfg.fail_burst,
        inflight_cap: cfg.inflight,
        inflight_global_cap: cfg.inflight_global,
        export_failures: failures
      }

      lines =
        batches
        |> Enum.with_index()
        |> Enum.map(fn {batch, index} ->
          IO.iodata_to_binary([
            header(head, index, total),
            ~s("owners":[),
            Enum.intersperse(batch, ","),
            "]}"
          ])
        end)

      marker =
        IO.iodata_to_binary([
          header(head, total - 1, total),
          ~s("complete":),
          complete_json(complete),
          "}"
        ])

      lines = lines ++ [marker]

      cond do
        Enum.any?(lines, &(byte_size(&1) > @batch_max)) -> {:error, :line_too_large}
        Enum.sum(Enum.map(lines, &byte_size/1)) > @snapshot_max -> {:error, :snapshot_too_large}
        true -> {:ok, lines}
      end
    end
  end

  defp canonical_owner?(owner) when is_binary(owner) and byte_size(owner) <= 44 do
    Mjolnir.Deploy.Owner.mint_owner(owner) == {:ok, owner} and
      owner =~ ~r/\A[1-9A-HJ-NP-Za-km-z]+\z/
  end

  defp canonical_owner?(_), do: false

  @doc false
  def row_keys, do: ["owner" | Enum.map(@row_keys, &Atom.to_string/1)]

  defp row_json(owner, row) do
    fields =
      Enum.map(@row_keys, fn key ->
        [?", Atom.to_string(key), ?", ?:, Integer.to_string(Map.fetch!(row, key))]
      end)

    IO.iodata_to_binary([~s({"owner":"), owner, ?", ?,, Enum.intersperse(fields, ","), ?}])
  end

  @complete_keys ~w(owners max_owners owner_table_full owners_unexportable refused_owner_table_full
                    inflight_global per_min fail_per_min fail_burst inflight_cap inflight_global_cap
                    export_failures)a

  @doc false
  def complete_keys, do: Enum.map(@complete_keys, &Atom.to_string/1)

  defp complete_json(complete) do
    fields =
      Enum.map(@complete_keys, fn key ->
        value =
          case Map.fetch!(complete, key) do
            true -> "true"
            false -> "false"
            n when is_integer(n) -> Integer.to_string(n)
          end

        [?", Atom.to_string(key), ?", ?:, value]
      end)

    [?{, Enum.intersperse(fields, ","), ?}]
  end

  defp header({nonce, generation, id}, index, total) do
    ~s({"format":#{@format},"kind":"mint_quota","units":"mints","process_nonce":"#{nonce}","process_generation":#{generation},"snapshot_id":#{id},"batch_index":#{index},"total_batches":#{total},)
  end

  # Rows into batches of at most `@batch_max` bytes with their header.
  defp pack(rows) do
    limit = @batch_max - 256

    {batches, current, _size} =
      Enum.reduce(rows, {[], [], 0}, fn row, {batches, current, size} ->
        add = byte_size(row) + 1

        if current != [] and size + add > limit do
          {[Enum.reverse(current) | batches], [row], add}
        else
          {batches, [row | current], size + add}
        end
      end)

    batches = if current == [], do: batches, else: [Enum.reverse(current) | batches]
    Enum.reverse(batches)
  end

  # -- pipeline --------------------------------------------------------------

  defp enqueue(state, snapshot) do
    queue = :queue.in(snapshot, state.pending)

    if :queue.len(queue) > @pending do
      {_, queue} = :queue.out(queue)
      fail(%{state | pending: queue})
    else
      %{state | pending: queue}
    end
  end

  # Start the next pending snapshot when nothing is being written and the
  # writer holds no line.
  defp pump(%{current: nil, busy: nil} = state) do
    case :queue.out(state.pending) do
      {{:value, snapshot}, rest} ->
        until = deadline(state.opts[:snapshot_deadline])

        send_line(%{
          state
          | pending: rest,
            current: %{snapshot: snapshot, lines: snapshot.lines, ref: nil, until: until}
        })

      {:empty, _} ->
        state
    end
  end

  defp pump(state), do: state

  defp send_line(%{current: %{lines: [line | _], until: until} = current} = state) do
    wait = min(state.opts[:write_timeout], remaining(until))

    if wait > 0 do
      ref = make_ref()
      send(state.writer, {:line, self(), ref, [@prefix, line, ?\n]})
      Process.send_after(self(), {:line_timeout, ref}, wait)
      %{state | busy: ref, current: %{current | ref: ref}}
    else
      fail(%{state | current: nil})
    end
  end

  defp line_done(%{current: %{ref: ref, lines: [_ | rest]} = current} = state, ref, :ok) do
    case rest do
      [] -> %{state | current: nil, sent: state.sent + 1}
      _ -> send_line(%{state | current: %{current | lines: rest}})
    end
  end

  defp line_done(%{current: %{ref: ref}} = state, ref, _error), do: fail(%{state | current: nil})

  # A late answer to a line whose snapshot already timed out.
  defp line_done(state, _ref, _result), do: state

  # Synchronous completion for `terminate/2`, by `until`.
  defp finish_sync(state, until) do
    state = pump(state)

    cond do
      state.busy == nil and state.current == nil and :queue.is_empty(state.pending) ->
        state

      state.busy == nil and state.current == nil ->
        finish_sync(state, until)

      true ->
        busy = state.busy

        receive do
          {:written, ^busy, result} ->
            finish_sync(state |> Map.put(:busy, nil) |> line_done(busy, result), until)
        after
          remaining(until) ->
            # Out of time: whatever is unsent is counted once.
            unsent = :queue.len(state.pending) + if(state.current, do: 1, else: 0)
            %{state | pending: :queue.new(), current: nil, failures: state.failures + unsent}
        end
    end
  end

  # The writer never outlives the exporter. An idle writer stops; a writer
  # blocked in an IO request is killed (that request, at most one line, may
  # still be written by the group leader).
  defp stop_writer(%{writer: nil}, _until), do: :ok

  defp stop_writer(%{writer: writer, busy: busy}, until) do
    mon = Process.monitor(writer)
    Process.unlink(writer)

    if busy == nil, do: send(writer, :stop), else: Process.exit(writer, :kill)

    receive do
      {:DOWN, ^mon, :process, _, _} -> :ok
    after
      min(remaining(until), 100) ->
        Process.exit(writer, :kill)

        receive do
          {:DOWN, ^mon, :process, _, _} -> :ok
        after
          100 -> :ok
        end
    end
  end

  defp deadline(ms), do: System.monotonic_time(:millisecond) + ms
  defp remaining(until), do: max(until - System.monotonic_time(:millisecond), 0)

  # The only process that writes export lines.
  defp writer_loop(sink) do
    receive do
      :stop ->
        :ok

      {:line, from, ref, iodata} ->
        result =
          try do
            write(sink, iodata)
          catch
            kind, reason -> {:error, {kind, reason}}
          end

        send(from, {:written, ref, result})
        writer_loop(sink)
    end
  end

  defp write({:device, device}, iodata) do
    case IO.binwrite(device, iodata) do
      :ok -> :ok
      other -> {:error, other}
    end
  end

  defp write({:fun, fun}, iodata), do: fun.(IO.iodata_to_binary(iodata))
end

defmodule Mjolnir.Relay.QuotaExport.Assembler do
  @moduledoc """
  Reference consumer for mint quota snapshot lines (without the log prefix).

  Format 2 only: format 1 (no nonce) and anything else are refused, never
  merged. One `(process_nonce, process_generation, snapshot_id, total)` at a
  time, batches strictly in order, the completion marker last; the nonce must
  be 32 lowercase hex characters and identical on every line of a sequence. Each line is at most 32 KiB, parsed as ordered
  objects so duplicate keys are visible; key lists must match exactly, values
  must be non-negative integers (booleans where marked), owner ids canonical.
  The marker's owner count must match the rows. Anything else is rejected and
  the partial sequence discarded, never merged. No cryptographic integrity is
  claimed.
  """

  alias Mjolnir.Relay.QuotaExport

  defstruct current: nil, next: 0, owners: [], count: 0, bytes: 0, last_owner: nil

  @header ~w(format kind units process_nonce process_generation snapshot_id batch_index total_batches)
  @prefix QuotaExport.prefix()
  @max_batches div(QuotaExport.snapshot_max(), 256) + 2

  def new, do: %__MODULE__{}

  @doc """
  One raw output line, as read from the shared stdout stream (no newline).
  A line that does not mention the prefix is someone else's (Logger) and is
  skipped. A line holding the prefix anywhere but at the start was spliced
  with other output, and the sequence in progress is rejected; so is a mint
  line truncated or interleaved inside, because it no longer parses. A
  snapshot is either assembled from its own complete lines or rejected whole.
  """
  def feed(%__MODULE__{} = acc, raw) when is_binary(raw) do
    case :binary.match(raw, @prefix) do
      :nomatch -> {:ok, nil, acc}
      {0, n} -> push(acc, binary_part(raw, n, byte_size(raw) - n))
      {_, _} -> {:error, :spliced, new()}
    end
  end

  @doc "`{:ok, nil, acc}` for a row batch, `{:ok, snapshot, new()}` when complete, `{:error, reason, new()}`."
  # The whole sequence (every line of one snapshot) is at most the encoder's
  # `snapshot_max/0` bytes, checked before a line is parsed; owner ids must
  # strictly increase across the whole sequence, so a repeated owner fails.
  def push(%__MODULE__{} = acc, line) when is_binary(line) do
    with :ok <- size(line),
         :ok <- sequence_size(acc, line),
         {:ok, %Jason.OrderedObject{values: pairs}} <- decode(line),
         {:ok, head, body} <- split(pairs),
         :ok <- header(head),
         {:ok, ordered} <- order(acc, head) do
      take(%{ordered | bytes: acc.bytes + byte_size(line)}, head, body)
    else
      {:error, reason} -> {:error, reason, new()}
    end
  end

  defp size(line),
    do: if(byte_size(line) <= QuotaExport.batch_max(), do: :ok, else: {:error, :too_large})

  defp sequence_size(acc, line) do
    if acc.bytes + byte_size(line) <= QuotaExport.snapshot_max(),
      do: :ok,
      else: {:error, :too_large}
  end

  defp decode(line) do
    case Jason.decode(line, objects: :ordered_objects) do
      {:ok, %Jason.OrderedObject{} = object} -> {:ok, object}
      _ -> {:error, :schema}
    end
  end

  defp split(pairs) when length(pairs) == 9 do
    {head, [body]} = Enum.split(pairs, 8)

    if Enum.map(head, &elem(&1, 0)) == @header,
      do: {:ok, Map.new(head), body},
      else: {:error, :schema}
  end

  defp split(_), do: {:error, :schema}

  defp header(head) do
    cond do
      head["format"] != 2 or head["kind"] != "mint_quota" or head["units"] != "mints" ->
        {:error, :header}

      not QuotaExport.nonce?(head["process_nonce"]) ->
        {:error, :nonce}

      not Enum.all?(
        ~w(process_generation snapshot_id batch_index total_batches),
        &uint?(head[&1])
      ) ->
        {:error, :schema}

      head["total_batches"] < 1 or head["total_batches"] > @max_batches ->
        {:error, :out_of_range}

      head["batch_index"] >= head["total_batches"] ->
        {:error, :out_of_range}

      true ->
        :ok
    end
  end

  defp order(%{current: nil}, %{"batch_index" => 0} = head),
    do: {:ok, %__MODULE__{current: identity(head), next: 0}}

  defp order(%{current: nil}, _), do: {:error, :incomplete}

  defp order(%{current: current} = acc, head) do
    cond do
      identity(head) != current -> {:error, :mixed}
      head["batch_index"] < acc.next -> {:error, :duplicate}
      head["batch_index"] > acc.next -> {:error, :incomplete}
      true -> {:ok, acc}
    end
  end

  defp identity(head) do
    {head["process_nonce"], head["process_generation"], head["snapshot_id"],
     head["total_batches"]}
  end

  defp take(acc, head, {"owners", rows}) when is_list(rows) do
    last = head["batch_index"] + 1 == head["total_batches"]

    cond do
      last or rows == [] ->
        {:error, :shape, new()}

      acc.count + length(rows) > Mjolnir.Relay.Quota.max_owners() ->
        {:error, :too_large, new()}

      true ->
        case Enum.reduce_while(rows, {[], acc.last_owner}, &row/2) do
          {:error, reason} ->
            {:error, reason, new()}

          {parsed, last_owner} ->
            {:ok, nil,
             %{
               acc
               | next: acc.next + 1,
                 owners: [Enum.reverse(parsed) | acc.owners],
                 count: acc.count + length(rows),
                 last_owner: last_owner
             }}
        end
    end
  end

  defp take(acc, head, {"complete", %Jason.OrderedObject{values: pairs}}) do
    last = head["batch_index"] + 1 == head["total_batches"]
    keys = Enum.map(pairs, &elem(&1, 0))
    complete = Map.new(pairs)

    cond do
      not last ->
        {:error, :shape, new()}

      keys != QuotaExport.complete_keys() ->
        {:error, :schema, new()}

      not is_boolean(complete["owner_table_full"]) ->
        {:error, :schema, new()}

      not Enum.all?(Map.delete(complete, "owner_table_full"), fn {_, v} -> uint?(v) end) ->
        {:error, :schema, new()}

      complete["owners"] != acc.count ->
        {:error, :incomplete, new()}

      true ->
        {nonce, generation, id, _} = acc.current

        snapshot = %{
          process_nonce: nonce,
          process_generation: generation,
          snapshot_id: id,
          owners: acc.owners |> Enum.reverse() |> Enum.concat(),
          complete: complete
        }

        {:ok, snapshot, new()}
    end
  end

  defp take(_acc, _head, _body), do: {:error, :schema, new()}

  defp row(%Jason.OrderedObject{values: pairs}, {acc, last}) do
    keys = Enum.map(pairs, &elem(&1, 0))
    row = Map.new(pairs)
    owner = row["owner"]

    cond do
      keys != QuotaExport.row_keys() ->
        {:halt, {:error, :schema}}

      not is_binary(owner) or Mjolnir.Deploy.Owner.mint_owner(owner) != {:ok, owner} ->
        {:halt, {:error, :shape}}

      last != nil and owner <= last ->
        {:halt, {:error, :duplicate_owner}}

      not Enum.all?(Map.delete(row, "owner"), fn {_, v} -> uint?(v) end) ->
        {:halt, {:error, :schema}}

      true ->
        {:cont, {[row | acc], owner}}
    end
  end

  defp row(_, _), do: {:halt, {:error, :schema}}

  defp uint?(n), do: is_integer(n) and n >= 0 and n < 0x1_0000_0000_0000_0000
end
