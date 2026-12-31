defmodule Mjolnir.Test.LockWait do
  @moduledoc """
  A process that is known to wait for a `:global` lock.

  Seen in the calls of the lock itself: the process asked for this resource, was
  refused, and went to sleep before it asks again. So a test that goes on from here
  has not merely waited long enough for that.
  """

  import ExUnit.Assertions

  @calls [{:global, :set_lock, 4}, {:global, :random_sleep, 1}]

  @doc "Runs `fun` in a process of its own. Returns when the lock on `resource` was refused to it."
  def refused!(resource, fun) do
    pid = spawn(fn -> receive(do: (:start -> fun.())) end)
    ExUnit.Callbacks.on_exit(fn -> Process.exit(pid, :kill) end)
    refused_to!(resource, pid, fn -> send(pid, :start) end)
    pid
  end

  @doc "The same of a process that runs already, and comes to the lock after `go`."
  def refused_to!(resource, pid, go) do
    for call <- @calls, do: 1 = :erlang.trace_pattern(call, true, [:local])
    1 = :erlang.trace(pid, true, [:call])
    go.()

    assert_receive {:trace, ^pid, :call, {:global, :set_lock, [{^resource, ^pid} | _]}}, 5_000
    assert_receive {:trace, ^pid, :call, {:global, :random_sleep, _}}, 5_000

    :erlang.trace(pid, false, [:call])
    for call <- @calls, do: :erlang.trace_pattern(call, false, [:local])
    ref = :erlang.trace_delivered(pid)
    assert_receive {:trace_delivered, ^pid, ^ref}
    flush(pid)
  end

  defp flush(pid) do
    receive do
      {:trace, ^pid, :call, {:global, _, _}} -> flush(pid)
    after
      0 -> :ok
    end
  end
end
