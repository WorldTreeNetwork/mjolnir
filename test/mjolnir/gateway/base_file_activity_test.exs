defmodule Mjolnir.Gateway.BaseFileActivityTest do
  @moduledoc """
  The count of the edits of the base gateway.toml (`add-serialised-vm-stop`, D6):
  task TB6, but for the decision that reads it, which `Mjolnir.Deploy.StopTest` has.
  """

  use ExUnit.Case, async: false

  alias Mjolnir.Gateway.BaseFile
  alias Mjolnir.Gateway.Certs
  alias Mjolnir.Test.LockWait

  @key {BaseFile, :activity}

  setup do
    ref = :persistent_term.get(@key)
    on_exit(fn -> :persistent_term.put(@key, ref) end)
    :persistent_term.put(@key, :atomics.new(2, []))
    :ok
  end

  test "two edits one after the other: both numbers two higher, and apart inside" do
    {ref, began, began} = BaseFile.activity()
    inside = BaseFile.transact(fn -> BaseFile.activity() end)
    assert inside == {ref, began + 1, began}
    assert BaseFile.activity() == {ref, began + 1, began + 1}
    BaseFile.transact(fn -> :ok end)
    assert BaseFile.activity() == {ref, began + 2, began + 2}
  end

  test "an edit that raises, throws or exits has finished" do
    {ref, n, n} = BaseFile.activity()
    assert_raise RuntimeError, fn -> BaseFile.transact(fn -> raise "no" end) end
    assert catch_throw(BaseFile.transact(fn -> throw(:no) end)) == :no
    assert catch_exit(BaseFile.transact(fn -> exit(:no) end)) == :no
    assert BaseFile.activity() == {ref, n + 3, n + 3}
  end

  test "a holder that was killed leaves the numbers apart, and the next edit joins them first" do
    {ref, n, n} = BaseFile.activity()
    {pid, mon} = holder()
    Process.exit(pid, :kill)
    assert_receive {:DOWN, ^mon, :process, ^pid, :killed}
    assert BaseFile.activity() == {ref, n + 1, n}

    # Inside, only this edit is in flight.
    assert BaseFile.transact(fn -> BaseFile.activity() end) == {ref, n + 2, n + 1}
    assert BaseFile.activity() == {ref, n + 2, n + 2}
  end

  test "the count is made under the lock: an edit that waits for it has not begun" do
    {ref, n, n} = BaseFile.activity()
    {pid, _} = holder()
    test = self()

    # It has asked for the lock and was refused.
    waiter =
      LockWait.refused!(BaseFile, fn ->
        BaseFile.transact(fn -> send(test, {:waiter, BaseFile.activity()}) end)
      end)

    assert Process.alive?(waiter)
    refute_received {:waiter, _}
    assert BaseFile.activity() == {ref, n + 1, n}
    send(pid, :go)
    assert_receive {:waiter, {^ref, began, finished}}, 5_000
    assert {began, finished} == {n + 2, n + 1}
  end

  test "an edit that begins between the two readings of `began` gives no sample" do
    test = self()

    read = fn ref, index ->
      value = :atomics.get(ref, index)
      send(test, {:read, index})
      # After the first number was read, and once.
      if Process.put(:edited, true) == nil, do: BaseFile.transact(fn -> :ok end)
      value
    end

    assert BaseFile.activity(read) == :unknown
    assert_received {:read, 1}
    assert_received {:read, 2}
    assert_received {:read, 1}
    assert {_, n, n} = BaseFile.activity(read)
  end

  test "an edit that finishes during the read is at rest from that instant on" do
    {pid, mon} = holder()

    read = fn ref, index ->
      if index == 2 do
        send(pid, :go)
        assert_receive {:DOWN, ^mon, :process, ^pid, :normal}
      end

      :atomics.get(ref, index)
    end

    assert {_, n, n} = BaseFile.activity(read)
  end

  test "without a reference there is no sample, and the first edit makes one and is in it" do
    :persistent_term.erase(@key)
    assert BaseFile.activity() == :unknown
    assert {ref, 1, 0} = BaseFile.transact(fn -> BaseFile.activity() end)
    assert BaseFile.activity() == {ref, 1, 1}
  end

  # A caller that came in by `rpc` before the application started. Wrong: its pass is
  # not in the count, and both samples of a decision show nothing in flight.
  test "steer 44: an edit that spans the start of the application is in the count" do
    :persistent_term.erase(@key)
    {pid, mon} = holder()
    assert {ref, 1, 0} = BaseFile.activity()
    # It does not wait for the edit: the count is there.
    assert {:error, {:already_started, _}} = Mjolnir.Application.start(:normal, [])
    assert BaseFile.activity() == {ref, 1, 0}
    send(pid, :go)
    assert_receive {:DOWN, ^mon, :process, ^pid, :normal}
    assert BaseFile.activity() == {ref, 1, 1}
  end

  # Wrong: made outside the lock; made again without a second look.
  test "steer 44: the application makes the count under the lock, and looks again there" do
    :persistent_term.erase(@key)
    test = self()

    # Has the lock, and no count yet.
    holder =
      spawn(fn ->
        :global.trans(
          {BaseFile, self()},
          fn ->
            send(test, :held)
            receive(do: (:go -> :ok))
          end,
          [node()]
        )
      end)

    on_exit(fn -> Process.exit(holder, :kill) end)
    assert_receive :held

    starter = LockWait.refused!(BaseFile, fn -> send(test, {:counts, BaseFile.count_edits()}) end)
    assert Process.alive?(starter)
    assert BaseFile.activity() == :unknown
    ref = :atomics.new(2, [])
    :persistent_term.put(@key, ref)
    send(holder, :go)
    assert_receive {:counts, :ok}, 12_000
    assert BaseFile.activity() == {ref, 0, 0}
  end

  test "a count that exists is found without the lock" do
    {pid, _} = holder()
    assert Task.await(Task.async(&BaseFile.count_edits/0), 1_000) == :ok
    send(pid, :go)
  end

  test "a start of the application makes the count, and a second one keeps it with an edit inside" do
    :persistent_term.erase(@key)
    # The supervisor of this node has the name, so nothing is started twice.
    assert {:error, {:already_started, _}} = Mjolnir.Application.start(:normal, [])
    assert {ref, 0, 0} = BaseFile.activity()

    {pid, mon} = holder()
    assert {:error, {:already_started, _}} = Mjolnir.Application.start(:normal, [])
    assert BaseFile.activity() == {ref, 1, 0}
    send(pid, :go)
    assert_receive {:DOWN, ^mon, :process, ^pid, :normal}
    assert BaseFile.activity() == {ref, 1, 1}
  end

  test "`Certs.ensure/2` is one pass per call, also one that fails" do
    dir = Path.join(System.tmp_dir!(), "activity-#{Mjolnir.VmId.generate()}")
    File.mkdir_p!(dir)
    on_exit(fn -> File.rm_rf(dir) end)
    path = Path.join(dir, "gateway.toml")
    {ref, n, n} = BaseFile.activity()

    for passes <- 1..2 do
      # No file: read, refused and left.
      _ = Certs.ensure("activity.example.com", gateway_toml_path: path, cert_dir: dir)
      assert BaseFile.activity() == {ref, n + passes, n + passes}
    end
  end

  # A process inside `transact/1` until it is told to go.
  defp holder do
    test = self()

    {pid, mon} =
      spawn_monitor(fn ->
        BaseFile.transact(fn ->
          send(test, {:inside, self()})

          receive do
            :go -> :ok
          end
        end)
      end)

    on_exit(fn -> Process.exit(pid, :kill) end)
    assert_receive {:inside, ^pid}
    {pid, mon}
  end
end
