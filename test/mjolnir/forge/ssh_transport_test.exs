defmodule Mjolnir.Forge.SSHTransportTest do
  use ExUnit.Case, async: false

  alias Mjolnir.Forge.{Host, Resource, Supervisor}
  alias Mjolnir.Forge.Resource.File, as: FileResource
  alias Mjolnir.Forge.Transport.SSH

  setup do
    prev_runner = Application.get_env(:mjolnir, :forge_ssh_runner)
    prev_backoff = Application.get_env(:mjolnir, :forge_ssh_backoff_ms)
    prev_decl = Application.get_env(:mjolnir, :forge_declarations_path)

    {:ok, calls} = Agent.start_link(fn -> [] end)
    {:ok, reply} = Agent.start_link(fn -> {"hello\n", 0} end)

    Application.put_env(:mjolnir, :forge_ssh_runner, fn argv ->
      Agent.update(calls, &[argv | &1])
      Agent.get(reply, & &1)
    end)

    Application.put_env(:mjolnir, :forge_ssh_backoff_ms, 60_000)

    decl = Path.join(System.tmp_dir!(), "forge-ssh-decl-#{System.unique_integer([:positive])}")
    File.mkdir_p!(decl)

    File.write!(Path.join(decl, "laptop.exs"), """
    defmodule Forge.Declarations.SSHLaptop do
      use Mjolnir.Forge.Declaration, host: "duke@laptop"

      file "/etc/motd" do
        source "hello\\n"
      end
    end
    """)

    Application.put_env(:mjolnir, :forge_declarations_path, decl)
    :ok = Mjolnir.Forge.Declarations.reload()

    on_exit(fn ->
      restore(:forge_ssh_runner, prev_runner)
      restore(:forge_ssh_backoff_ms, prev_backoff)
      restore(:forge_declarations_path, prev_decl)
      _ = Mjolnir.Forge.Declarations.reload()
      _ = File.rm_rf(decl)
      state = Application.get_env(:mjolnir, :forge_state_dir)

      if is_binary(state) do
        for name <- File.ls!(state), String.starts_with?(name, "duke_40") do
          File.rm_rf!(Path.join(state, name))
        end
      end
    end)

    %{calls: calls, reply: reply}
  end

  defp restore(key, nil), do: Application.delete_env(:mjolnir, key)
  defp restore(key, value), do: Application.put_env(:mjolnir, key, value)

  test "observe reads a file over one ControlMaster" do
    assert {:present, %{source: "hello\n"}} =
             Resource.observe(FileResource, :ssh, "duke@laptop", "/etc/motd")
  end

  test "a refused remote command is an error, a missing file is :missing", %{reply: reply} do
    Agent.update(reply, fn _ -> {"Permission denied", 1} end)
    assert {:error, {:ssh_refused, 1}} = SSH.read_file("duke@laptop", "/etc/shadow")

    Agent.update(reply, fn _ -> {"cat: /nope: No such file or directory", 1} end)
    assert :missing = SSH.read_file("duke@laptop", "/nope")
  end

  test "apply over SSH stays the stub", %{reply: reply} do
    Agent.update(reply, fn _ -> {"hello\n", 0} end)
    host = "duke@laptop"
    assert {:ok, _} = Supervisor.start_host(host: host, transport: :ssh, auto_apply: false)
    _ = Host.plan(host)

    assert Host.apply(host, :all_safe) == [
             {{FileResource, "/etc/motd"}, {:error, :ssh_transport_not_implemented_yet}}
           ]
  end

  test "a dropped connection backs off inside the host and leaves the supervisor up", %{
    calls: calls,
    reply: reply
  } do
    Agent.update(reply, fn _ -> {"Connection reset", 255} end)
    host = "duke@laptop-down"

    File.write!(
      Path.join(Application.get_env(:mjolnir, :forge_declarations_path), "down.exs"),
      """
      defmodule Forge.Declarations.SSHLaptopDown do
        use Mjolnir.Forge.Declaration, host: "duke@laptop-down"

        file "/etc/motd" do
          source "other\\n"
        end
      end
      """
    )

    :ok = Mjolnir.Forge.Declarations.reload()

    assert Mjolnir.Forge.Declarations.for_host(host) != []

    assert {:ok, _pid} = Supervisor.start_host(host: host, transport: :ssh, auto_apply: false)

    assert is_list(Host.plan(host))
    assert Process.alive?(Process.whereis(Mjolnir.Forge.Supervisor))

    before = Agent.get(calls, &length/1)
    assert [] = Host.plan(host)
    assert Agent.get(calls, &length/1) == before

    argv = Agent.get(calls, fn list -> Enum.find(list, &(host in &1)) end)
    assert Enum.any?(argv, &(&1 == "ControlMaster=auto"))
    assert Enum.any?(argv, &String.starts_with?(&1, "ControlPath="))
  end
end
