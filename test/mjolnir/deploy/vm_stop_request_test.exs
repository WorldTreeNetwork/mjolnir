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
    {returned, answers(tag), vm}
  end

  # Everything that was sent to the caller, in order.
  defp answers(tag) do
    receive do
      {^tag, answer} -> [answer | answers(tag)]
    after
      0 -> []
    end
  end

  # The same in a process that is traced: the clock the clause read, and what it
  # compared. The clause has no seam for its clock, so the calls themselves are seen.
  @traced [{System, :monotonic_time, 1}, {VM, :in_time?, 2}]
  defp judged(expiry_of) do
    test = self()

    pid =
      spawn_link(fn ->
        receive(do: (:start -> :ok))
        expiry = expiry_of.()
        {returned, answers, _} = take(:running, expiry)
        send(test, {:took, expiry, returned, answers})
      end)

    for {m, _, _} = call <- @traced do
      Code.ensure_loaded!(m)
      1 = :erlang.trace_pattern(call, [{:_, [], [{:return_trace}]}], [:local])
    end

    1 = :erlang.trace(pid, true, [:call])
    send(pid, :start)
    assert_receive {:took, expiry, returned, answers}
    for call <- @traced, do: :erlang.trace_pattern(call, false, [:local])
    ref = :erlang.trace_delivered(:all)
    assert_receive {:trace_delivered, :all, ^ref}

    assert [
             {:call, {System, :monotonic_time, [:millisecond]}},
             {:return_from, {System, :monotonic_time, 1}, now},
             {:call, {VM, :in_time?, compared}},
             {:return_from, {VM, :in_time?, 2}, in_time}
           ] = traces(pid)

    %{now: now, compared: compared, in_time: in_time, expiry: expiry, took: {returned, answers}}
  end

  defp traces(pid) do
    receive do
      {:trace, ^pid, kind, what} -> [{kind, what} | traces(pid)]
      {:trace, ^pid, kind, what, value} -> [{kind, what, value} | traces(pid)]
    after
      0 -> []
    end
  end

  describe "the clause" do
    test "V9, V11: accepted by a reply, and then a normal stop that carries none" do
      assert {returned, [:accepted], vm} = take(:running, soon())
      assert returned == {:stop, :normal, vm}
    end

    test "V7, V12: past its expiry it is refused and the process goes on as it was" do
      assert {returned, [], vm} = take(:running, past())
      assert returned == {:reply, {:refused, :expired}, vm}
    end

    test "V8, V12: a VM that is not running refuses and goes on as it was" do
      for state <- [:booting, :stopping, :paused, nil] do
        assert {returned, [], vm} = take(state, soon())
        assert returned == {:reply, {:refused, :not_running}, vm}
      end
    end

    test "V8: the clock is compared before the state" do
      assert {{:reply, {:refused, :expired}, _}, [], _} = take(:booting, past())
    end

    test "V7: at the expiry in time, one millisecond later not" do
      assert VM.in_time?(-6, -5)
      assert VM.in_time?(-5, -5)
      refute VM.in_time?(-4, -5)
    end
  end

  # The reading of the node's clock goes to the comparison as it is, and so does the
  # expiry. Repeated until the clause has judged at the very millisecond of the expiry.
  test "V7: the clause compares its own clock with the expiry, equality included" do
    assert Enum.any?(1..200, fn _ ->
             judged = judged(fn -> :erlang.monotonic_time(:millisecond) end)
             assert judged.compared == [judged.now, judged.expiry]
             assert judged.in_time == judged.now <= judged.expiry

             if judged.in_time,
               do: assert({{:stop, :normal, _}, [:accepted]} = judged.took),
               else: assert({{:reply, {:refused, :expired}, _}, []} = judged.took)

             judged.now == judged.expiry
           end)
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
