defmodule Mjolnir.Relay.QuotaExport do
  @moduledoc """
  Mint quota snapshot, phase `owner_book` only. Design:
  `openspec/changes/add-relay-metering/carry/mint-export.md`.

  Every 60 s, and once on orderly shutdown, copy `Mjolnir.Relay.Quota` in one
  call (`Quota.export_copy/2`, no IO in the quota process), encode it here as
  JSON lines of at most 32 KiB, and hand them one at a time to a single writer
  process that owns the output device. A write that does not answer in time
  fails that snapshot; the writer keeps its line and no other line is handed
  over until it answers. At most two completed snapshots wait. Every failed
  snapshot counts once in `export_failures`. A snapshot never changes a quota
  row. Best effort: log acceptance is not delivery.
  """
  use GenServer

  alias Mjolnir.Relay.Quota

  @batch_max 32 * 1024
  @snapshot_max 4 * 1024 * 1024
  @row_max 512
  @pending 2
  @prefix "mint_quota_export "
  @format 1

  @defaults [
    period: 60_000,
    write_timeout: 2_000,
    snapshot_deadline: 5_000,
    final_deadline: 2_000,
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

  @doc "Counters: `%{failures:, sent:, issued:, pending:, writer_busy:}`."
  def stats(server \\ __MODULE__), do: GenServer.call(server, :stats)

  @doc "Run one tick now (tests and operators). Returns the stats after it."
  def tick(server \\ __MODULE__, timeout \\ 15_000), do: GenServer.call(server, :tick, timeout)

  # -- process ---------------------------------------------------------------

  @impl true
  def init(opts) do
    Process.flag(:trap_exit, true)
    opts = Keyword.merge(@defaults, opts)
    opts = Keyword.put_new_lazy(opts, :env_path, &env_path/0)
    opts = Keyword.put_new_lazy(opts, :state_dir, &state_dir/0)
    sink = Keyword.get(opts, :sink, {:device, opts[:device]})
    writer = spawn_link(fn -> writer_loop(sink) end)

    state = %{
      opts: opts,
      writer: writer,
      busy: nil,
      pending: :queue.new(),
      next_id: 1,
      failures: 0,
      sent: 0,
      generation: nil
    }

    if opts[:period] != :manual, do: Process.send_after(self(), :tick, opts[:period])
    {:ok, state}
  end

  @impl true
  def handle_call(:stats, _from, state), do: {:reply, public_stats(state), state}

  def handle_call(:tick, _from, state) do
    state = run_tick(state)
    {:reply, public_stats(state), state}
  end

  @impl true
  def handle_info(:tick, state) do
    Process.send_after(self(), :tick, state.opts[:period])
    {:noreply, run_tick(state)}
  end

  # A line that timed out has now been answered: the writer is free again.
  def handle_info({:written, ref, _result}, %{busy: ref} = state) do
    {:noreply, drain(%{state | busy: nil}, deadline(state.opts[:snapshot_deadline]))}
  end

  def handle_info({:written, _ref, _result}, state), do: {:noreply, state}

  def handle_info({:EXIT, writer, reason}, %{writer: writer} = state) do
    {:stop, {:writer_exited, reason}, state}
  end

  def handle_info(_msg, state), do: {:noreply, state}

  # Orderly shutdown: pending first, then one final snapshot, within the
  # final deadline. Anything not sent counts once.
  @impl true
  def terminate(_reason, state) do
    until = deadline(state.opts[:final_deadline])
    state = state |> await_idle(until) |> drain(until)
    # Whatever could not be sent is discarded now, each counted once, so the
    # final snapshot reports it.
    left = :queue.len(state.pending)
    state = %{state | pending: :queue.new(), failures: state.failures + left}

    if enabled?(state.opts) and state.busy == nil and remaining(until) > 0 do
      case build(state) do
        {:ok, snapshot, state} -> transmit(state, snapshot, until)
        {:error, state} -> state
      end
    end

    :ok
  end

  # Wait for an outstanding line's answer, by `until`.
  defp await_idle(%{busy: nil} = state, _until), do: state

  defp await_idle(%{busy: ref} = state, until) do
    receive do
      {:written, ^ref, _} -> %{state | busy: nil}
    after
      remaining(until) -> state
    end
  end

  defp public_stats(state) do
    %{
      failures: state.failures,
      sent: state.sent,
      issued: state.next_id - 1,
      pending: :queue.len(state.pending),
      writer_busy: state.busy != nil
    }
  end

  defp run_tick(state) do
    if enabled?(state.opts) do
      case build(state) do
        {:ok, snapshot, state} ->
          state |> enqueue(snapshot) |> drain(deadline(state.opts[:snapshot_deadline]))

        {:error, state} ->
          state
      end
    else
      state
    end
  end

  # -- phase -----------------------------------------------------------------

  @doc false
  def enabled?(opts) do
    case current_env(opts) do
      {:ok, env} -> owner_book?(env)
      _ -> false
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
      Map.get(env, "MJOLNIR_RELAY_LIMITS_PHASE") == "owner_book" and
      match?({:ok, _}, Quota.config(env))
  end

  defp config_of(opts) do
    with {:ok, env} <- current_env(opts), {:ok, cfg} <- Quota.config(env), do: {:ok, cfg}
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

  defp build(state) do
    with {:ok, cfg} <- config_of(state.opts),
         {:ok, copy} <- copy(state),
         {:ok, generation, state} <- generation(state, copy.incarnation),
         {:ok, id, state} <- take_id(state),
         {:ok, lines} <- encode(copy, cfg, generation, id, state.failures) do
      {:ok, %{generation: generation, id: id, lines: lines}, state}
    else
      {:error, _reason, state} ->
        {:error, fail(state)}

      {:error, _reason} ->
        {:error, fail(state)}
    end
  end

  defp copy(state) do
    try do
      {:ok, Quota.export_copy(state.opts[:quota], state.opts[:snapshot_deadline])}
    catch
      :exit, reason -> {:error, {:copy, reason}, state}
    end
  end

  defp generation(%{generation: {incarnation, generation}} = state, incarnation),
    do: {:ok, generation, state}

  defp generation(state, incarnation) when is_integer(incarnation) do
    case next_generation(state.opts[:state_dir]) do
      {:ok, generation} -> {:ok, generation, %{state | generation: {incarnation, generation}}}
      {:error, reason} -> {:error, {:generation, reason}, state}
    end
  end

  defp generation(state, _), do: {:error, :no_incarnation, state}

  defp take_id(%{next_id: id} = state) when id < 0xFFFF_FFFF_FFFF_FFFF,
    do: {:ok, id, %{state | next_id: id + 1}}

  defp take_id(state), do: {:error, :id_exhausted, state}

  @doc false
  def set_next_id(server, id), do: :sys.replace_state(server, &%{&1 | next_id: id})

  @doc """
  A new process generation, recorded in `dir/quota-generation`:
  `max(last + 1, wall-clock ms)`. The record must be a regular file of this
  user, not group- or other-writable, holding only digits. It is replaced by an
  exclusive 0600 temp file that is synced and renamed. Any failure is an error,
  never a repeated generation.
  """
  def next_generation(dir) do
    path = Path.join(dir, "quota-generation")
    tmp = Path.join(dir, "quota-generation.tmp")

    with {:ok, previous} <- read_generation(path),
         {:ok, next} <- advance(previous),
         :ok <- clear_tmp(tmp),
         :ok <- write_synced(tmp, "#{next}\n"),
         :ok <- File.rename(tmp, path) do
      {:ok, next}
    else
      {:error, reason} -> {:error, reason}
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

  defp clear_tmp(tmp) do
    case File.lstat(tmp) do
      {:error, :enoent} -> :ok
      {:ok, %File.Stat{type: :regular}} -> File.rm(tmp)
      {:ok, _} -> {:error, :tmp_not_a_file}
      {:error, reason} -> {:error, {:tmp, reason}}
    end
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

  @doc false
  def encode(copy, cfg, generation, id, failures) do
    {rows, unexportable} =
      copy.rows
      |> Enum.sort_by(&elem(&1, 0))
      |> Enum.reduce({[], 0}, fn {owner, row}, {acc, bad} ->
        if canonical_owner?(owner), do: {[row_json(owner, row) | acc], bad}, else: {acc, bad + 1}
      end)

    rows = Enum.reverse(rows)

    if Enum.any?(rows, &(byte_size(&1) > @row_max)) do
      {:error, :row_too_large}
    else
      batches = pack(rows)
      total = length(batches) + 1
      owners = length(rows)

      complete = %{
        owners: owners,
        max_owners: cfg.max_owners,
        owner_table_full: length(copy.rows) >= cfg.max_owners,
        owners_unexportable: unexportable,
        refused_owner_table_full: copy.refused_owner_table_full,
        inflight_global: copy.global,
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
            header(generation, id, index, total),
            ~s("owners":[),
            Enum.intersperse(batch, ","),
            "]}"
          ])
        end)

      marker =
        IO.iodata_to_binary([
          header(generation, id, total - 1, total),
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

  @row_keys ~w(admitted ok failed cancelled refused_limited refused_attempt refused_busy inflight
               success success_burst success_numer attempt attempt_burst attempt_numer)a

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

  defp header(generation, id, index, total) do
    ~s({"format":#{@format},"kind":"mint_quota","units":"mints","process_generation":#{generation},"snapshot_id":#{id},"batch_index":#{index},"total_batches":#{total},)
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

  # Send pending snapshots while the writer is free, by `until`.
  defp drain(%{busy: nil} = state, until) do
    case :queue.out(state.pending) do
      {{:value, snapshot}, rest} when is_integer(until) ->
        if remaining(until) > 0 do
          state = transmit(%{state | pending: rest}, snapshot, until)
          drain(state, until)
        else
          state
        end

      _ ->
        state
    end
  end

  defp drain(state, _until), do: state

  # One line at a time; each waits for the writer's answer, at most
  # `write_timeout` and never past `until`. A failed or late line fails the
  # snapshot once; a late line leaves the writer busy.
  defp transmit(state, snapshot, until) do
    result =
      Enum.reduce_while(snapshot.lines, {:ok, state}, fn line, {:ok, state} ->
        ref = make_ref()
        send(state.writer, {:line, self(), ref, [@prefix, line, ?\n]})
        wait = min(state.opts[:write_timeout], remaining(until))

        receive do
          {:written, ^ref, :ok} -> {:cont, {:ok, state}}
          {:written, ^ref, _error} -> {:halt, {:failed, state}}
        after
          wait -> {:halt, {:failed, %{state | busy: ref}}}
        end
      end)

    case result do
      {:ok, state} -> %{state | sent: state.sent + 1}
      {:failed, state} -> fail(state)
    end
  end

  defp deadline(ms), do: System.monotonic_time(:millisecond) + ms
  defp remaining(until), do: max(until - System.monotonic_time(:millisecond), 0)

  # The only process that touches the output device.
  defp writer_loop(sink) do
    receive do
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

  One `(generation, snapshot_id, total)` at a time, batches strictly in order,
  the completion marker last. Each line is at most 32 KiB, parsed as ordered
  objects so duplicate keys are visible; key lists must match exactly, values
  must be non-negative integers (booleans where marked), owner ids canonical.
  The marker's owner count must match the rows. Anything else is rejected and
  the partial sequence discarded, never merged. No cryptographic integrity is
  claimed.
  """

  alias Mjolnir.Relay.QuotaExport

  defstruct current: nil, next: 0, owners: [], count: 0

  @header ~w(format kind units process_generation snapshot_id batch_index total_batches)
  @max_batches div(QuotaExport.snapshot_max(), 256) + 2

  def new, do: %__MODULE__{}

  @doc "`{:ok, nil, acc}` for a row batch, `{:ok, snapshot, new()}` when complete, `{:error, reason, new()}`."
  def push(%__MODULE__{} = acc, line) when is_binary(line) do
    with :ok <- size(line),
         {:ok, %Jason.OrderedObject{values: pairs}} <- decode(line),
         {:ok, head, body} <- split(pairs),
         :ok <- header(head),
         {:ok, acc} <- order(acc, head) do
      take(acc, head, body)
    else
      {:error, reason} -> {:error, reason, new()}
    end
  end

  defp size(line),
    do: if(byte_size(line) <= QuotaExport.batch_max(), do: :ok, else: {:error, :too_large})

  defp decode(line) do
    case Jason.decode(line, objects: :ordered_objects) do
      {:ok, %Jason.OrderedObject{} = object} -> {:ok, object}
      _ -> {:error, :schema}
    end
  end

  defp split(pairs) when length(pairs) == 8 do
    {head, [body]} = Enum.split(pairs, 7)

    if Enum.map(head, &elem(&1, 0)) == @header,
      do: {:ok, Map.new(head), body},
      else: {:error, :schema}
  end

  defp split(_), do: {:error, :schema}

  defp header(head) do
    cond do
      head["format"] != 1 or head["kind"] != "mint_quota" or head["units"] != "mints" ->
        {:error, :header}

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

  defp identity(head),
    do: {head["process_generation"], head["snapshot_id"], head["total_batches"]}

  defp take(acc, head, {"owners", rows}) when is_list(rows) do
    last = head["batch_index"] + 1 == head["total_batches"]

    cond do
      last or rows == [] ->
        {:error, :shape, new()}

      acc.count + length(rows) > Mjolnir.Relay.Quota.max_owners() ->
        {:error, :too_large, new()}

      true ->
        case Enum.reduce_while(rows, [], &row/2) do
          {:error, reason} ->
            {:error, reason, new()}

          parsed ->
            {:ok, nil,
             %{
               acc
               | next: acc.next + 1,
                 owners: [Enum.reverse(parsed) | acc.owners],
                 count: acc.count + length(rows)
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
        {generation, id, _} = acc.current

        snapshot = %{
          process_generation: generation,
          snapshot_id: id,
          owners: acc.owners |> Enum.reverse() |> Enum.concat(),
          complete: complete
        }

        {:ok, snapshot, new()}
    end
  end

  defp take(_acc, _head, _body), do: {:error, :schema, new()}

  defp row(%Jason.OrderedObject{values: pairs}, acc) do
    keys = Enum.map(pairs, &elem(&1, 0))
    row = Map.new(pairs)
    owner = row["owner"]

    cond do
      keys != QuotaExport.row_keys() ->
        {:halt, {:error, :schema}}

      not is_binary(owner) or Mjolnir.Deploy.Owner.mint_owner(owner) != {:ok, owner} ->
        {:halt, {:error, :shape}}

      not Enum.all?(Map.delete(row, "owner"), fn {_, v} -> uint?(v) end) ->
        {:halt, {:error, :schema}}

      true ->
        {:cont, [row | acc]}
    end
  end

  defp row(_, _), do: {:halt, {:error, :schema}}

  defp uint?(n), do: is_integer(n) and n >= 0 and n < 0x1_0000_0000_0000_0000
end
