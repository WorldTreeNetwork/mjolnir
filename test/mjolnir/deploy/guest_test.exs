defmodule Mjolnir.Deploy.GuestTest do
  use ExUnit.Case, async: true

  alias Mjolnir.Deploy.Guest
  alias Mjolnir.Test.DeployGuestFixture, as: Fixture

  setup do
    root = Fixture.build!()
    Fixture.use_root(root)
    on_exit(fn -> File.rm_rf!(root) end)
    :ok
  end

  defp plan(overrides) do
    Map.merge(
      %{
        runtime: "",
        start_command: "bun dist/server.js",
        port: 3000,
        guest: %{base: "bun-microkernel", files: ["public/**"]},
        memory_mb: nil
      },
      Map.new(overrides)
    )
  end

  defp resolve(overrides), do: Guest.resolve(plan(overrides), catalog: Fixture.Catalog)

  test "no guest table is a Linux service and never asks the catalog" do
    assert {:ok, nil} = Guest.resolve(%{start_command: "node x.js", guest: nil}, catalog: :nope)
    assert {:ok, nil} = Guest.resolve(%{start_command: "node x.js"}, catalog: :nope)
  end

  test "a Linux base in [guest] stays a Linux service" do
    assert {:ok, nil} = resolve(guest: %{base: "ubuntu-24.04", files: []})
  end

  test "no runtime uses the alias's current pin" do
    assert {:ok, guest} = resolve([])
    assert guest.kind == :bun_microkernel
    assert guest.base == "bun-microkernel"
    assert guest.pin.pin == "bun-microkernel-1.5.0-20261206"
    assert guest.pin.cmdline == Fixture.cmdline()
    assert guest.entry == "dist/server.js"
    assert guest.files == ["public/**"]
  end

  test "bun run <file> and ./ entries are accepted" do
    assert {:ok, %{entry: "dist/server.js"}} = resolve(start_command: "bun run ./dist/server.js")
  end

  test "runtime picks the newest pin with that exact Bun" do
    assert {:ok, guest} = resolve(runtime: "bun@1.4.5")
    assert guest.pin.pin == "bun-microkernel-1.4.5-20261207"
    assert guest.pin.bun_version == "1.4.5"
  end

  test "a named pin is used exactly" do
    assert {:ok, guest} =
             resolve(guest: %{base: "bun-microkernel-1.4.5-20261205", files: []})

    assert guest.pin.pin == "bun-microkernel-1.4.5-20261205"
  end

  test "base not in the catalog is refused, naming it" do
    assert {:error, {:base_not_in_catalog, "bun-microkernel-9"} = reason} =
             resolve(guest: %{base: "bun-microkernel-9", files: []})

    assert [line] = Guest.describe(reason)
    assert line =~ ~s(base "bun-microkernel-9" is not in this host's catalog)
  end

  test "a command that is not Bun is refused, naming it" do
    assert {:error, {:command_not_bun, "node dist/server.js"} = reason} =
             resolve(start_command: "node dist/server.js")

    assert hd(Guest.describe(reason)) =~ "node dist/server.js"

    for cmd <- ["bun dist/a.js --x", "sh -c 'bun a.js'", "bun", "bun run", "bun /etc/x.js"] do
      assert {:error, {:command_not_bun, ^cmd}} = resolve(start_command: cmd)
    end
  end

  test "an entry that climbs out of /app is refused" do
    assert {:error, {:command_not_bun, _}} = resolve(start_command: "bun ../x.js")
  end

  test "file patterns are checked again before the catalog resolves" do
    assert {:error, {:path_not_relative, "/etc/**"}} =
             resolve(guest: %{base: "bun-microkernel", files: ["/etc/**"]})

    assert {:error, {:path_not_relative, "a/../../b"}} =
             resolve(guest: %{base: "bun-microkernel", files: ["a/../../b"]})
  end

  test "a Bun version with no pin lists the host's versions" do
    assert {:error, {:bun_version_unavailable, "1.3.0", ["1.4.5", "1.5.0"]} = reason} =
             resolve(runtime: "bun@1.3.0")

    [line] = Guest.describe(reason)
    assert line =~ "1.3.0"
    assert line =~ "1.4.5, 1.5.0"
  end

  test "an explicit pin whose Bun differs from runtime names both" do
    assert {:error, {:runtime_pin_mismatch, "1.5.0", "1.4.5"} = reason} =
             resolve(
               runtime: "bun@1.5.0",
               guest: %{base: "bun-microkernel-1.4.5-20261205", files: []}
             )

    [line] = Guest.describe(reason)
    assert line =~ "1.5.0" and line =~ "1.4.5"
  end

  test "bun@latest, ranges and partial versions are refused" do
    for runtime <- ["bun@latest", "bun@^1.4.5", "bun@1.4", "bun@>=1.4.5", "bun@1.4.x"] do
      assert {:error, {:runtime_not_exact, ^runtime}} = resolve(runtime: runtime)
    end

    assert {:error, {:runtime_not_bun, "node@20"}} = resolve(runtime: "node@20")
  end

  test "memory below the floor is refused; the default is 128" do
    assert {:error, {:memory_below_floor, 32}} = resolve(memory_mb: 32)
    assert {:ok, %{memory_mb: 64}} = resolve(memory_mb: 64)

    assert Guest.service_memory(nil, nil) == {:ok, 128}
    assert Guest.service_memory(nil, 96) == {:ok, 96}
    assert Guest.service_memory(512, 96) == {:ok, 512}
    assert Guest.service_memory(nil, 63) == {:error, {:memory_below_floor, 63}}
  end
end
