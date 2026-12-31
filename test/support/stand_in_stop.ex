defmodule Mjolnir.Test.StandInStop do
  @moduledoc """
  The previous VM of a deploy whose VMs are names and states in the test.

  `lock/2` is the seam `:lock` of `Mjolnir.Deploy.Stop`. Under the VM's lock it starts
  a `Mjolnir.Test.StandInVm` with the state that `vm_state` gives for the id, and the
  decision then reads that process and asks it to stop. No state, no process. A
  stand-in ends with the process that called `lock/2`, or when the next one of its id
  is started.
  """

  alias Mjolnir.Deploy.VmLock
  alias Mjolnir.Test.StandInVm

  @doc "`stopped` is called with the id of a VM that ends when it was asked to."
  def lock(vm_state, stopped) do
    owner = self()

    fn id, fun ->
      VmLock.transact(id, fn ->
        if pid = Mjolnir.VM.registered_process(id), do: kill(pid)

        with {:ok, state} <- vm_state.(id) do
          state = Map.put_new(state, :state, :running)
          opts = [whole: state, on_terminate: fn -> stopped.(id) end]
          {:ok, pid} = StandInVm.start(id, nil, opts)

          spawn(fn ->
            await_end(owner)
            kill(pid)
          end)
        end

        fun.()
      end)
    end
  end

  defp kill(pid) do
    Process.exit(pid, :kill)
    await_end(pid)
  end

  defp await_end(pid) do
    mon = Process.monitor(pid)

    receive do
      {:DOWN, ^mon, :process, _, _} -> :ok
    end
  end
end
