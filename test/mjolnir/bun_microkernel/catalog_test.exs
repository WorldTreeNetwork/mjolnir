defmodule Mjolnir.BunMicrokernel.CatalogTest do
  use ExUnit.Case, async: true

  alias Mjolnir.BunMicrokernel.Catalog

  setup do
    root = Path.join(System.tmp_dir!(), "mj-bmk-cat-#{System.unique_integer([:positive])}")
    base = Path.join(root, "@base")
    File.mkdir_p!(base)
    on_exit(fn -> File.rm_rf!(root) end)
    {:ok, root: root, base: base}
  end

  def make_pin(base, name, version, built_at) do
    File.mkdir_p!(Path.join([base, name, "app"]))

    File.write!(
      Path.join(base, name <> ".guest.json"),
      Jason.encode!(%{
        "format" => 1,
        "kind" => "bun-microkernel",
        "pin" => name,
        "bun_version" => version,
        "cmdline" => "console=ttyS0 init=/init",
        "built_at" => built_at
      })
    )
  end

  def point_alias(base, pin) do
    File.rm(Path.join(base, "bun-microkernel"))
    File.rm(Path.join(base, "bun-microkernel.guest.json"))
    File.ln_s!(pin, Path.join(base, "bun-microkernel"))
    File.ln_s!(pin <> ".guest.json", Path.join(base, "bun-microkernel.guest.json"))
  end

  defp catalog(base) do
    make_pin(base, "bun-microkernel-1.4.5-20261205", "1.4.5", "2026-12-05T10:00:00Z")
    make_pin(base, "bun-microkernel-1.4.5-20261208", "1.4.5", "2026-12-08T10:00:00Z")
    make_pin(base, "bun-microkernel-1.3.9-20261208", "1.3.9", "2026-12-08T09:00:00Z")
    point_alias(base, "bun-microkernel-1.4.5-20261205")
    File.mkdir_p!(Path.join(base, "ubuntu-24.04"))
  end

  describe "kind/2" do
    test "guest.json kind, else linux when the subvolume exists", %{root: root, base: base} do
      catalog(base)
      assert {:ok, :bun_microkernel} = Catalog.kind("bun-microkernel", root)
      assert {:ok, :bun_microkernel} = Catalog.kind("bun-microkernel-1.4.5-20261208", root)
      assert {:ok, :linux} = Catalog.kind("ubuntu-24.04", root)
      assert {:error, {:base_not_in_catalog, "nope"}} = Catalog.kind("nope", root)
      assert {:error, {:base_not_in_catalog, "../x"}} = Catalog.kind("../x", root)
    end

    test "a corrupt guest.json is an error, not linux", %{root: root, base: base} do
      File.mkdir_p!(Path.join(base, "odd"))
      File.write!(Path.join(base, "odd.guest.json"), "{")
      assert {:error, {:invalid_guest_json, "odd", :invalid_json}} = Catalog.kind("odd", root)
    end
  end

  describe "resolve/3" do
    test "alias without runtime is the alias's pin", %{root: root, base: base} do
      catalog(base)
      assert {:ok, pin} = Catalog.resolve("bun-microkernel", nil, root)
      assert pin.alias == "bun-microkernel"
      assert pin.pin == "bun-microkernel-1.4.5-20261205"
      assert pin.bun_version == "1.4.5"
      assert pin.cmdline == "console=ttyS0 init=/init"
      assert pin.tree == Path.join(base, "bun-microkernel-1.4.5-20261205")
      assert pin.guest["kind"] == "bun-microkernel"
    end

    test "alias with runtime is the newest pin of that exact version", %{root: root, base: base} do
      catalog(base)
      assert {:ok, pin} = Catalog.resolve("bun-microkernel", "bun@1.4.5", root)
      assert pin.pin == "bun-microkernel-1.4.5-20261208"
      assert pin.alias == "bun-microkernel"

      assert {:ok, %{pin: "bun-microkernel-1.3.9-20261208"}} =
               Catalog.resolve("bun-microkernel", "bun@1.3.9", root)
    end

    test "an unavailable version lists the host's versions", %{root: root, base: base} do
      catalog(base)

      assert {:error, {:bun_version_unavailable, "1.5.0", ["1.3.9", "1.4.5"]}} =
               Catalog.resolve("bun-microkernel", "bun@1.5.0", root)
    end

    test "an explicit pin is used as is, and must match runtime", %{root: root, base: base} do
      catalog(base)

      assert {:ok, %{pin: "bun-microkernel-1.3.9-20261208", alias: nil}} =
               Catalog.resolve("bun-microkernel-1.3.9-20261208", nil, root)

      assert {:ok, _} = Catalog.resolve("bun-microkernel-1.3.9-20261208", "bun@1.3.9", root)

      assert {:error, {:runtime_pin_mismatch, "1.4.5", "1.3.9"}} =
               Catalog.resolve("bun-microkernel-1.3.9-20261208", "bun@1.4.5", root)
    end

    test "latest and ranges are refused", %{root: root, base: base} do
      catalog(base)

      for runtime <- ["bun@latest", "bun@^1.4.5", "bun@1.4", "bun@~1.4.5", "node@20.0.0", "bun"] do
        assert {:error, {:runtime_not_exact, ^runtime}} =
                 Catalog.resolve("bun-microkernel", runtime, root)
      end
    end

    test "base not in catalog, and a linux base", %{root: root, base: base} do
      catalog(base)
      assert {:error, {:base_not_in_catalog, "missing"}} = Catalog.resolve("missing", nil, root)

      assert {:error, {:guest_kind_mismatch, "ubuntu-24.04", :linux}} =
               Catalog.resolve("ubuntu-24.04", nil, root)
    end
  end

  test "pins/1 lists complete pins newest first", %{root: root, base: base} do
    catalog(base)
    # A pin with no subvolume (incomplete build) is not listed.
    File.write!(
      Path.join(base, "bun-microkernel-9.9.9-20991231.guest.json"),
      Jason.encode!(%{"kind" => "bun-microkernel", "bun_version" => "9.9.9", "cmdline" => "x"})
    )

    assert Enum.map(Catalog.pins(root), & &1.pin) == [
             "bun-microkernel-1.4.5-20261208",
             "bun-microkernel-1.3.9-20261208",
             "bun-microkernel-1.4.5-20261205"
           ]
  end

  test "alias_target/2", %{root: root, base: base} do
    catalog(base)
    assert Catalog.alias_target("bun-microkernel", root) == "bun-microkernel-1.4.5-20261205"
    assert Catalog.alias_target("ubuntu-24.04", root) == nil
  end

  describe "parse_command/1" do
    test "accepts bun <file> and bun run <file>" do
      assert {:ok, "dist/server.js"} = Catalog.parse_command("bun dist/server.js")
      assert {:ok, "dist/server.js"} = Catalog.parse_command("bun run dist/server.js")
      assert {:ok, "server.js"} = Catalog.parse_command("  bun   ./server.js ")
    end

    test "refuses anything else" do
      for cmd <- [
            "node server.js",
            "bun",
            "bun run",
            "bun install && bun server.js",
            "bun server.js --port 3000",
            "bun -e 'x'",
            "bun /abs/server.js",
            "bun ../server.js",
            "sh -c 'bun server.js'",
            ""
          ] do
        assert {:error, {:command_not_bun, ^cmd}} = Catalog.parse_command(cmd)
      end

      assert {:error, {:command_not_bun, nil}} = Catalog.parse_command(nil)
    end
  end

  test "validate_rel/1" do
    assert :ok = Catalog.validate_rel("dist/server.js")
    assert :ok = Catalog.validate_rel("public/**")

    for bad <- ["", "/etc/passwd", "../x", "a/../../b", "a/..", "a\0b", nil] do
      assert {:error, {:path_not_relative, ^bad}} = Catalog.validate_rel(bad)
    end
  end
end
