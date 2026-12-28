defmodule Mjolnir.Gateway.ConfigBinaryTest do
  use ExUnit.Case, async: false

  @moduletag :gateway_binary

  @bin Path.expand("native/target/debug/mjolnir-gateway")

  setup do
    dir = Path.join(System.tmp_dir!(), "mj-gw-bin-#{System.unique_integer([:positive])}")
    File.mkdir_p!(Path.join(dir, "gateway.d"))
    on_exit(fn -> File.rm_rf(dir) end)
    {:ok, dir: dir}
  end

  test "the real binary reports apexes, a unix collision, a missing file, and classify", %{
    dir: dir
  } do
    base = Path.join(dir, "gateway.toml")

    File.write!(base, """
    listen = "127.0.0.1:8080"

    [[domain]]
    suffix = "example.com"
    fallthrough = "parked"

    [[route]]
    apex = "example.com"
    subdomain = "app"
    backend = "10.1.2.3:3000"
    """)

    opts = [routes_enabled: true, bin: @bin, config: base]

    assert {:ok, %{"digest" => digest, "apexes" => apexes}} =
             Mjolnir.Gateway.Config.check(opts)

    assert digest =~ ~r/^[0-9a-f]{64}$/
    assert Enum.any?(apexes, &(&1["suffix"] == "example.com"))
    assert {:ok, :local} = Mjolnir.Gateway.Config.classify_host("app.example.com", opts)

    unix = Path.join(dir, "unix.toml")

    File.write!(unix, """
    listen = "127.0.0.1:8080"

    [[domain]]
    suffix = "example.com"
    fallthrough = "parked"

    [[route]]
    apex = "example.com"
    subdomain = "app"
    backend = "unix:/tmp/mj-gw-sock"
    require_tls = true
    """)

    File.mkdir_p!(Path.join(Path.dirname(unix), "gateway.d"))
    candidate = Path.join(dir, "apps.toml.candidate")

    File.write!(candidate, """
    [[route]]
    apex = "example.com"
    subdomain = "app"
    backend = "10.1.2.3:3000"
    """)

    assert {:error, :gateway_config_unreadable} =
             Mjolnir.Gateway.Config.check(
               routes_enabled: true,
               bin: @bin,
               config: unix,
               replace: {"apps.toml", candidate}
             )

    assert {:error, :gateway_config_unreadable} =
             Mjolnir.Gateway.Config.check(
               routes_enabled: true,
               bin: @bin,
               config: Path.join(dir, "missing.toml")
             )

    assert {:ok, :reject} =
             Mjolnir.Gateway.Config.classify_host("app.example.com",
               routes_enabled: true,
               bin: @bin,
               config: Path.join(dir, "missing.toml")
             )
  end
end
