defmodule Mjolnir.Gateway.RouteReconciler do
  @moduledoc """
  Keeps the gateway local-route drop-in (`Mjolnir.Gateway.Routes`) fresh.

  Subscribes to `Mjolnir.EventBus` (`:all`) and re-renders the drop-in on VM
  lifecycle changes, on deploy cutover (`trigger/0`, called from
  `Mjolnir.Deploy.Runtime` after the registry write), and once on boot. Renders
  are **debounced** (default 500ms) so a burst of events coalesces into a single
  write + `systemctl reload`.

  Started only when `:gateway_routes_enabled` is true (see
  `Mjolnir.Application`); `trigger/0` is a safe no-op when it is not running, so
  callers never need to know whether the feature is on.
  """

  use GenServer
  require Logger

  alias Mjolnir.Gateway.Routes

  @debounce_ms 500

  # Re-render at these delays after boot (mjolnir-do5).
  #
  # The boot render fires long before service VMs finish resuming, so it sees
  # them as not-running and emits NO route for their custom domains — and
  # nothing re-triggers afterwards, because `@trigger_events` only fire if some
  # OTHER VM happens to change state. On 2026-08-07 the boot render beat the
  # service VM's resume by two seconds and left startupcentral.build 400ing
  # until an operator noticed.
  #
  # Resume is not something we can wait on synchronously (VMs boot
  # independently, and a wedged one may never arrive), so sweep a few times as
  # startup settles. Renders are idempotent — an unchanged route set rewrites
  # identical bytes — so extra passes are free.
  @settle_delays_ms [15_000, 60_000, 180_000]

  # EventBus events that change the set of running+local VMs, hence the routes.
  @trigger_events [:vm_spawned, :vm_started, :vm_restored, :vm_stopped, :vm_dormant]

  @spec start_link(keyword()) :: GenServer.on_start()
  def start_link(opts \\ []) do
    GenServer.start_link(__MODULE__, opts, name: Keyword.get(opts, :name, __MODULE__))
  end

  @doc """
  The default post-boot settle delays.

  Exposed so a test can assert the sweep is actually ENABLED by default —
  tests that pass `:settle_delays_ms` explicitly prove the mechanism works but
  would happily pass with the default emptied, which is exactly the regression
  mjolnir-do5 is about.
  """
  @spec default_settle_delays_ms() :: [pos_integer()]
  def default_settle_delays_ms, do: @settle_delays_ms

  @doc """
  Request a debounced re-render. Safe no-op if the reconciler is not running
  (e.g. feature flag off), so deploy/runtime can call it unconditionally.
  """
  @spec trigger(GenServer.server()) :: :ok
  def trigger(server \\ __MODULE__) do
    case GenServer.whereis(server) do
      nil -> :ok
      pid -> GenServer.cast(pid, :trigger)
    end
  end

  @doc """
  Render, reload, and wait for confirmation. Safe `:ok` when this server is
  not running. The call runs on the reconciler so it cannot overlap another
  render, and it does not take the base-file lock.
  """
  # One in-flight render is a validation (10s) plus confirmation (10s). This
  # call waits out that render, then its own validation and confirmation.
  @publish_timeout_ms 45_000

  @spec publish_timeout_ms() :: pos_integer()
  def publish_timeout_ms, do: @publish_timeout_ms

  @spec publish(GenServer.server(), timeout()) ::
          :ok | {:ok, :confirmed | :pending} | {:error, term()}
  def publish(server \\ __MODULE__, timeout \\ @publish_timeout_ms) do
    case GenServer.whereis(server) do
      nil ->
        :ok

      pid ->
        ref = make_ref()
        GenServer.cast(pid, {:listen, self(), ref})

        receive do
          {:route_publish, ^ref, result} -> result
        after
          timeout -> {:ok, :pending}
        end
    end
  end

  @impl true
  def init(opts) do
    Process.flag(:trap_exit, true)
    Mjolnir.EventBus.subscribe(:all)
    Mjolnir.Gateway.Serving.log_mode(Keyword.get(opts, :render_opts, []))

    state = %{
      debounce: Keyword.get(opts, :debounce_ms, @debounce_ms),
      retry_ms: Keyword.get(opts, :retry_ms, 30_000),
      render_opts: Keyword.get(opts, :render_opts, []),
      timer: nil,
      retry: nil,
      worker: nil,
      worker_ref: nil,
      worker_mon: nil,
      again: false,
      listeners: []
    }

    # Sweep again as startup settles, so routes for VMs that were still resuming
    # during the boot render get emitted (mjolnir-do5). Sent as a distinct
    # message so these never cancel — or get cancelled by — the debounce timer.
    for delay <- Keyword.get(opts, :settle_delays_ms, @settle_delays_ms) do
      Process.send_after(self(), :settle_render, delay)
    end

    # Reconcile once on boot (debounced, so it coalesces with any early events).
    {:ok, schedule(state)}
  end

  @impl true
  def handle_cast({:listen, caller, ref}, state) do
    {:noreply, listen(state, caller, ref)}
  end

  @impl true
  def handle_cast(:trigger, state), do: {:noreply, note_trigger(state)}

  @impl true
  def handle_info({:mjolnir_event, _vm_id, event, _payload}, state)
      when event in @trigger_events do
    {:noreply, note_trigger(state)}
  end

  def handle_info({:mjolnir_event, _vm_id, _event, _payload}, state), do: {:noreply, state}

  def handle_info(:render, state) do
    {:noreply, begin_render(%{state | timer: nil})}
  end

  def handle_info(:retry, state) do
    {:noreply, begin_render(%{state | retry: nil})}
  end

  def handle_info(:settle_render, state) do
    Logger.debug("Gateway.RouteReconciler: settle re-render")
    {:noreply, begin_render(state)}
  end

  def handle_info({:published, ref, result}, %{worker_ref: ref} = state) do
    {:noreply, finish_publication(state, result)}
  end

  def handle_info({:EXIT, pid, reason}, %{worker: pid} = state) do
    {:noreply, finish_publication(state, {:error, {:render_exit, reason}})}
  end

  def handle_info({:EXIT, _pid, _reason}, state), do: {:noreply, state}

  def handle_info(_msg, state), do: {:noreply, state}

  # A normal stop does not kill a linked worker. Finish the one that is
  # still writing so it cannot rename over the next reconciler's file.
  @impl true
  def terminate(_reason, %{worker: worker}) when is_pid(worker) do
    ref = Process.monitor(worker)
    Process.exit(worker, :kill)

    receive do
      {:DOWN, ^ref, :process, ^worker, _} -> :ok
    after
      1_000 -> :ok
    end
  end

  def terminate(_reason, _state), do: :ok

  defp note_trigger(%{worker: worker} = state) when worker != nil do
    %{cancel_timer(state) | again: true}
  end

  defp note_trigger(state), do: schedule(state)

  defp listen(%{worker: nil} = state, caller, ref) do
    begin_render(%{state | listeners: [{caller, ref, :this}]})
  end

  defp listen(state, caller, ref) do
    %{state | again: true, listeners: [{caller, ref, :next} | state.listeners]}
  end

  defp begin_render(%{worker: worker} = state) when worker != nil do
    %{state | again: true}
  end

  defp begin_render(state) do
    parent = self()
    ref = make_ref()
    opts = state.render_opts

    pid =
      spawn_link(fn ->
        send(parent, {:published, ref, render_now(opts)})
      end)

    %{cancel_timer(state) | worker: pid, worker_ref: ref, worker_mon: nil}
  end

  defp finish_publication(state, result) do
    if state.worker_mon, do: Process.demonitor(state.worker_mon, [:flush])
    reply_listeners(state.listeners, :this, public_result(result))

    state = %{state | worker: nil, worker_ref: nil, worker_mon: nil}

    state =
      case result do
        {:ok, _, {:confirmed, _, {kind, _, _, _}}} when kind in [:socket, :unchanged] ->
          cancel_retry(state)

        {:ok, _, {:confirmed, _, omitted, {kind, _, _, _}}}
        when kind in [:socket, :unchanged] and omitted != [] ->
          schedule_retry(state)

        {:ok, _, {:confirmed, _, _omitted, {kind, _, _, _}}} when kind in [:socket, :unchanged] ->
          cancel_retry(state)

        {:ok, _, {:confirmed, _, omitted}} when is_list(omitted) and omitted != [] ->
          schedule_retry(state)

        {:ok, _, {:confirmed, _}} ->
          cancel_retry(state)

        {:ok, _, :pending} ->
          schedule_retry(state)

        {:ok, _} ->
          cancel_retry(state)

        _ ->
          schedule_retry(state)
      end

    if state.again do
      next = for {caller, ref, :next} <- state.listeners, do: {caller, ref, :this}
      begin_render(%{state | again: false, listeners: next})
    else
      %{state | listeners: []}
    end
  end

  defp reply_listeners(listeners, tag, result) do
    Enum.each(listeners, fn
      {caller, ref, ^tag} -> send(caller, {:route_publish, ref, result})
      _ -> :ok
    end)
  end

  defp public_result({:ok, _routes, {:confirmed, body, omitted, evidence}})
       when is_map(body) and is_list(omitted) and is_tuple(evidence),
       do: {:ok, :confirmed, body, omitted, evidence}

  defp public_result({:ok, _routes, {:confirmed, body, {kind, _, _, _} = evidence}})
       when is_map(body) and kind in [:socket, :unchanged],
       do: {:ok, :confirmed, body, [], evidence}

  defp public_result({:ok, _routes, {:confirmed, body, []}}) when is_map(body),
    do: {:ok, :confirmed, body}

  defp public_result({:ok, _routes, {:confirmed, body, omitted}})
       when is_map(body) and is_list(omitted),
       do: {:ok, :confirmed, body, omitted}

  defp public_result({:ok, _routes, {:confirmed, body}}) when is_map(body),
    do: {:ok, :confirmed, body}

  defp public_result({:ok, _routes, :pending}), do: {:ok, :pending}
  defp public_result({:ok, _routes}), do: {:ok, :confirmed}
  defp public_result(other), do: other

  defp cancel_timer(%{timer: nil} = state), do: state

  defp cancel_timer(%{timer: timer} = state) do
    Process.cancel_timer(timer)
    %{state | timer: nil}
  end

  defp schedule(%{timer: timer, debounce: debounce} = state) do
    if timer, do: Process.cancel_timer(timer)
    %{state | timer: Process.send_after(self(), :render, debounce)}
  end

  defp render_now(opts) do
    result =
      try do
        case Routes.render_and_reload(opts) do
          {:ok, routes, {:confirmed, body}} = ok when is_map(body) ->
            Logger.debug("Gateway.RouteReconciler: rendered #{length(routes)} route(s)")
            ok

          {:ok, routes, {:confirmed, body, omitted, evidence}} = ok
          when is_map(body) and is_list(omitted) and is_tuple(evidence) ->
            Logger.debug("Gateway.RouteReconciler: rendered #{length(routes)} route(s)")
            ok

          {:ok, routes, {:confirmed, body, {kind, _, _, _}}} = ok
          when is_map(body) and kind in [:socket, :unchanged] ->
            Logger.debug("Gateway.RouteReconciler: rendered #{length(routes)} route(s)")
            ok

          {:ok, routes, {:confirmed, body, omitted}} = ok
          when is_map(body) and is_list(omitted) ->
            Logger.debug("Gateway.RouteReconciler: rendered #{length(routes)} route(s)")
            ok

          {:ok, routes, :pending} = ok ->
            Logger.debug("Gateway.RouteReconciler: rendered #{length(routes)} route(s)")
            ok

          {:ok, routes} = ok ->
            Logger.debug("Gateway.RouteReconciler: rendered #{length(routes)} route(s)")
            ok

          {:error, reason} = err ->
            Logger.warning("Gateway.RouteReconciler: render failed: #{inspect(reason)}")
            err
        end
      rescue
        e ->
          Logger.warning("Gateway.RouteReconciler: render crashed: #{Exception.message(e)}")
          {:error, :render_crashed}
      end

    result
  end

  defp schedule_retry(%{retry: timer} = state) when timer != nil, do: state

  defp schedule_retry(%{retry_ms: ms} = state) do
    %{state | retry: Process.send_after(self(), :retry, ms)}
  end

  defp cancel_retry(%{retry: nil} = state), do: state

  defp cancel_retry(%{retry: timer} = state) do
    Process.cancel_timer(timer)
    %{state | retry: nil}
  end
end
