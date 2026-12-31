defmodule Mjolnir.Test.StandInStop do
  @moduledoc """
  The previous VM of a deploy whose VMs are names and states in the test.

  `lock/2` is the seam `:lock` of `Mjolnir.Deploy.Stop`. Under the VM's lock it sees
  to a `Mjolnir.Test.StandInVm` with the state that `vm_state` gives for the id, and
  the decision then reads that process and asks it to stop. No state, no process.

  The test that called `lock/2` owns its stand-ins. One that was kept is the same
  process in the next decision about its id, and all end with their owner. A process
  of anybody else under the id is waited for and never killed.
  """

  alias Mjolnir.Deploy.VmLock
  alias Mjolnir.Test.StandInVm

  @doc "`stopped` is called with the id of a VM that ends when it was asked to."
  def lock(vm_state, stopped) do
    owner = self()
    own = own()

    fn id, fun ->
      VmLock.transact(id, fn ->
        on_terminate = fn -> stopped.(id) end

        case vm_state.(id) do
          {:ok, state} ->
            whole = Map.put_new(state, :state, :running)
            stand_in(own, owner, id, whole: whole, on_terminate: on_terminate)

          _ ->
            for {^id, pid} <- :ets.take(own, id), do: kill(pid)
        end

        fun.()
      end)
    end
  end

  # The stand-ins of this test, by id. The table ends with the test.
  defp own do
    with nil <- Process.get(__MODULE__) do
      own = :ets.new(__MODULE__, [:public])
      Process.put(__MODULE__, own)
      own
    end
  end

  defp stand_in(own, owner, id, opts) do
    with [{^id, pid}] <- :ets.lookup(own, id), true <- Process.alive?(pid) do
      :ok = StandInVm.set(pid, opts)
    else
      _ ->
        nobody!(id)
        {:ok, pid} = StandInVm.start(id, nil, opts)
        :ets.insert(own, {id, pid})

        spawn(fn ->
          await_end(owner)
          kill(pid)
        end)
    end
  end

  # The stand-in of an earlier test ends with that test, in its own time.
  defp nobody!(id, left \\ 400) do
    cond do
      Mjolnir.VM.registered_process(id) == nil -> :ok
      left == 0 -> raise "another process is registered as #{id}"
      true -> Process.sleep(5) && nobody!(id, left - 1)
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
