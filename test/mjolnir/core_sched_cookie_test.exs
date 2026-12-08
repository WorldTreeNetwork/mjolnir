defmodule Mjolnir.CoreSchedCookieTest do
  use ExUnit.Case, async: false

  test "a holder started with options reports held or unsupported, never a crash" do
    {:ok, pid} = GenServer.start_link(Mjolnir.CoreSchedCookie, [])

    status =
      Enum.find_value(1..100, fn _ ->
        case GenServer.call(pid, :status) do
          :starting -> Process.sleep(20) && nil
          other -> other
        end
      end)

    assert status == :held or match?({:unsupported, _}, status)
    GenServer.stop(pid)
  end

  test "disabled does nothing" do
    {:ok, pid} = GenServer.start_link(Mjolnir.CoreSchedCookie, enabled: false)
    assert GenServer.call(pid, :status) == {:unsupported, :disabled}
    GenServer.stop(pid)
  end

  test "a missing interpreter is skipped gracefully" do
    {:ok, pid} = GenServer.start_link(Mjolnir.CoreSchedCookie, python: "no-such-python-xyz")
    Process.sleep(50)
    assert GenServer.call(pid, :status) == {:unsupported, :python_missing}
    GenServer.stop(pid)
  end
end
