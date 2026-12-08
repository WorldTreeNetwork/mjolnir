defmodule Mjolnir.Deploy.ManifestGuestTest do
  use ExUnit.Case, async: true

  alias Mjolnir.Deploy.Manifest
  alias Mjolnir.Test.DeployGuestFixture, as: Fixture

  @top """
  name = "deploy-hello"
  runtime = "bun@1.4.5"
  steps = ["bun install --frozen-lockfile", "bun build src/server.ts --target=bun --outfile=dist/server.js"]
  start_command = "bun dist/server.js"
  port = 3000
  memory_mb = 256
  """

  setup do
    dir = Path.join(System.tmp_dir!(), "mj-manifest-guest-#{System.unique_integer([:positive])}")
    File.mkdir_p!(dir)
    root = Fixture.build!()
    Fixture.use_root(root)

    on_exit(fn ->
      File.rm_rf!(dir)
      File.rm_rf!(root)
    end)

    {:ok, dir: dir}
  end

  defp write(dir, toml), do: File.write!(Path.join(dir, "mjolnir.toml"), toml)

  describe "[guest]" do
    test "the reference manifest parses base, files and memory", %{dir: dir} do
      write(dir, @top <> ~s([guest]\nbase = "bun-microkernel"\nfiles = ["public/**"]\n))

      assert {:ok, plan} = Manifest.load(dir)
      assert plan.guest == %{base: "bun-microkernel", files: ["public/**"]}
      assert plan.memory_mb == 256
      assert plan.runtime == "bun@1.4.5"
      assert plan.start_command == "bun dist/server.js"
      # base_image keeps meaning the build VM's base
      assert plan.base_image == nil
    end

    test "no table leaves guest and memory_mb nil, as before", %{dir: dir} do
      write(dir, @top)
      assert {:ok, plan} = Manifest.load(dir)
      assert plan.guest == nil
      assert plan.memory_mb == nil
    end

    test "files defaults to empty and unknown keys are ignored", %{dir: dir} do
      write(dir, @top <> ~s([guest]\nbase = "bun-microkernel"\nfuture_key = 1\n))
      assert {:ok, %{guest: %{base: "bun-microkernel", files: []}}} = Manifest.load(dir)
    end

    test "a pin is accepted as the base", %{dir: dir} do
      write(dir, @top <> ~s([guest]\nbase = "bun-microkernel-1.4.5-20261205"\n))
      assert {:ok, %{guest: %{base: "bun-microkernel-1.4.5-20261205"}}} = Manifest.load(dir)
    end

    test "a present table needs a nonblank string base", %{dir: dir} do
      for body <- [~s(files = ["a"]\n), ~s(base = ""\n), ~s(base = "  "\n), "base = 3\n"] do
        write(dir, @top <> "[guest]\n" <> body)
        assert {:error, {:invalid_manifest, msg}} = Manifest.load(dir)
        assert msg =~ "[guest] base"
      end
    end

    test "guest must be a table", %{dir: dir} do
      write(dir, ~s(guest = "bun-microkernel"\n) <> @top)
      assert {:error, {:invalid_manifest, "[guest] must be a table" <> _}} = Manifest.load(dir)
    end

    test "absolute and parent-traversal file patterns are refused", %{dir: dir} do
      for bad <- ["/etc/**", "../secrets/*", "public/../../x", ""] do
        write(dir, @top <> ~s([guest]\nbase = "bun-microkernel"\nfiles = [#{inspect(bad)}]\n))
        assert {:error, {:invalid_manifest, msg}} = Manifest.load(dir)
        assert msg =~ "[guest] files"
      end
    end

    test "files must be strings", %{dir: dir} do
      write(dir, @top <> ~s([guest]\nbase = "bun-microkernel"\nfiles = "public/**"\n))
      assert {:error, {:invalid_manifest, _}} = Manifest.load(dir)
      write(dir, @top <> ~s([guest]\nbase = "bun-microkernel"\nfiles = [1]\n))
      assert {:error, {:invalid_manifest, _}} = Manifest.load(dir)
    end
  end

  describe "[targets.<name>] with a bun-microkernel base" do
    defp target(dir, body) do
      write(dir, "[targets.edge]\n" <> body)
      Manifest.load_target(dir, "edge", catalog: Fixture.Catalog)
    end

    test "reads base, runtime, files, command, port; memory defaults to 128", %{dir: dir} do
      assert {:ok, t} =
               target(dir, """
               base = "bun-microkernel"
               runtime = "bun@1.4.5"
               command = "bun dist/server.js"
               files = ["public/**"]
               port = 3000

               [targets.edge.env]
               GREETING = "hi"
               """)

      assert t.kind == :bun_microkernel
      assert t.runtime == "bun@1.4.5"
      assert t.files == ["public/**"]
      assert t.memory_mb == 128
      assert t.port == 3000
      assert t.env == %{"GREETING" => "hi"}
    end

    test "memory floor is 64", %{dir: dir} do
      base = ~s(base = "bun-microkernel"\ncommand = "bun a.js"\n)
      assert {:ok, %{memory_mb: 64}} = target(dir, base <> "memory_mb = 64\n")
      assert {:error, {:invalid_manifest, msg}} = target(dir, base <> "memory_mb = 32\n")
      assert msg =~ "64-32768"
    end

    test "a command that is not Bun is refused, naming it", %{dir: dir} do
      assert {:error, {:invalid_manifest, msg}} =
               target(dir, ~s(base = "bun-microkernel"\ncommand = "node a.js"\n))

      assert msg =~ "node a.js"
    end

    test "bun@latest is refused", %{dir: dir} do
      assert {:error, {:invalid_manifest, msg}} =
               target(
                 dir,
                 ~s(base = "bun-microkernel"\ncommand = "bun a.js"\nruntime = "bun@latest"\n)
               )

      assert msg =~ "bun@latest"
    end

    test "absolute files are refused", %{dir: dir} do
      assert {:error, {:invalid_manifest, msg}} =
               target(
                 dir,
                 ~s(base = "bun-microkernel"\ncommand = "bun a.js"\nfiles = ["/etc/*"]\n)
               )

      assert msg =~ "files"
    end

    test "a Linux target is unchanged: default 2048, floor 128, any command", %{dir: dir} do
      assert {:ok, t} = target(dir, ~s(base = "ubuntu-24.04"\ncommand = "node a.js"\n))
      assert t.kind == :linux
      assert t.memory_mb == 2048

      assert {:error, {:invalid_manifest, _}} =
               target(dir, ~s(base = "ubuntu-24.04"\ncommand = "node a.js"\nmemory_mb = 64\n))
    end

    test "a snapshot target is Linux even when base is bun-microkernel", %{dir: dir} do
      assert {:ok, %{kind: :linux}} =
               target(
                 dir,
                 ~s(snapshot = "s"\nbase = "bun-microkernel"\ncommand = "node a.js"\n)
               )
    end
  end
end
