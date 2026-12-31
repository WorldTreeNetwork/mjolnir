defmodule Mjolnir.Deploy.VmStopRequestTest do
  @moduledoc """
  The stop request that expires, as `Mjolnir.VM` answers it
  (`add-serialised-vm-stop`, D4): the lines of task TB2 that need no decision, and
  the lookup that goes with them. V7 to V12 are the conditions of design D8.
  """

  use ExUnit.Case, async: false

  alias Mjolnir.Test.StandInVm
  alias Mjolnir.VM

  defp clock, do: System.monotonic_time(:millisecond)
  defp soon, do: clock() + 60_000
  defp past, do: clock() - 1

  # The real clause, called with a VM's state. Its answer by a reply of its own.
  defp take(state, expiry) do
    tag = make_ref()
    vm = %VM{id: "vm", state: state}
    returned = VM.handle_call({:stop_by, expiry}, {self(), tag}, vm)

    answer =
      receive do
        {^tag, answer} -> answer
      after
        0 -> nil
      end

    {returned, answer, vm}
  end

  describe "the clause" do
    test "V9, V11: accepted by a reply, and then a normal stop that carries none" do
      assert {returned, :accepted, vm} = take(:running, soon())
      assert returned == {:stop, :normal, vm}
    end

    test "V7, V12: past its expiry it is refused and the process goes on as it was" do
      assert {returned, nil, vm} = take(:running, past())
      assert returned == {:reply, {:refused, :expired}, vm}
    end

    test "V8, V12: a VM that is not running refuses and goes on as it was" do
      for state <- [:booting, :stopping, :paused, nil] do
        assert {returned, nil, vm} = take(state, soon())
        assert returned == {:reply, {:refused, :not_running}, vm}
      end
    end

    test "V8: the clock is compared before the state" do
      assert {{:reply, {:refused, :expired}, _}, nil, _} = take(:booting, past())
    end

    test "V7: at the expiry in time, one millisecond later not" do
      assert VM.in_time?(-6, -5)
      assert VM.in_time?(-5, -5)
      refute VM.in_time?(-4, -5)
    end
  end

  describe "in a process" do
    defp vm!(opts) do
      id = Mjolnir.VmId.generate()
      {:ok, pid} = StandInVm.start(id, "10.0.0.1", opts)
      on_exit(fn -> Process.exit(pid, :kill) end)
      {pid, Process.monitor(pid)}
    end

    test "V9: the answer is there while the end is held, and the end is normal" do
      test = self()

      held = fn ->
        send(test, :ending)

        receive do
          :release -> :ok
        end
      end

      {pid, mon} = vm!(on_terminate: held)
      assert GenServer.call(pid, {:stop_by, soon()}, 1_000) == :accepted
      assert_receive :ending
      refute_received {:DOWN, ^mon, _, _, _}
      send(pid, :release)
      assert_receive {:DOWN, ^mon, :process, ^pid, :normal}
    end

    test "V7: exactly at the expiry it is accepted, one millisecond later it is not" do
      {pid, mon} = vm!(now: fn -> 1_001 end)
      assert GenServer.call(pid, {:stop_by, 1_000}) == {:refused, :expired}
      assert GenServer.call(pid, {:stop_by, 1_001}) == :accepted
      assert_receive {:DOWN, ^mon, :process, ^pid, :normal}
    end

    test "V12: after each refusal it runs on, registered as before" do
      {pid, mon} = vm!([])
      assert GenServer.call(pid, {:stop_by, past()}) == {:refused, :expired}
      StandInVm.set(pid, state: :booting)
      assert GenServer.call(pid, {:stop_by, soon()}) == {:refused, :not_running}
      assert %{state: :booting} = GenServer.call(pid, :get_state)
      refute_received {:DOWN, ^mon, _, _, _}
    end
  end

  describe "the lookup" do
    test "V10: by the exact id, and then by the canonical one" do
      legacy = "0f8fad5b-d9cb-469f-a165-70867728950e"
      canonical = Mjolnir.VmId.storage_id(legacy)
      refute canonical == legacy
      assert VM.registered_process(legacy) == nil

      {:ok, new} = StandInVm.start(canonical, "10.0.0.1")
      on_exit(fn -> Process.exit(new, :kill) end)
      assert VM.registered_process(canonical) == new
      assert VM.registered_process(legacy) == new

      {:ok, old} = StandInVm.start(legacy, "10.0.0.1")
      on_exit(fn -> Process.exit(old, :kill) end)
      assert VM.registered_process(legacy) == old
      assert VM.registered_process(canonical) == new
    end
  end
end
