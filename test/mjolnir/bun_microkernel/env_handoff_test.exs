defmodule Mjolnir.BunMicrokernel.EnvHandoffTest do
  # Real helper process, real Unix sockets, a fake VMM. The fake VMM is a
  # python3 process in this test's own cgroup, so the identity checks run
  # for real against /proc; only the scope/slice names are this cgroup's.
  use ExUnit.Case, async: false

  alias Mjolnir.BunMicrokernel.{EnvFrame, EnvHandoff}

  @fake Path.expand("../../support/bun_microkernel/fake_vmm.py", __DIR__)

  setup do
    tmp = Path.join(System.tmp_dir!(), "mj-handoff-#{System.unique_integer([:positive])}")
    dir = Path.join(tmp, "vm.bunmk")
    File.mkdir_p!(dir)
    File.chmod!(dir, 0o700)
    on_exit(fn -> File.rm_rf(tmp) end)

    [slice, scope] =
      File.read!("/proc/self/cgroup")
      |> String.split("\n", trim: true)
      |> Enum.find_value(fn
        "0::" <> path -> path
        _ -> nil
      end)
      |> String.trim_trailing("/")
      |> String.split("/")
      |> Enum.take(-2)

    {:ok,
     tmp: tmp,
     api: Path.join(tmp, "api.sock"),
     listen: Path.join(dir, "vsock_5100"),
     out: Path.join(tmp, "received.hex"),
     slice: slice,
     scope: scope}
  end

  defp start_fake(ctx, delay_ms, mode \\ "connect") do
    python = System.find_executable("python3")

    port =
      Port.open({:spawn_executable, python}, [
        :binary,
        args: ["-I", @fake, ctx.api, ctx.listen, ctx.out, Integer.to_string(delay_ms), mode]
      ])

    {:os_pid, pid} = Port.info(port, :os_pid)
    on_exit(fn -> System.cmd("kill", ["-9", Integer.to_string(pid)], stderr_to_stdout: true) end)
    wait_until(fn -> File.exists?(ctx.api) end)
    pid
  end

  defp arm(ctx, frame, extra \\ []) do
    EnvHandoff.arm(
      Keyword.merge(
        [
          api_socket: ctx.api,
          listen_path: ctx.listen,
          scope: ctx.scope,
          slice: ctx.slice,
          deadline_mono: System.monotonic_time(:millisecond) + 5_000,
          frame: frame,
          vmm_exe: System.find_executable("python3")
        ],
        extra
      )
    )
  end

  defp wait_until(fun, n \\ 300) do
    cond do
      fun.() -> :ok
      n == 0 -> flunk("condition never held")
      true -> Process.sleep(10) && wait_until(fun, n - 1)
    end
  end

  defp received(ctx) do
    wait_until(fn -> File.exists?(ctx.out) and File.read!(ctx.out) != "" end)
    ctx.out |> File.read!() |> Base.decode16!(case: :lower)
  end

  test "delivers the frame to the pinned peer and unlinks the listener first", ctx do
    env = %{"A" => "line1\nline2", "B" => "x=y", "EMPTY" => ""}
    {:ok, frame} = EnvFrame.encode(env)
    pid = start_fake(ctx, 50)

    assert {:ok, handle} = arm(ctx, frame)
    assert handle.pid == pid
    assert %File.Stat{mode: mode} = File.lstat!(ctx.listen)
    assert Bitwise.band(mode, 0o777) == 0o600

    assert :ok = EnvHandoff.await(handle)
    refute File.exists?(ctx.listen)
    assert {:ok, ^env} = EnvFrame.decode(received(ctx))
  end

  test "the empty map is the ten-byte frame", ctx do
    {:ok, frame} = EnvFrame.encode(%{})
    start_fake(ctx, 0)
    {:ok, handle} = arm(ctx, frame)
    assert :ok = EnvHandoff.await(handle)
    assert received(ctx) == <<0x4D, 0x4A, 0x45, 0x31, 0, 0, 0, 2, 0, 0>>
  end

  test "a foreign peer is refused without consuming the shot", ctx do
    {:ok, frame} = EnvFrame.encode(%{"K" => "v"})
    start_fake(ctx, 400)
    {:ok, handle} = arm(ctx, frame)

    # This BEAM is not the pinned VMM.
    {:ok, sock} = :gen_tcp.connect({:local, ctx.listen}, 0, [:binary, active: false], 1_000)
    assert {:error, :closed} = :gen_tcp.recv(sock, 0, 2_000)

    assert :ok = EnvHandoff.await(handle)
    assert {:ok, %{"K" => "v"}} = EnvFrame.decode(received(ctx))
  end

  test "an API peer running another executable is not pinned", ctx do
    {:ok, frame} = EnvFrame.encode(%{})
    start_fake(ctx, 0, "noconnect")

    assert {:error, {:env_handoff, :vmm_exe_mismatch}} =
             arm(ctx, frame, vmm_exe: System.find_executable("sh"))

    refute File.exists?(ctx.listen)
  end

  test "an API peer outside the expected scope is not pinned", ctx do
    {:ok, frame} = EnvFrame.encode(%{})
    start_fake(ctx, 0, "noconnect")

    assert {:error, {:env_handoff, :vmm_scope_mismatch}} =
             arm(ctx, frame, scope: "mjolnir-other.scope")

    refute File.exists?(ctx.listen)
  end

  test "a listener directory that is not private is refused", ctx do
    {:ok, frame} = EnvFrame.encode(%{})
    start_fake(ctx, 0, "noconnect")
    File.chmod!(Path.dirname(ctx.listen), 0o755)
    assert {:error, {:env_handoff, :listen_dir_not_private}} = arm(ctx, frame)
  end

  test "cancel discards the pending delivery and unlinks the listener", ctx do
    {:ok, frame} = EnvFrame.encode(%{"K" => "v"})
    start_fake(ctx, 0, "noconnect")
    {:ok, handle} = arm(ctx, frame)
    assert File.exists?(ctx.listen)
    :ok = EnvHandoff.cancel(handle)
    wait_until(fn -> not File.exists?(ctx.listen) end)
  end

  test "the VMM exiting ends the handoff", ctx do
    {:ok, frame} = EnvFrame.encode(%{"K" => "v"})
    start_fake(ctx, 100, "exit")
    {:ok, handle} = arm(ctx, frame)
    assert {:error, {:env_handoff, :vmm_exit}} = EnvHandoff.await(handle)
    refute File.exists?(ctx.listen)
  end

  test "the deadline ends the handoff", ctx do
    {:ok, frame} = EnvFrame.encode(%{"K" => "v"})
    start_fake(ctx, 0, "noconnect")

    {:ok, handle} =
      arm(ctx, frame, deadline_mono: System.monotonic_time(:millisecond) + 400)

    assert {:error, {:env_handoff, :timeout}} = EnvHandoff.await(handle)
    refute File.exists?(ctx.listen)
  end

  test "argv carries no values", ctx do
    {:ok, frame} = EnvFrame.encode(%{"SECRET" => "hunter2-value"})
    start_fake(ctx, 0, "noconnect")
    {:ok, handle} = arm(ctx, frame)
    {:os_pid, pid} = Port.info(handle.port, :os_pid)
    cmdline = File.read!("/proc/#{pid}/cmdline")
    refute cmdline =~ "hunter2"
    EnvHandoff.cancel(handle)
  end
end
