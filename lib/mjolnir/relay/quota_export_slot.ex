defmodule Mjolnir.Relay.QuotaExport.Slot do
  @moduledoc """
  The one place a mint snapshot build (quota copy, generation file and
  directory fsync, encoding) runs. At most one build process exists at a
  time, across exporter crashes and restarts: the slot is a sibling of the
  exporter under the application supervisor, not its child.

  A build is a plain process, unlinked, spawned here under a heap backstop
  and monitored here. The requesting exporter monitors it too and gets one
  `{:build_result, pid, result}`. An exporter that gives up on a build kills
  it and forgets it at once. The build does no file IO itself: its
  generation file work (`io/3`) runs in a separate IO process, also spawned
  and monitored here, which is never killed.

  Why: killing a process blocked in a dirty IO call (an fsync, an open of a
  FIFO) delivers its DOWN at once on OTP 27, but the dirty IO scheduler
  thread stays blocked until the syscall returns (measured: a killed FIFO
  reader is DOWN immediately; the thread is not released). Tracking a killed
  process would free the slot while the thread is still held, and each tick
  could hold another of the VM's few dirty IO threads. The IO process is
  never killed, so its DOWN means the syscall really returned. The slot is
  occupied while the build or the IO process lives; every new request until
  then is refused with `:busy`. A hung fsync holds one process and one dirty
  IO thread, never more.

  Output is a third, separate operation class: one writer process, owned
  here and linked to the slot, never killed by an exporter. It holds at most
  one line, sent to the IO server as one request. `write/4` hands it a line
  only when it holds none, whoever sent the last one (an earlier exporter
  too), so exporter-origin requests at the IO server never exceed one, across
  any number of exporter restarts. A request that never gets a reply keeps
  the writer busy and every new line is refused (`:busy`) until the reply
  arrives or the IO server dies (which ends the request with an error). A
  function sink that raises or exits ends its write with an error result.
  Config, generation and output never wait on each other: separate processes,
  and the slot itself never blocks.

  A worker first waits for `:go` (sent after the requester has monitored it),
  at most `@go_timeout` ms, so a requester that dies in between never leaves
  a worker behind.
  """
  use GenServer

  @go_timeout 1_000

  def child_spec(opts) do
    %{
      id: __MODULE__,
      start: {__MODULE__, :start_link, [opts]},
      restart: :permanent,
      shutdown: 1_000,
      type: :worker
    }
  end

  def start_link(opts \\ []) do
    case Keyword.get(opts, :name, __MODULE__) do
      nil -> GenServer.start_link(__MODULE__, :ok)
      name -> GenServer.start_link(__MODULE__, :ok, name: name)
    end
  end

  @doc """
  Spawn `fun` as the build if the slot is free: `{:ok, pid}` or
  `{:error, :busy}`. The caller must monitor `pid`, then `send(pid, :go)`.
  The result goes to the caller as `{:build_result, pid, result}`.
  """
  def run(slot, fun, heap_words, timeout) do
    GenServer.call(slot, {:run, fun, heap_words, self()}, timeout)
  catch
    :exit, _ -> {:error, :slot_unavailable}
  end

  @doc """
  Run file IO for the current build in the slot's IO process and wait for it
  until `until` (monotonic ms). The IO process is never killed. Called from
  the build process only.
  """
  def io(slot, fun, until) do
    case GenServer.call(slot, {:io, fun, self()}, max(until - now(), 0)) do
      {:ok, pid} ->
        mon = Process.monitor(pid)
        send(pid, :go)

        receive do
          {:io_result, ^pid, result} ->
            # It exits right after answering; wait for that, so the slot
            # never sees it alive when the next IO is asked for.
            receive do
              {:DOWN, ^mon, :process, _, _} -> :ok
            after
              max(until - now(), 0) -> Process.demonitor(mon, [:flush])
            end

            result

          {:DOWN, ^mon, :process, _, reason} ->
            {:error, {:io_down, reason}}
        after
          max(until - now(), 0) ->
            Process.demonitor(mon, [:flush])
            {:error, :io_timeout}
        end

      {:error, reason} ->
        {:error, reason}
    end
  catch
    :exit, _ -> {:error, :io_timeout}
  end

  defp now, do: System.monotonic_time(:millisecond)

  @doc """
  Hand one line to the slot's writer for `sink`: `{:ok, ref}`, then the caller
  gets `{:written, ref, result}`; or `{:error, :busy}` while the writer holds a
  line (anyone's), or `{:error, :slot_unavailable}`.
  """
  def write(slot, sink, iodata, timeout) do
    GenServer.call(slot, {:write, sink, iodata, self()}, timeout)
  catch
    :exit, _ -> {:error, :slot_unavailable}
  end

  @doc "The live build and IO processes: `%{build: pid | nil, io: pid | nil}`."
  def occupant(slot), do: GenServer.call(slot, :occupant)

  @doc "The writer: `%{pid: pid | nil, busy: boolean}`."
  def output(slot), do: GenServer.call(slot, :output)

  @impl true
  def init(:ok), do: {:ok, %{pid: nil, ref: nil, io: nil, io_ref: nil, out: nil}}

  @impl true
  def handle_call({:run, _fun, _heap, _owner}, _from, state)
      when state.pid != nil or state.io != nil,
      do: {:reply, {:error, :busy}, state}

  def handle_call({:run, fun, heap, owner}, _from, state) do
    {pid, ref} =
      :erlang.spawn_opt(
        fn ->
          receive do
            :go -> send(owner, {:build_result, self(), fun.()})
          after
            @go_timeout -> :ok
          end
        end,
        [
          :monitor,
          max_heap_size: %{
            size: heap,
            kill: true,
            error_logger: true,
            include_shared_binaries: true
          }
        ]
      )

    {:reply, {:ok, pid}, %{state | pid: pid, ref: ref}}
  end

  # Only the current build may start IO, and only one IO at a time. An IO
  # process that already answered and exited may not have had its DOWN
  # handled yet (a build makes its configuration read, then its generation
  # IO): a dead IO process holds nothing.
  def handle_call({:io, _fun, build} = req, from, %{pid: build, io: io} = state)
      when io != nil do
    if Process.alive?(io) do
      {:reply, {:error, :busy}, state}
    else
      Process.demonitor(state.io_ref, [:flush])
      handle_call(req, from, %{state | io: nil, io_ref: nil})
    end
  end

  def handle_call({:io, fun, build}, _from, %{pid: build, io: nil} = state) do
    {pid, ref} =
      spawn_monitor(fn ->
        receive do
          :go -> send(build, {:io_result, self(), fun.()})
        after
          @go_timeout -> :ok
        end
      end)

    {:reply, {:ok, pid}, %{state | io: pid, io_ref: ref}}
  end

  def handle_call({:io, _fun, _build}, _from, state), do: {:reply, {:error, :busy}, state}

  def handle_call(:occupant, _from, state),
    do: {:reply, %{build: state.pid, io: state.io}, state}

  def handle_call(:output, _from, %{out: nil} = state),
    do: {:reply, %{pid: nil, busy: false}, state}

  def handle_call(:output, _from, %{out: out} = state),
    do: {:reply, %{pid: out.pid, busy: out.busy != nil}, state}

  def handle_call({:write, _sink, _iodata, _to}, _from, %{out: %{busy: busy}} = state)
      when busy != nil,
      do: {:reply, {:error, :busy}, state}

  def handle_call({:write, sink, iodata, to}, _from, state) do
    out = writer_for(state.out, sink)
    ref = make_ref()
    send(out.pid, {:line, ref, iodata, to, self()})
    {:reply, {:ok, ref}, %{state | out: %{out | busy: ref}}}
  end

  @impl true
  def handle_info({:DOWN, ref, :process, _, _}, %{ref: ref} = state),
    do: {:noreply, %{state | pid: nil, ref: nil}}

  def handle_info({:DOWN, ref, :process, _, _}, %{io_ref: ref} = state),
    do: {:noreply, %{state | io: nil, io_ref: nil}}

  # The writer answered: it holds no line now.
  def handle_info({:out_done, ref}, %{out: %{busy: ref} = out} = state),
    do: {:noreply, %{state | out: %{out | busy: nil}}}

  def handle_info({:DOWN, ref, :process, _, _}, %{out: %{mon: ref}} = state),
    do: {:noreply, %{state | out: nil}}

  def handle_info(_msg, state), do: {:noreply, state}

  # An idle writer for another sink is stopped and replaced.
  defp writer_for(%{sink: sink} = out, sink), do: out

  defp writer_for(out, sink) do
    if out do
      send(out.pid, :stop)
      Process.demonitor(out.mon, [:flush])
    end

    pid = spawn_link(fn -> writer_loop(sink) end)
    %{pid: pid, mon: Process.monitor(pid), sink: sink, busy: nil}
  end

  defp writer_loop(sink) do
    receive do
      :stop ->
        :ok

      {:line, ref, iodata, to, slot} ->
        result =
          try do
            Mjolnir.Relay.QuotaExport.write(sink, iodata)
          catch
            kind, reason -> {:error, {kind, reason}}
          end

        send(to, {:written, ref, result})
        send(slot, {:out_done, ref})
        writer_loop(sink)
    end
  end
end
