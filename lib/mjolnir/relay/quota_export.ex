defmodule Mjolnir.Relay.QuotaExport do
  @moduledoc """
  Mint quota snapshot, phase `owner_book` only. Design:
  `openspec/changes/archive/2026-12-01-add-relay-metering/carry/mint-export.md`;
  lifecycle: the adjacent `mint-lifecycle-plan.md`.

  An event-driven process. Each requested attempt captures the counter block
  Quota published for its incarnation, opens there once (`O += 1`) and
  settles once: success (`S += 1`) or failure (nothing). The exported
  `export_failures` is `O - S - L` of that block, `L` this process's open
  attempts. No message goes to Quota for accounting.

  Work is done by unlinked workers that claim a node-level name before they
  act and keep it until their operation really ends: the build (config read,
  the Quota copy with no timeout, generation, encode), the raw file worker,
  and one output worker per line. This process never kills, waits on, or
  queues to a holder; a taken name fails the attempt closed (counted). It
  makes no synchronous call: every wait is a receive bounded by the
  attempt's deadline or, in `terminate/2`, by one absolute deadline.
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
  @field_bytes 8 * 14
  @record_bytes 32 + @field_bytes
  @max_owners 4096
  # Rows go into batches of at most `@batch_max - 256` row bytes; a header and
  # wrapper are under 256 bytes. With rows of at most `@row_max` bytes plus a
  # comma, 4096 owners need at most `@max_batches` batches, so a whole snapshot
  # is at most `@snapshot_bound` bytes (about 2.0 MiB), well inside the 4 MiB
  # `@snapshot_max` contract. Checked on every encode.
  @rows_per_batch div(@batch_max - 256, @row_max + 1)
  @max_batches div(@max_owners + @rows_per_batch - 1, @rows_per_batch) + 1
  @marker_max 1_024
  @snapshot_bound @max_owners * (@row_max + 1) + @max_batches * 256 + @marker_max

  # Node-level names held by the workers that own an outstanding operation.
  @names %{
    build: :mjolnir_quota_export_build,
    io: :mjolnir_quota_export_io,
    out: :mjolnir_quota_export_out
  }

  @defaults [
    period: 60_000,
    write_timeout: 2_000,
    snapshot_deadline: 5_000,
    final_deadline: 2_000,
    # Backstop heap caps, shared binaries included, in words. The bounds that
    # hold by construction are derived in the design record.
    build_heap_words: div(8 * 1024 * 1024, 8),
    quota: Quota,
    device: :standard_io
  ]

  # Export-side file input caps (bytes): relay.env, and the generation record
  # (at most 20 digits and a newline).
  @config_max 64 * 1024
  @generation_max 32
  @read_chunk 4 * 1024
  def config_max, do: @config_max
  def generation_max, do: @generation_max

  def batch_max, do: @batch_max
  def snapshot_max, do: @snapshot_max
  def snapshot_bound, do: @snapshot_bound
  def row_fields, do: @row_keys

  # The exporter's own heap backstop (words), shared binaries included: four
  # snapshots at `@snapshot_bound` (two pending, one transmitting, one arriving
  # from the build) plus slack for GC.
  @exporter_heap_words div(16 * 1024 * 1024, 8)
  def exporter_heap_words, do: @exporter_heap_words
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
    {heap, opts} = Keyword.pop(opts, :exporter_heap_words, @exporter_heap_words)

    GenServer.start_link(__MODULE__, opts,
      name: name,
      spawn_opt: [
        max_heap_size: %{
          size: heap,
          kill: true,
          error_logger: true,
          include_shared_binaries: true
        }
      ]
    )
  end

  @doc """
  Counters: `%{issued:, sent:, failures:, off:, pending:, writer_busy:, building:,
  transmitting:}`. `issued` counts requested attempts (a tick during our own
  build is skipped and not requested); each settles once as `sent`, a failure,
  or `off` (the configuration was read and is not `owner_book`, or invalid).
  """
  def stats(server \\ __MODULE__), do: GenServer.call(server, :stats)

  @doc """
  Start one tick now (tests and operators). A call, so a caller cannot queue
  ticks faster than they are handled. Returns once the build is started (or
  skipped); see `settle/2`.
  """
  def tick(server \\ __MODULE__), do: GenServer.call(server, :tick)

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
  #
  # Ownership (carry/mint-lifecycle-plan.md): every outstanding operation is
  # owned by a node-level registered name, claimed by the unlinked worker that
  # performs it BEFORE it performs it, and released only by that worker's
  # exit. Nothing here kills or queues to a holder:
  #
  #   build name  the build worker; its Quota request (resolved pid, no
  #               timeout) is outstanding until the reply or that pid's death
  #   io name     the raw file worker (config read, generation record)
  #   out name    the output worker; its one IO-server request
  #
  # A taken name fails the attempt closed (counted). Accounting needs no
  # message: Quota publishes {nonce, counters}; this process alone writes
  # O (opened) and S (succeeded) of the block it captured per attempt.

  @impl true
  def init(opts) do
    Process.flag(:trap_exit, true)
    opts = Keyword.merge(@defaults, opts)
    opts = Keyword.put_new_lazy(opts, :env_path, &env_path/0)
    opts = Keyword.put_new_lazy(opts, :state_dir, &state_dir/0)

    sink =
      case Keyword.get(opts, :sink, {:device, opts[:device]}) do
        # The intended device: this process's group leader, resolved once.
        {:device, :standard_io} -> {:device, Process.group_leader()}
        other -> other
      end

    state = %{
      opts: opts,
      names: Map.merge(@names, Map.new(Keyword.get(opts, :names, %{}))),
      sink: sink,
      # Ref of our line held by our output worker, until it answers.
      busy: nil,
      pending: :queue.new(),
      # %{pid:, mon:, timer:, tag:} while our build runs.
      building: nil,
      # %{snapshot:, lines:, ref:, mon:, timer:} while a snapshot is being written.
      current: nil,
      issued: 0,
      off: 0,
      failures: 0,
      last_failure: nil,
      sent: 0,
      # Open attempts: tag => counter block ref (or nil without a block).
      open: %{},
      incarnation: make_ref(),
      # {process_nonce, generation | :failed}, the ordering hint for one nonce
      generation: nil,
      collect: false
    }

    if opts[:period] != :manual, do: Process.send_after(self(), :tick, opts[:period])
    {:ok, state}
  end

  @impl true
  def handle_call(:stats, _from, state), do: {:reply, public_stats(state), state}
  def handle_call(:tick, _from, state), do: collect({:reply, :ok, start_build(state)})

  @impl true
  def handle_info(:tick, state) do
    # One timer outstanding at any time.
    Process.send_after(self(), :tick, state.opts[:period])
    collect({:noreply, start_build(state)})
  end

  # Only the result of the attempt in flight is applied; anything else (an
  # abandoned build, an earlier incarnation) is dropped below and never
  # settles anything.
  def handle_info(
        {:build_result, pid, {tag, result}},
        %{building: %{pid: pid, tag: tag} = b} = state
      ) do
    Process.demonitor(b.mon, [:flush])
    Process.cancel_timer(b.timer)
    collect({:noreply, apply_result(%{state | building: nil}, tag, result, b.until)})
  end

  # Deadline: the build is forgotten, never killed (it may hold a Quota
  # request or own an IO child); its name stays held until it really ends.
  def handle_info({:build_timeout, mon}, %{building: %{mon: mon} = b} = state) do
    forget(b)
    {:noreply, fail(%{state | building: nil}, b.tag, :build_timeout)}
  end

  # The build died without a result: its post-reply heap backstop, or a crash.
  def handle_info({:DOWN, mon, :process, _, why}, %{building: %{mon: mon} = b} = state) do
    Process.cancel_timer(b.timer)
    {:noreply, fail(%{state | building: nil}, b.tag, {:build_down, why})}
  end

  def handle_info({:written, ref, result}, %{busy: ref} = state) do
    collect({:noreply, state |> written(ref) |> line_done(ref, result) |> pump()})
  end

  # Our output worker died without answering (it catches sink errors, so
  # this is unexpected): its request, if any, ended with it.
  def handle_info({:DOWN, mon, :process, _, why}, %{current: %{mon: mon, ref: ref}} = state) do
    collect(
      {:noreply, state |> written(ref) |> line_done(ref, {:error, {:writer_down, why}}) |> pump()}
    )
  end

  def handle_info({:line_timeout, ref}, %{current: %{ref: ref} = current} = state) do
    # The output worker keeps its line and its name; this snapshot is lost.
    collect({:noreply, release(fail(%{state | current: nil}, current.snapshot.tag))})
  end

  # Late results of forgotten workers, stale timers.
  def handle_info(_msg, state), do: {:noreply, state}

  # A collection inside a callback cannot free what `gen_server` still holds
  # as the previous state; after the callback returns it can.
  @impl true
  def handle_continue(:collect, state) do
    :erlang.garbage_collect()
    {:noreply, %{state | collect: false}}
  end

  defp collect({:reply, reply, %{collect: true} = state}),
    do: {:reply, reply, state, {:continue, :collect}}

  defp collect({:noreply, %{collect: true} = state}), do: {:noreply, state, {:continue, :collect}}
  defp collect(other), do: other

  # One absolute deadline, computed once and passed to every dispatch and
  # wait. No synchronous call is made anywhere in this process.
  @impl true
  def terminate(_reason, state) do
    until = deadline(state.opts[:final_deadline])

    state =
      case state.building do
        nil ->
          state

        b ->
          forget(b)
          fail(%{state | building: nil}, b.tag, :shutdown)
      end

    state = finish_sync(state, until)

    if state.busy == nil and remaining(until) > 0 do
      case build_now(state, until) do
        {:ok, state} -> finish_sync(state, until)
        {:done, state} -> state
      end
    end

    :ok
  end

  defp public_stats(state) do
    %{
      failures: state.failures,
      sent: state.sent,
      issued: state.issued,
      off: state.off,
      last_failure: state.last_failure,
      open: map_size(state.open),
      pending: :queue.len(state.pending),
      writer_busy: state.busy != nil,
      building: state.building != nil,
      transmitting: state.current != nil
    }
  end

  # -- phase -----------------------------------------------------------------

  # Phase and policy from one configuration map: `{:ok, cfg}` or `:off`.
  @doc false
  def phase(env) when is_map(env) do
    with true <- owner_book?(env),
         {:ok, cfg} <- Quota.config(env) do
      {:ok, cfg}
    else
      _ -> :off
    end
  end

  defp owner_book?(env) do
    Map.get(env, "MJOLNIR_RELAY_LIMITS") == "true" and
      Map.get(env, "MJOLNIR_RELAY_LIMITS_PHASE") == "owner_book"
  end

  # The mint's own env reading (`Mjolnir.Relay.Mint`), for the phase only.
  @doc false
  def read_env(path) do
    case read_capped(path, @config_max) do
      {:error, :too_large} ->
        {:error, :config_too_large}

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

  @doc """
  Read at most `max` bytes of `path` through a raw descriptor, in chunks of at
  most #{@read_chunk} bytes, never more than `max + 1` in all: a file (or FIFO,
  or a file still growing) that holds more is refused with
  `{:error, :too_large}` as soon as the excess byte arrives, before anything is
  parsed. Peak: what was read (≤ `max`) plus one chunk, then one copy of at
  most `max` bytes. A size check alone would not do: a FIFO has no size and a
  file can grow after it.
  """
  def read_capped(path, max) when is_integer(max) and max >= 0 do
    case :file.open(path, [:read, :raw, :binary]) do
      {:ok, fd} ->
        try do
          read_chunks(fd, max, 0, [])
        after
          :file.close(fd)
        end

      {:error, reason} ->
        {:error, reason}
    end
  end

  defp read_chunks(fd, max, size, acc) do
    case :file.read(fd, min(@read_chunk, max + 1 - size)) do
      {:ok, data} ->
        size = size + byte_size(data)

        if size > max,
          do: {:error, :too_large},
          else: read_chunks(fd, max, size, [acc | data])

      :eof ->
        {:ok, IO.iodata_to_binary(acc)}

      {:error, reason} ->
        {:error, reason}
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

  # -- attempts and accounting -------------------------------------------------

  @u64_max 0xFFFF_FFFF_FFFF_FFFF

  # The published counter block for our Quota: {nonce, ref} or nil.
  defp publication(state) do
    case :persistent_term.get(Quota.export_key(state.opts[:quota]), nil) do
      {nonce, ref} = block when is_binary(nonce) and is_reference(ref) -> block
      _ -> nil
    end
  end

  # Open one attempt: capture the block once, check O before incrementing it,
  # O += 1, record it open under that block, and compute F = O - S - L for
  # the same block (L includes this attempt). Only this process writes O and
  # S, so the two reads are a consistent pair.
  defp open_attempt(state) do
    n = state.issued + 1
    tag = {state.incarnation, n}
    state = %{state | issued: n}

    case publication(state) do
      nil ->
        {:closed, tag, state, :no_incarnation}

      {nonce, ref} ->
        if :atomics.get(ref, 1) >= @u64_max do
          {:closed, tag, state, :attempts_exhausted}
        else
          :atomics.add(ref, 1, 1)
          state = %{state | open: Map.put(state.open, tag, ref)}
          live = Enum.count(state.open, fn {_, r} -> r == ref end)
          failures = :atomics.get(ref, 1) - :atomics.get(ref, 2) - live
          {:ok, tag, state, %{nonce: nonce, failures: failures}}
        end
    end
  end

  # Settlements: only an attempt still open here settles, once.
  defp succeed(state, tag) do
    case Map.pop(state.open, tag) do
      {nil, _} ->
        state

      {ref, open} ->
        :atomics.add(ref, 2, 1)
        %{state | open: open}
    end
  end

  # A failure is the absence of success: drop it from L, F grows by one.
  defp fail(state, tag, reason \\ :output) do
    %{
      state
      | open: Map.delete(state.open, tag),
        failures: state.failures + 1,
        last_failure: reason
    }
  end

  # One build of ours at a time; a tick during it is skipped (not an attempt).
  defp start_build(%{building: b} = state) when b != nil, do: state

  defp start_build(state) do
    until = deadline(state.opts[:snapshot_deadline])

    case open_attempt(state) do
      {:closed, tag, state, reason} ->
        fail(state, tag, reason)

      {:ok, tag, state, attempt} ->
        {pid, mon} = spawn_build(state, tag, attempt, until)
        timer = Process.send_after(self(), {:build_timeout, mon}, remaining(until))
        %{state | building: %{pid: pid, mon: mon, timer: timer, tag: tag, until: until}}
    end
  end

  # A snapshot keeps its attempt's deadline through queue residence and
  # transmission: never reset.
  defp apply_result(state, tag, {:ok, snapshot, generation}, until) do
    snapshot = Map.merge(snapshot, %{tag: tag, until: until})

    state
    |> Map.put(:generation, generation)
    |> enqueue(snapshot)
    |> pump()
  end

  defp apply_result(state, tag, {:off, _generation}, _until),
    do: succeed(%{state | off: state.off + 1}, tag)

  defp apply_result(state, tag, {:error, reason, generation}, _until),
    do: fail(%{state | generation: generation}, tag, reason)

  # Synchronous final attempt for `terminate/2`, bounded by `until`. Not
  # finished by then: forgotten, never killed.
  defp build_now(state, until) do
    case open_attempt(state) do
      {:closed, tag, state, reason} ->
        {:done, fail(state, tag, reason)}

      {:ok, tag, state, attempt} ->
        {pid, mon} = spawn_build(state, tag, attempt, until)

        receive do
          {:build_result, ^pid, {^tag, {:ok, snapshot, generation}}} ->
            Process.demonitor(mon, [:flush])
            snapshot = Map.merge(snapshot, %{tag: tag, until: until})
            {:ok, enqueue(%{state | generation: generation}, snapshot)}

          {:build_result, ^pid, {^tag, result}} ->
            Process.demonitor(mon, [:flush])
            {:done, apply_result(state, tag, result, until)}

          {:DOWN, ^mon, :process, _, why} ->
            {:done, fail(state, tag, {:build_down, why})}
        after
          remaining(until) ->
            forget(%{mon: mon})
            {:done, fail(state, tag, :shutdown)}
        end
    end
  end

  # The build worker: unlinked, monitored here, no killing heap cap until
  # its Quota reply is in. Its input is small and explicit.
  defp spawn_build(state, tag, attempt, until) do
    input = %{
      tag: tag,
      exporter: self(),
      names: state.names,
      env: Keyword.get(state.opts, :env),
      env_path: state.opts[:env_path],
      quota: state.opts[:quota],
      state_dir: state.opts[:state_dir],
      dir_sync: Keyword.get(state.opts, :dir_sync, &sync_dir/1),
      heap: state.opts[:build_heap_words],
      nonce: attempt.nonce,
      failures: attempt.failures,
      until: until,
      generation: state.generation
    }

    spawn_monitor(fn -> build_worker(input) end)
  end

  defp forget(%{mon: mon} = b) do
    if b[:timer], do: Process.cancel_timer(b.timer)
    Process.demonitor(mon, [:flush])
    :ok
  end

  @doc false
  # Claim a node-level name for this process, or report it taken.
  def claim(name) do
    Process.register(self(), name)
    :ok
  rescue
    ArgumentError -> :busy
  end

  defp build_worker(input) do
    result =
      case claim(input.names.build) do
        :busy -> {:error, :build_busy, input.generation}
        :ok -> build(input)
      end

    send(input.exporter, {:build_result, self(), {input.tag, result}})
  end

  # Configuration, the Quota copy, then (cap on) generation and encode, all
  # under one captured policy.
  defp build(input) do
    with true <- remaining(input.until) > 0 || {:error, :deadline},
         {:ok, cfg} <- configuration(input) do
      build_with(Map.put(input, :cfg, cfg))
    else
      :off -> {:off, input.generation}
      {:error, reason} -> {:error, {:config, reason}, input.generation}
    end
  end

  # The phase and policy for this attempt, read once, raw and capped, in the
  # io worker. Missing or unreadable: off. Not returned in time: a failure.
  defp configuration(%{env: env}) when is_map(env), do: phase(env)

  defp configuration(input) do
    path = input.env_path

    case io(input, fn -> read_env(path) end) do
      {:ok, env} -> phase(env)
      {:error, :no_env} -> :off
      {:error, reason} -> {:error, reason}
    end
  end

  defp build_with(input) do
    with :ok <- dispatch_allowed(input),
         {:ok, copy} <- copy(input),
         :ok <- dispatch_allowed(input),
         :ok <- cap_heap(input.heap),
         :ok <- same_incarnation(copy, input),
         {:ok, generation, latch} <- generation(input.generation, copy.process_nonce, input) do
      %{snapshot_id: id, process_nonce: nonce} = copy

      # Expired or orphaned after generation: no encode, but the allocated
      # latch is still reported (the exporter applies it only if it is live).
      with :ok <- dispatch_allowed(input),
           {:ok, lines} <-
             encode(Map.put(copy, :export_failures, input.failures), input.cfg, generation) do
        {:ok, %{id: id, nonce: nonce, generation: generation, lines: lines}, latch}
      else
        {:error, reason} -> {:error, reason, latch}
      end
    else
      {:error, reason, latch} -> {:error, reason, latch}
      {:error, reason} -> {:error, reason, input.generation}
    end
  end

  # A holder may finish its existing operation after expiry or exporter death,
  # but it must not dispatch another phase on behalf of that abandoned attempt.
  @doc false
  # The io worker's body: a delayed start re-checks before claiming and
  # again before acting, so an expired or orphaned attempt starts nothing.
  def io_worker(input, name, fun) do
    with :ok <- dispatch_allowed(input),
         :ok <- claim(name),
         :ok <- dispatch_allowed(input) do
      fun.()
    else
      :busy -> {:error, :io_busy}
      error -> error
    end
  end

  defp dispatch_allowed(input) do
    if remaining(input.until) > 0 and Process.alive?(input.exporter),
      do: :ok,
      else: {:error, :deadline}
  end

  # One resolved Quota pid, called with no timeout: the request stays owned
  # (by this worker's name) until that pid replies or dies.
  defp copy(input) do
    case GenServer.whereis(input.quota) do
      pid when is_pid(pid) ->
        try do
          GenServer.call(pid, {:export_copy, input.cfg}, :infinity)
        catch
          :exit, reason -> {:error, {:copy, reason}}
        end

      _ ->
        {:error, :no_quota}
    end
  end

  # The killing heap backstop starts only now, after the reply.
  defp cap_heap(words) do
    Process.flag(:max_heap_size, %{
      size: words,
      kill: true,
      error_logger: true,
      include_shared_binaries: true
    })

    :ok
  end

  defp same_incarnation(%{process_nonce: nonce}, %{nonce: nonce}), do: :ok
  defp same_incarnation(_, _), do: {:error, :stale_incarnation}

  # File IO in the io worker: unlinked, uncapped, never killed; it claims the
  # io name first and keeps it until its raw call and cleanup return. The
  # build waits only until its deadline, then for the worker's exit after an
  # answer, so a follow-up claim never meets a finished holder.
  defp io(input, fun) do
    case dispatch_allowed(input) do
      :ok -> start_io(input, fun)
      error -> error
    end
  end

  defp start_io(input, fun) do
    name = input.names.io
    me = self()

    {pid, mon} =
      spawn_monitor(fn -> send(me, {:io_result, self(), io_worker(input, name, fun)}) end)

    receive do
      {:io_result, ^pid, result} ->
        receive do
          {:DOWN, ^mon, :process, _, _} -> :ok
        after
          remaining(input.until) -> Process.demonitor(mon, [:flush])
        end

        result

      {:DOWN, ^mon, :process, _, reason} ->
        {:error, {:io_down, reason}}
    after
      remaining(input.until) ->
        Process.demonitor(mon, [:flush])
        {:error, :io_timeout}
    end
  end

  # The ordering hint for one nonce: reuse it, a latched failure, or allocate.
  # A failure is latched for the nonce (until the quota restarts).
  defp generation({nonce, :failed} = latch, nonce, _input),
    do: {:error, :generation_failed, latch}

  defp generation({nonce, generation} = latch, nonce, _input),
    do: {:ok, generation, latch}

  # All of the record's file IO runs in the io worker (never killed),
  # waited for until the snapshot deadline.
  defp generation(_latch, nonce, input) when is_binary(nonce) do
    %{state_dir: dir, dir_sync: sync} = input

    case io(input, fn -> next_generation(dir, sync) end) do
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

    # Every call here is raw: none goes through the node's `file_server`, so a
    # hung filesystem holds this process (and one dirty IO thread), never the
    # node's other file users.
    with {:ok, io, uid} <- create_tmp(tmp),
         {:ok, previous} <- read_generation(path, uid),
         {:ok, next} <- advance(previous),
         :ok <- write_synced(io, "#{next}\n"),
         :ok <- rename(tmp, path),
         :ok <- sync.(dir) do
      {:ok, next}
    else
      {:error, {:create, _}} = error ->
        error

      error ->
        _ = :file.delete(tmp, [:raw])
        error
    end
  end

  # `:prim_file.rename/2` is the raw rename (`:file.rename/2` has no raw form).
  defp rename(tmp, path) do
    case :prim_file.rename(tmp, path) do
      :ok -> :ok
      {:error, reason} -> {:error, {:rename, reason}}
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

  # Our own uid is the owner of the temp file we just created.
  defp create_tmp(tmp) do
    with {:ok, io} <- :file.open(tmp, [:write, :exclusive, :binary, :raw]),
         :ok <- :file.write_file_info(tmp, mode_info(0o600), [:raw]),
         {:ok, info} <- :file.read_link_info(tmp, [:raw]) do
      {:ok, io, File.Stat.from_record(info).uid}
    else
      {:error, reason} -> {:error, {:create, reason}}
    end
  end

  defp mode_info(mode) do
    {:file_info, :undefined, :undefined, :undefined, :undefined, :undefined, :undefined, mode,
     :undefined, :undefined, :undefined, :undefined, :undefined, :undefined}
  end

  defp read_generation(path, uid) do
    case :file.read_link_info(path, [:raw]) do
      {:error, :enoent} ->
        {:ok, nil}

      {:error, reason} ->
        {:error, {:read, reason}}

      {:ok, info} ->
        case File.Stat.from_record(info) do
          %File.Stat{type: :regular, mode: mode, uid: ^uid} when Bitwise.band(mode, 0o022) == 0 ->
            parse_generation(read_capped(path, @generation_max))

          _ ->
            {:error, :permissions}
        end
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

  defp write_synced(io, text) do
    with :ok <- :file.write(io, text),
         :ok <- :file.sync(io),
         :ok <- :file.close(io) do
      :ok
    else
      {:error, reason} ->
        _ = :file.close(io)
        {:error, {:write, reason}}
    end
  end

  # -- encode ----------------------------------------------------------------

  @doc """
  Encode a compact copy (`Quota.export_copy/3`): `rows` is one binary of
  fixed `#{@record_bytes}`-byte records, a 32-byte owner id and 14 big-endian
  u64 fields. Counter overflow is refused in the quota process; here the
  scalar fields are rechecked. Two passes over the sorted owners: the first
  sizes rows (each built and dropped) to fix the batch boundaries, the second
  appends rows straight into each line binary, so no list of row binaries is
  ever held next to the lines.
  """
  def encode(copy, cfg, generation) do
    failures = Map.get(copy, :export_failures, 0)

    cond do
      not nonce?(copy.process_nonce) ->
        {:error, :nonce}

      not Enum.all?([failures, generation, copy.snapshot_id, copy.global], &u64?/1) ->
        {:error, :counter_overflow}

      not u64?(copy.refused_owner_table_full) ->
        {:error, :counter_overflow}

      not shape?(copy.rows) ->
        {:error, :copy_shape}

      true ->
        encode_checked(copy, cfg, generation, failures)
    end
  end

  @doc false
  def nonce?(nonce), do: is_binary(nonce) and nonce =~ ~r/\A[0-9a-f]{32}\z/

  defp u64?(n), do: is_integer(n) and n >= 0 and n < @u64

  defp shape?(rows) when is_binary(rows),
    do:
      rem(byte_size(rows), @record_bytes) == 0 and
        div(byte_size(rows), @record_bytes) <= @max_owners

  defp shape?(_), do: false

  defp encode_checked(copy, cfg, generation, failures) do
    head = {copy.process_nonce, generation, copy.snapshot_id}
    rows = copy.rows

    # {owner text, record index}, sorted by text: the consumer's order.
    {keys, _} =
      for <<raw::binary-32, _::binary-size(@field_bytes) <- rows>>, reduce: {[], 0} do
        {acc, i} -> {[{Mjolnir.Base58.encode(raw), i} | acc], i + 1}
      end

    keys = Enum.sort(keys)

    case batch_sizes(keys, rows) do
      {:error, reason} ->
        {:error, reason}

      {:ok, counts} ->
        total = length(counts) + 1
        owners = length(keys)

        complete = %{
          owners: owners,
          max_owners: cfg.max_owners,
          owner_table_full: copy.owners >= cfg.max_owners,
          owners_unexportable: copy.unexportable,
          refused_owner_table_full: copy.refused_owner_table_full,
          inflight_global: copy.global,
          per_min: cfg.per_min,
          fail_per_min: cfg.fail_per_min,
          fail_burst: cfg.fail_burst,
          inflight_cap: cfg.inflight,
          inflight_global_cap: cfg.inflight_global,
          export_failures: failures
        }

        lines = batch_lines(keys, counts, rows, head, total)

        marker =
          IO.iodata_to_binary([
            header(head, total - 1, total),
            ~s("complete":),
            complete_json(complete),
            "}"
          ])

        lines = lines ++ [marker]

        cond do
          Enum.any?(lines, &(byte_size(&1) > @batch_max)) ->
            {:error, :line_too_large}

          Enum.sum(Enum.map(lines, &byte_size/1)) > @snapshot_bound ->
            {:error, :snapshot_too_large}

          true ->
            {:ok, lines}
        end
    end
  end

  defp row_at(rows, {text, i}),
    do: row_json(text, binary_part(rows, i * @record_bytes + 32, @field_bytes))

  # Pass 1: row counts per batch, each batch at most `@batch_max - 256` row bytes.
  defp batch_sizes(keys, rows) do
    limit = @batch_max - 256

    result =
      Enum.reduce_while(keys, {[], 0, 0}, fn key, {counts, n, size} ->
        add = byte_size(row_at(rows, key)) + 1

        cond do
          add - 1 > @row_max -> {:halt, :row_too_large}
          n > 0 and size + add > limit -> {:cont, {[n | counts], 1, add}}
          true -> {:cont, {counts, n + 1, size + add}}
        end
      end)

    case result do
      :row_too_large -> {:error, :row_too_large}
      {counts, 0, _} -> {:ok, Enum.reverse(counts)}
      {counts, n, _} -> {:ok, Enum.reverse([n | counts])}
    end
  end

  # Pass 2: each line built by appending its rows to one binary.
  defp batch_lines(keys, counts, rows, head, total) do
    {lines, [], _} =
      Enum.reduce(counts, {[], keys, 0}, fn count, {lines, keys, index} ->
        {batch, rest} = Enum.split(keys, count)

        line =
          batch
          |> Enum.with_index()
          |> Enum.reduce(<<header(head, index, total)::binary, ~s("owners":[)>>, fn {key, k},
                                                                                    acc ->
            sep = if k == 0, do: "", else: ","
            <<acc::binary, sep::binary, row_at(rows, key)::binary>>
          end)

        # Appending leaves spare capacity (up to about 2x); keep an exact copy
        # so what is retained downstream is the line's real size.
        {[:binary.copy(<<line::binary, "]}">>) | lines], rest, index + 1}
      end)

    Enum.reverse(lines)
  end

  @doc false
  def row_keys, do: ["owner" | Enum.map(@row_keys, &Atom.to_string/1)]

  defp row_json(owner, fields) do
    values = for <<v::64 <- fields>>, do: v

    pairs =
      Enum.zip_with(@row_keys, values, fn key, v ->
        [?", Atom.to_string(key), ?", ?:, Integer.to_string(v)]
      end)

    IO.iodata_to_binary([~s({"owner":"), owner, ?", ?,, Enum.intersperse(pairs, ","), ?}])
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

  # -- pipeline --------------------------------------------------------------

  defp enqueue(state, snapshot) do
    queue = :queue.in(snapshot, state.pending)

    if :queue.len(queue) > @pending do
      {{:value, dropped}, queue} = :queue.out(queue)
      release(fail(%{state | pending: queue}, dropped.tag, :dropped))
    else
      %{state | pending: queue}
    end
  end

  # Start the next pending snapshot when nothing of ours is being written.
  # Its deadline is the one it was built with (`bound` caps it at shutdown).
  defp pump(state, bound \\ nil)

  defp pump(%{current: nil, busy: nil} = state, bound) do
    case :queue.out(state.pending) do
      {{:value, snapshot}, rest} ->
        until = if bound, do: min(snapshot.until, bound), else: snapshot.until

        send_line(%{
          state
          | pending: rest,
            current: %{snapshot: snapshot, lines: snapshot.lines, ref: nil, until: until}
        })

      {:empty, _} ->
        state
    end
  end

  defp pump(state, _bound), do: state

  # One output worker per line: unlinked, never killed, it claims the out
  # name before it sends its one request to the IO server and keeps it until
  # the reply (or the server's death). A taken name answers `:out_busy` at
  # once; nothing is queued to a holder. The worker checks the deadline
  # before writing, after a delayed start.
  defp send_line(%{current: %{lines: [line | _], until: until} = current} = state) do
    wait = min(state.opts[:write_timeout], remaining(until))

    if wait > 0 do
      ref = make_ref()
      me = self()
      sink = state.sink
      name = state.names.out
      iodata = [@prefix, line, ?\n]

      work = %{exporter: me, until: until}

      {_pid, mon} =
        spawn_monitor(fn -> send(me, {:written, ref, out_worker(work, name, sink, iodata)}) end)

      timer = Process.send_after(self(), {:line_timeout, ref}, wait)
      current = Map.merge(current, %{ref: ref, mon: mon, timer: timer})
      %{state | busy: ref, current: current}
    else
      release(fail(%{state | current: nil}, current.snapshot.tag, :deadline))
    end
  end

  @doc false
  # The output worker's body: the same rule as the io worker, so a line of
  # an expired attempt or a dead exporter is never written.
  def out_worker(work, name, sink, iodata) do
    with :ok <- dispatch_allowed(work),
         :ok <- claim(name),
         :ok <- dispatch_allowed(work) do
      safe_write(sink, iodata)
    else
      :busy -> {:error, :out_busy}
      error -> error
    end
  end

  defp safe_write(sink, iodata) do
    write(sink, iodata)
  catch
    kind, reason -> {:error, {kind, reason}}
  end

  # Our worker answered: it holds nothing of ours any more.
  defp written(%{current: %{ref: ref} = current} = state, ref) do
    Process.demonitor(current.mon, [:flush])
    %{state | busy: nil}
  end

  defp written(state, _ref), do: %{state | busy: nil}

  defp line_done(%{current: %{ref: ref, lines: [_ | rest]} = current} = state, ref, :ok) do
    Process.cancel_timer(current.timer)

    case rest do
      [] -> release(succeed(%{state | current: nil, sent: state.sent + 1}, current.snapshot.tag))
      _ -> send_line(%{state | current: %{current | lines: rest}})
    end
  end

  defp line_done(%{current: %{ref: ref} = current} = state, ref, error) do
    Process.cancel_timer(current.timer)
    release(fail(%{state | current: nil}, current.snapshot.tag, {:write, error}))
  end

  # A late answer to a line whose snapshot already failed: never a success.
  defp line_done(state, _ref, _result), do: state

  # A snapshot left this process (sent, failed or dropped): collect after
  # the callback, so the heap backstop counts only what is still held.
  defp release(state), do: %{state | collect: true}

  # Synchronous completion for `terminate/2`: every dispatch and wait is
  # bounded by the one `until`.
  defp finish_sync(state, until) do
    state =
      if state.current,
        do: %{state | current: %{state.current | until: min(state.current.until, until)}},
        else: state

    state = if remaining(until) > 0, do: pump(state, until), else: state

    cond do
      state.busy == nil and state.current == nil and :queue.is_empty(state.pending) ->
        state

      remaining(until) == 0 ->
        give_up(state)

      state.busy == nil and state.current == nil ->
        finish_sync(state, until)

      true ->
        busy = state.busy
        mon = state.current && state.current[:mon]

        receive do
          {:written, ^busy, result} ->
            finish_sync(state |> written(busy) |> line_done(busy, result), until)

          {:DOWN, ^mon, :process, _, why} when mon != nil ->
            finish_sync(
              state |> written(busy) |> line_done(busy, {:error, {:writer_down, why}}),
              until
            )
        after
          remaining(until) -> give_up(state)
        end
    end
  end

  # Out of time: whatever is unsent fails, once; output workers keep theirs.
  defp give_up(state) do
    unsent =
      :queue.to_list(state.pending) ++ List.wrap(state.current && state.current.snapshot)

    state = %{state | pending: :queue.new(), current: nil}
    Enum.reduce(unsent, state, &fail(&2, &1.tag, :shutdown))
  end

  defp deadline(ms), do: System.monotonic_time(:millisecond) + ms
  defp remaining(until), do: max(until - System.monotonic_time(:millisecond), 0)

  @doc false
  # One write, in an output worker. An exception or exit in a function sink
  # is that write's own error; a device request that never gets a reply keeps
  # the worker, and its name, until the reply or the server's death.
  def write({:device, device}, iodata) do
    case IO.binwrite(device, iodata) do
      :ok -> :ok
      other -> {:error, other}
    end
  end

  def write({:fun, fun}, iodata), do: fun.(IO.iodata_to_binary(iodata))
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
