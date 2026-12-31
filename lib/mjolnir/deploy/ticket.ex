defmodule Mjolnir.Deploy.Ticket do
  @moduledoc """
  One attempt at the Iroh ticket of a service VM (mjolnir-z1ig).

  The boot waits 5 s for the guest's Iroh and records the ticket only when it is
  ready by then. `Mjolnir.VM.get_ticket/1` reads that record, so on its own it
  never sees a guest that was ready later. This asks the guest when nothing is
  recorded. `Mjolnir.Deploy.Runtime` repeats the attempt until its deadline.
  """

  alias Mjolnir.VM

  # The question runs inside the VM process and holds it for about this long.
  @probe_ms 1_000

  @doc """
  The recorded ticket, or the one the guest reports now.

  An exit of the VM process, or its silence, is `{:error, :not_ready}`: the next
  attempt finds the VM again or answers `{:error, :not_found}`.
  """
  @spec get(String.t()) :: {:ok, String.t()} | {:error, term()}
  def get(vm_id) do
    with {:error, :not_ready} <- VM.get_ticket(vm_id),
         {:ok, _} <- VM.await_pty(vm_id, @probe_ms) do
      # Read back what was recorded: for a VM without Iroh `await_pty/2` answers
      # the VM id, which is no ticket.
      VM.get_ticket(vm_id)
    else
      {:error, :timeout} -> {:error, :not_ready}
      other -> other
    end
  catch
    :exit, _reason -> {:error, :not_ready}
  end
end
