defmodule Mjolnir.CoreSchedCookie do
  @moduledoc """
  Holds one core-scheduling cookie for the application's lifetime.

  Cloud Hypervisor defaults to `core_scheduling=vm`. On an SMT host where no
  process holds a cookie, each launch switches core scheduling on, which
  cost about 12 ms to kernel entry in the bun-microkernel measurements. A
  long-lived holder keeps it on and keeps guests isolated. Mjolnir never
  passes `core_scheduling=off`.

  The holder is `priv/core_sched_hold.py`, a port that calls
  `prctl(PR_SCHED_CORE, PR_SCHED_CORE_CREATE, 0, 0, 0)` and then reads stdin
  until it closes. When this process (or the BEAM) ends, stdin closes and
  the holder exits. Where the kernel refuses (no SMT, no `CONFIG_SCHED_CORE`,
  no Python), this logs once and does nothing else. `:core_sched_cookie`
  set to false turns it off.
  """

  use GenServer
  require Logger

  def start_link(opts \\ []), do: GenServer.start_link(__MODULE__, opts, name: __MODULE__)

  @doc "`:held`, `{:unsupported, reason}` or `:starting`."
  def status, do: GenServer.call(__MODULE__, :status)

  @impl true
  def init(opts) do
    if Keyword.get(opts, :enabled, Application.get_env(:mjolnir, :core_sched_cookie, true)) do
      {:ok, %{port: nil, status: :starting}, {:continue, {:start, opts}}}
    else
      {:ok, %{port: nil, status: {:unsupported, :disabled}}}
    end
  end

  @impl true
  def handle_continue({:start, opts}, state) do
    python = Keyword.get(opts, :python) || Application.get_env(:mjolnir, :python3_bin, "python3")
    script = Keyword.get(opts, :script, Path.join(:code.priv_dir(:mjolnir), "core_sched_hold.py"))

    case System.find_executable(python) do
      nil ->
        Logger.info("core scheduling cookie not held: python3 not found")
        {:noreply, %{state | status: {:unsupported, :python_missing}}}

      exe ->
        port =
          Port.open({:spawn_executable, exe}, [
            :binary,
            :exit_status,
            {:line, 256},
            args: ["-I", script]
          ])

        {:noreply, %{state | port: port}}
    end
  end

  @impl true
  def handle_call(:status, _from, state), do: {:reply, state.status, state}

  @impl true
  def handle_info({port, {:data, {:eol, "held"}}}, %{port: port} = state) do
    Logger.debug("core scheduling cookie held")
    {:noreply, %{state | status: :held}}
  end

  def handle_info({port, {:data, {:eol, "unsupported " <> why}}}, %{port: port} = state) do
    Logger.info("core scheduling cookie not held: #{why}")
    {:noreply, %{state | status: {:unsupported, why}}}
  end

  def handle_info({port, {:exit_status, code}}, %{port: port} = state) do
    status =
      case state.status do
        {:unsupported, _} = s ->
          s

        _ ->
          Logger.warning("core scheduling cookie holder exited (#{code})")
          {:unsupported, {:exited, code}}
      end

    {:noreply, %{state | port: nil, status: status}}
  end

  def handle_info(_msg, state), do: {:noreply, state}
end
