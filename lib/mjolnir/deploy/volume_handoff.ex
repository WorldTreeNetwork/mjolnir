defmodule Mjolnir.Deploy.VolumeHandoff do
  @moduledoc """
  Cold replacement for a service reusing its own writable volume. The old
  root and durable record survive until the new app and route are confirmed.
  The scope's flock remains authoritative even during recovery.
  """
  alias Mjolnir.{VM, StateStore, Volumes}
  alias Mjolnir.Deploy.{Registry, VmLock, Runtime}
  require Logger

  def run(ops, app, prev, boot, start) do
    with {:ok, spec} <- Volumes.parse(boot[:volumes]),
         :ok <- Volumes.validate_spawn(boot) do
      case {prev, spec} do
        {%{service_vm_id: id}, %{"mode" => "rw", "workspace" => name}} when is_binary(id) ->
          case ops.record.(id) do
            {:ok,
             %{
               spawn_config: %{
                 "volumes" => %{"workspace" => ^name, "mode" => "rw"},
                 "owner_id" => owner
               }
             } = record}
            when owner == boot.owner_id ->
              VmLock.transact(id, fn ->
                Volumes.with_writer(owner, boot.volumes, fn ->
                  replace(ops, app, prev, record, start)
                end)
              end)

            _ ->
              start.(ops)
          end

        _ ->
          start.(ops)
      end
    end
  end

  defp replace(ops, app, prev, record, start) do
    id = prev.service_vm_id

    with {:ok, ^prev} <- ops.registry_get.(app),
         true <- ops.exclusive.(app, id),
         :ok <- ops.park.(id, record, Runtime.unit_name(app)) do
      result =
        try do
          start.(Map.put(ops, :parked, id))
        catch
          kind, reason -> {:error, {:cutover_exception, kind, reason}}
        end

      case result do
        {:ok, _} ->
          case ops.retire.(id) do
            :ok -> :ok
            err -> Logger.warning("volume handoff retained stopped root #{id}: #{inspect(err)}")
          end

          result

        {:error, reason} ->
          case ops.recover.(record, Runtime.unit_name(app)) do
            :ok -> {:error, reason}
            err -> {:error, {:recovery_failed, id, reason, err}}
          end
      end
    else
      {:error, _} = err -> err
      _ -> {:error, :unsafe_volume_handoff}
    end
  end

  def exclusive?(app, id) do
    with {:ok, _} <- Registry.generation(id) do
      others = Enum.reject(Registry.list(), &(&1.app_name == app))
      not Registry.names_vm?(others, Mjolnir.VmId.storage_id(id))
    else
      _ -> false
    end
  end

  # Disarm reconcile before stopping a failed candidate. VM.stop can fall
  # back to killing a wedged VMM, which ordinarily preserves running intent.
  def disarm(id) do
    case StateStore.get(id) do
      {:ok, record} -> StateStore.put(%{record | intent: :stopped})
      :not_found -> :ok
    end
  end

  def recover(record, unit) do
    with :ok <- StateStore.put(record),
         {:ok, %{state: :running, secrets_unlock_failure: nil}} <- VM.resume(record),
         {:ok, _} <-
           VM.exec(
             record.uuid,
             "systemctl start -- #{unit} && systemctl is-active --quiet -- #{unit}"
           ) do
      Mjolnir.Gateway.RouteReconciler.trigger()
      :ok
    end
  end

  def retire(id) do
    with :ok <- VM.forget(id) do
      Mjolnir.SecretEscrow.delete(id)
      Mjolnir.Identity.delete(id)
      :ok
    end
  end
end
