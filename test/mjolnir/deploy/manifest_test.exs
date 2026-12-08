defmodule Mjolnir.Deploy.ManifestTest do
  use ExUnit.Case, async: true

  alias Mjolnir.Deploy.{BuildPlan, Detector, Manifest}

  setup do
    dir = Path.join(System.tmp_dir!(), "mjolnir_manifest_#{System.unique_integer([:positive])}")
    File.mkdir_p!(dir)
    on_exit(fn -> File.rm_rf!(dir) end)
    {:ok, dir: dir}
  end

  defp write_manifest(dir, contents) do
    File.write!(Path.join(dir, "mjolnir.toml"), contents)
    dir
  end

  defp scaffold_sveltekit(dir) do
    File.write!(Path.join(dir, "package.json"), "{}")
    File.write!(Path.join(dir, "svelte.config.js"), "export default {};")
    dir
  end

  # ---------------------------------------------------------------------------
  # Absence
  # ---------------------------------------------------------------------------

  describe "no manifest" do
    test "load/1 returns :none so the caller can fall back to inference", %{dir: dir} do
      assert Manifest.load(dir) == :none
      refute Manifest.present?(dir)
    end
  end

  # ---------------------------------------------------------------------------
  # The motivating case: a stack the detector knows nothing about
  # ---------------------------------------------------------------------------

  describe "a Rust app with no Node markers at all" do
    setup %{dir: dir} do
      write_manifest(dir, """
      runtime = "rust@1.83"
      steps = ["cargo build --release"]
      start_command = "./target/release/myapp"
      port = 8080
      """)

      :ok
    end

    test "produces a usable BuildPlan", %{dir: dir} do
      assert {:ok, %BuildPlan{} = plan} = Manifest.load(dir)
      assert plan.runtime == "rust@1.83"
      assert plan.start_command == "./target/release/myapp"
      assert plan.port == 8080
    end

    test "Detector.detect/1 honours it despite the absence of package.json", %{dir: dir} do
      refute File.exists?(Path.join(dir, "package.json"))
      assert {:ok, %BuildPlan{start_command: "./target/release/myapp"}} = Detector.detect(dir)
    end

    test "package_manager is nil — nothing Node to infer", %{dir: dir} do
      assert {:ok, %BuildPlan{package_manager: nil}} = Manifest.load(dir)
    end

    test "omitted base_image is nil so Orchestrator keeps deploy-node-bun", %{dir: dir} do
      assert {:ok, %BuildPlan{base_image: nil}} = Manifest.load(dir)
    end

    test "the declared runtime gets a mise install prepended", %{dir: dir} do
      # Without this the toolchain is declared but never installed, and the
      # build silently runs against whatever the base image ships.
      assert {:ok, %BuildPlan{steps: [step, "cargo build --release"]}} = Manifest.load(dir)
      assert step == Manifest.runtime_step("rust@1.83")
      assert step =~ "mise use -g --yes rust@1.83"
      assert step =~ "/usr/local/bin/"
    end

    test "a runtime that is not tool@version keeps a plain mise install" do
      assert Manifest.runtime_step("rust@1.83; rm -rf /") == "mise install"
      assert Manifest.runtime_step("latest") == "mise install"
    end
  end

  # ---------------------------------------------------------------------------
  # Precedence
  # ---------------------------------------------------------------------------

  describe "manifest alongside a detectable framework" do
    test "the manifest wins outright — explicit beats inferred", %{dir: dir} do
      dir
      |> scaffold_sveltekit()
      |> write_manifest("""
      start_command = "bin/custom-server"
      port = 9999
      """)

      assert {:ok, plan} = Detector.detect(dir)
      assert plan.start_command == "bin/custom-server"
      assert plan.port == 9999
      # Not the SvelteKit defaults.
      refute plan.start_command == "node build/index.js"
      assert plan.package_manager == nil
    end
  end

  describe "no manifest, detectable framework" do
    test "inference still runs unchanged", %{dir: dir} do
      scaffold_sveltekit(dir)
      assert {:ok, plan} = Detector.detect(dir)
      assert plan.start_command == "node build/index.js"
      assert plan.package_manager == :npm
    end
  end

  # ---------------------------------------------------------------------------
  # A broken manifest must fail loudly, never degrade to inference
  # ---------------------------------------------------------------------------

  describe "malformed manifest" do
    test "invalid TOML is an error, not a fallback", %{dir: dir} do
      dir
      |> scaffold_sveltekit()
      |> write_manifest("this is not = = toml")

      assert {:error, {:invalid_manifest, msg}} = Detector.detect(dir)
      assert msg =~ "not valid TOML"
    end

    test "a valid SvelteKit app does NOT rescue a broken manifest", %{dir: dir} do
      # The whole point: silently deploying the inferred app would run something
      # other than what the author described.
      dir
      |> scaffold_sveltekit()
      |> write_manifest("port = 3000")

      assert {:error, {:invalid_manifest, _}} = Detector.detect(dir)
    end
  end

  describe "validation" do
    test "start_command is required", %{dir: dir} do
      write_manifest(dir, "port = 8080")
      assert {:error, {:invalid_manifest, msg}} = Manifest.load(dir)
      assert msg =~ "start_command is required"
    end

    test "port is required", %{dir: dir} do
      write_manifest(dir, ~s(start_command = "./run"))
      assert {:error, {:invalid_manifest, msg}} = Manifest.load(dir)
      assert msg =~ "port is required"
    end

    test "port must be an integer in range", %{dir: dir} do
      write_manifest(dir, ~s(start_command = "./run"\nport = 70000))
      assert {:error, {:invalid_manifest, msg}} = Manifest.load(dir)
      assert msg =~ "port must be an integer"
    end

    test "a string port is rejected rather than coerced", %{dir: dir} do
      write_manifest(dir, ~s(start_command = "./run"\nport = "8080"))
      assert {:error, {:invalid_manifest, msg}} = Manifest.load(dir)
      assert msg =~ "port must be an integer"
    end

    test "blank start_command is rejected", %{dir: dir} do
      write_manifest(dir, ~s(start_command = "   "\nport = 8080))
      assert {:error, {:invalid_manifest, msg}} = Manifest.load(dir)
      assert msg =~ "must not be blank"
    end

    test "steps must contain strings or step tables", %{dir: dir} do
      write_manifest(dir, ~s(start_command = "./run"\nport = 8080\nsteps = [1, 2]))
      assert {:error, {:invalid_manifest, msg}} = Manifest.load(dir)
      assert msg =~ "step 1"
      assert msg =~ "string or a {run, inputs} table"
    end

    test "accepts and normalizes a {run, inputs} step", %{dir: dir} do
      write_manifest(dir, """
      start_command = "./run"
      port = 8080
      steps = [
        { run = "apt-get install -y git", inputs = [] },
        { run = "cd web && npm run build", inputs = ["web/**"] }
      ]
      """)

      assert {:ok, %BuildPlan{steps: steps}} = Manifest.load(dir)

      assert steps == [
               %{run: "apt-get install -y git", inputs: []},
               %{run: "cd web && npm run build", inputs: ["web/**"]}
             ]
    end

    test "rejects an unknown table key with the step index and bad key", %{dir: dir} do
      write_manifest(dir, """
      start_command = "./run"
      port = 8080
      steps = ["echo ok", { run = "make", input = ["x"] }]
      """)

      assert {:error, {:invalid_manifest, msg}} = Manifest.load(dir)
      assert msg =~ "step 2"
      assert msg =~ "unknown key"
      assert msg =~ "input"
    end

    test "rejects missing or malformed table fields with the step index", %{dir: dir} do
      write_manifest(dir, """
      start_command = "./run"
      port = 8080
      steps = [{ run = "make", inputs = "src/**" }]
      """)

      assert {:error, {:invalid_manifest, msg}} = Manifest.load(dir)
      assert msg =~ "step 1"
      assert msg =~ "inputs"
      assert msg =~ "list of strings"
    end

    test "unknown keys and tables are ignored so a newer mjolnir.toml loads", %{dir: dir} do
      write_manifest(dir, """
      start_command = "./run"
      port = 8080
      start-command = "./other"
      future_flag = true

      [site]
      name = "blog"
      dir = "dist"
      """)

      assert {:ok, %BuildPlan{start_command: "./run", port: 8080}} = Manifest.load(dir)
    end

    test "a hyphenated typo of a required key still fails as missing, not as unknown", %{
      dir: dir
    } do
      write_manifest(dir, ~s(start-command = "./run"\nport = 8080))
      assert {:error, {:invalid_manifest, msg}} = Manifest.load(dir)
      assert msg =~ "start_command is required"
      refute msg =~ "unknown key"
    end
  end

  # ---------------------------------------------------------------------------
  # Optional fields
  # ---------------------------------------------------------------------------

  describe "base_image (mjolnir-6ee1)" do
    test "round-trips ubuntu-24.04", %{dir: dir} do
      write_manifest(dir, """
      start_command = "./target/release/identikey-server"
      port = 8080
      base_image = "ubuntu-24.04"
      """)

      assert {:ok, %BuildPlan{base_image: "ubuntu-24.04"}} = Manifest.load(dir)
    end

    test "rejects a path-shaped value", %{dir: dir} do
      write_manifest(dir, """
      start_command = "./run"
      port = 8080
      base_image = "../escape"
      """)

      assert {:error, {:invalid_manifest, msg}} = Manifest.load(dir)
      assert msg =~ "base_image"
    end
  end

  describe "[targets] spawn targets" do
    test "prod plan ignores targets", %{dir: dir} do
      write_manifest(dir, """
      start_command = "node build"
      port = 3000

      [targets.dev]
      snapshot = "hosted-devpreview-test"
      base = "ubuntu-24.04"
      command = "bun run dev --host 0.0.0.0 --port 80"

      [targets.dev.env]
      VITE_MEDUSA_BACKEND_URL = "https://api.hypersigil.world"

      [targets.dev.git]
      remote = "forgejo"
      sign = true
      """)

      assert {:ok, %BuildPlan{start_command: "node build", port: 3000}} = Manifest.load(dir)

      assert {:ok, dev} = Manifest.load_target(dir, "dev")
      assert dev.snapshot == "hosted-devpreview-test"
      assert dev.base == "ubuntu-24.04"
      assert dev.port == 80
      assert dev.memory_mb == 2048
      assert dev.preserve_iroh_key == true
      assert dev.git_sign == true
      assert dev.git_remote == "forgejo"
      assert dev.env["VITE_MEDUSA_BACKEND_URL"] == "https://api.hypersigil.world"
      assert Manifest.load_target(dir, "staging") == :none
    end

    test "a missing target is :none, not an error", %{dir: dir} do
      write_manifest(dir, ~s(start_command = "./run"\nport = 8080))
      assert Manifest.load_target(dir, "dev") == :none
    end

    test "a target without a root is an error", %{dir: dir} do
      write_manifest(dir, """
      start_command = "./run"
      port = 8080

      [targets.dev]
      command = "bun run dev"
      """)

      assert {:error, {:invalid_manifest, msg}} = Manifest.load_target(dir, "dev")
      assert msg =~ "base or snapshot"
      assert {:ok, %BuildPlan{}} = Manifest.load(dir)
    end
  end

  describe "minimal manifest" do
    test "steps and runtime are optional", %{dir: dir} do
      write_manifest(dir, ~s(start_command = "./prebuilt-binary"\nport = 8080))

      assert {:ok, %BuildPlan{steps: [], runtime: ""}} = Manifest.load(dir)
    end
  end

  describe "build VM sizing" do
    test "parses optional positive build sizing fields onto the plan", %{dir: dir} do
      write_manifest(dir, """
      start_command = "./run"
      port = 8080
      build = { vcpus = 6, memory_mb = 8192 }
      """)

      assert {:ok, plan} = Manifest.load(dir)
      assert plan.build == %{vcpus: 6, memory_mb: 8192}
    end

    test "rejects malformed build tables and names an unknown key", %{dir: dir} do
      write_manifest(dir, """
      start_command = "./run"
      port = 8080
      build = { memory_mb = 0, cpu_count = 4 }
      """)

      assert {:error, {:invalid_manifest, message}} = Manifest.load(dir)
      assert message =~ "build has unknown key"

      write_manifest(dir, """
      start_command = "./run"
      port = 8080
      build = { memory_mb = 0 }
      """)

      assert {:error, {:invalid_manifest, message}} = Manifest.load(dir)
      assert message =~ "build.memory_mb must be a positive integer"
    end
  end

  describe "author drives mise themselves" do
    test "no second mise install is prepended", %{dir: dir} do
      write_manifest(dir, """
      runtime = "go@1.23"
      steps = ["mise install --yes", "go build ./..."]
      start_command = "./app"
      port = 8080
      """)

      assert {:ok, %BuildPlan{steps: ["mise install --yes", "go build ./..."]}} =
               Manifest.load(dir)
    end
  end
end
