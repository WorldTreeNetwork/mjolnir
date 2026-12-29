defmodule Mjolnir.Test.GatewayUnit do
  @moduledoc """
  The running `mjolnir-gateway` unit of a Linux host, for the tests that need a
  real control group.

  Where the unit is missing they print `skipped: <reason>`. With
  `MJOLNIR_TEST_REQUIRE_LINUX_FIXTURES=1` they fail instead, so a run that is
  meant to prove the default reader cannot pass without having done so.
  """

  import ExUnit.Assertions, only: [flunk: 1]
  import ExUnit.Callbacks, only: [on_exit: 1]

  alias Mjolnir.Test.GatewayBinary, as: Binary
  alias Mjolnir.Test.GatewaySim, as: Sim

  @require "MJOLNIR_TEST_REQUIRE_LINUX_FIXTURES"
  @procs "/sys/fs/cgroup/system.slice/mjolnir-gateway.service/cgroup.procs"
  @socket "/run/mjolnir-gateway/serving.sock"

  @doc "Run `fun` with the unit's socket, or say why not."
  def with_unit(fun) do
    case Enum.find(missing(), fn {_reason, missing?} -> missing?.() end) do
      nil -> fun.(@socket)
      {reason, _} -> skip(reason)
    end
  end

  @doc "Say that a fixture is missing, or fail when it is required."
  def skip(reason) do
    if System.get_env(@require) == "1",
      do: flunk("#{@require}=1, and a fixture is missing: #{reason}"),
      else: IO.puts("skipped: #{reason}")
  end

  # In order: each is looked at only when the ones before it are there.
  defp missing do
    [
      {"this is not Linux", fn -> :os.type() != {:unix, :linux} end},
      {"no control group at #{@procs}", fn -> not File.regular?(@procs) end},
      {"no process in #{@procs}", fn -> pids() == [] end},
      {"no entry at #{@socket}", fn -> match?({:error, _}, File.lstat(@socket)) end},
      {"no executable of the gateway", fn -> executable() == nil end},
      {"this runs neither as root nor as the unit's user",
       fn -> me() not in [0, elem(user(), 0)] end},
      {"no setpriv, which starts the copy as the unit's user",
       fn -> me() != elem(user(), 0) and System.find_executable("setpriv") == nil end},
      {"no openssl", fn -> System.find_executable("openssl") == nil end}
    ]
  end

  @doc "The process ids of the unit, read here and not by the code under test."
  def pids do
    for text <- @procs |> File.read!() |> String.split(), do: String.to_integer(text)
  end

  @doc "`{uid, gid}` of a process."
  def user(pid \\ nil) do
    %{uid: uid, gid: gid} = File.stat!("/proc/#{pid || hd(pids())}")
    {uid, gid}
  end

  defp me, do: File.stat!("/proc/self").uid

  # What the unit runs, or this checkout's build where that has been replaced.
  defp executable do
    with {:ok, path} <- File.read_link("/proc/#{hd(pids())}/exe"),
         true <- File.regular?(path) do
      path
    else
      _ -> if File.regular?(Binary.bin()), do: Binary.bin()
    end
  end

  @doc """
  A second gateway, started by hand as the unit's user, with a socket, files and
  a state directory of its own.
  """
  def copy! do
    {uid, gid} = user()
    dir = Binary.files!(Sim.domain("example.com"))
    {_, 0} = System.cmd("chown", ["-R", "#{uid}:#{gid}", dir])

    command =
      if me() == uid, do: [], else: ~w(setpriv --reuid #{uid} --regid #{gid} --clear-groups)

    copy = Binary.start!(dir, bin: executable(), under: command, owner: "#{uid}:#{gid}")

    # A release build does not end with the pipe of its input.
    on_exit(fn -> System.cmd("kill", ["-KILL", "#{copy.pid}"], stderr_to_stdout: true) end)
    copy
  end
end
