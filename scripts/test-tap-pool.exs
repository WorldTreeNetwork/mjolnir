# Run with the project toolchain: sudo unshare -n mix run --no-start scripts/test-tap-pool.exs
# Uses real TAP devices only in a disposable network namespace.
if File.read_link!("/proc/self/ns/net") == File.read_link!("/proc/1/ns/net"),
  do: raise("run inside unshare -n")

ExUnit.start()

defmodule TapPoolIntegrationTest do
  use ExUnit.Case
  alias Mjolnir.Network
  alias Mjolnir.Network.TapPool

  defp ip(args) do
    {output, 0} = System.cmd("ip", args, stderr_to_stdout: true)
    output
  end

  defp index(name) do
    [%{"ifindex" => index}] = Jason.decode!(ip(["-j", "link", "show", "dev", name]))
    index
  end

  defp check_route(net) do
    assert ip(["route", "show", "dev", net.tap_name]) =~ net.guest_ip
    assert File.read!("/proc/sys/net/ipv4/conf/#{net.tap_name}/proxy_arp") == "1\n"
  end

  setup do
    Application.put_env(:mjolnir, :tap_prefix, "bench-")
    Application.put_env(:mjolnir, :tap_pool_size, 2)
    :ok
  end

  test "exclusive checkout, refill, cold fallback, collision and controller restart" do
    pid = start_supervised!(TapPool)
    :sys.get_state(pid)
    slots = ["bench-~0", "bench-~1"]
    original = Enum.map(slots, &index/1)
    for slot <- slots, do: assert(ip(["route", "show", "dev", slot]) == "")
    # Freeze only the producer. Checkouts and cold fallback must still finish.
    :sys.suspend(pid)

    nets =
      1..8
      |> Task.async_stream(fn i -> Network.create_tap("vm#{i}") end, max_concurrency: 8)
      |> Enum.map(fn {:ok, {:ok, net}} -> net end)

    indices = Enum.map(nets, &index(&1.tap_name))
    assert length(Enum.uniq(indices)) == 8
    assert original -- indices == []
    Enum.each(nets, &check_route/1)
    :sys.resume(pid)
    :sys.get_state(pid)
    assert Enum.all?(slots, &(index(&1) not in indices))
    assert {:error, _} = Network.create_tap("vm1")
    Enum.each(nets, &check_route/1)

    ip(["link", "set", "lo", "up"])
    ip(["route", "add", Network.allocate_ip("blocked") <> "/32", "dev", "lo"])
    assert {:error, _} = Network.create_tap("blocked")
    refute File.dir?("/proc/sys/net/ipv4/conf/bench-blocked")
    assert ip(["route", "show", "dev", "lo"]) =~ Network.allocate_ip("blocked")

    stop_supervised!(TapPool)
    Application.put_env(:mjolnir, :tap_pool_size, 0)
    pid = start_supervised!(TapPool)
    :sys.get_state(pid)
    for slot <- slots, do: refute(File.dir?("/proc/sys/net/ipv4/conf/#{slot}"))
    Enum.each(nets, &check_route/1)
    {:ok, cold} = Network.create_tap("after")
    Enum.each([cold | nets], fn net -> Network.delete_tap(net.tap_name, net.guest_ip) end)
  end
end
