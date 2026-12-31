defmodule Mjolnir.Deploy.Orchestrator do
  @moduledoc """
  End-to-end `mj deploy` orchestration: ties the deploy primitives together.

  Given an app source directory already on the host, `deploy/3` runs the full
  pipeline and returns the app's gateway URL:

      Detector.detect(dir)            # framework + build plan
        → plan_to_steps(plan, dir)    # translate to Builder step-inputs (+ cache keys)
        → Builder.build(...)          # snapshot-layer build in an ephemeral VM
        → Runtime.start(...)          # boot the release as a service VM
        → {:ok, %{url, app_name, release_snapshot, service_vm_id}}

  ## Source ingest (how the source lands in the build)

  The build VM is spawned with the host source directory mounted as an **extra
  virtiofs share** tagged `"src"` (`spawn_opts.extra_mounts`, gge.1.9). The base
  `deploy-node-bun` image does not mount that share automatically, so each build
  step that needs the source **mounts it itself** (idempotently) and copies from
  it into the build workdir (`#{"/app"}`). Ingest is split to preserve the cache
  design (see `Mjolnir.Deploy.Builder.Plan`): the **install** step copies only
  the manifest + lockfiles (its layer is keyed on the lockfile hash, so a source
  edit that leaves the lockfile untouched is still an install cache hit), and the
  **build** step copies the full tree (keyed on the source-tree hash). The
  toolchain step (`mise install`) needs no source and is keyed on the runtime
  spec.

  Because `Mjolnir.Deploy.Builder` execs each step over vsock in a **bare
  (non-login) shell with no persistent cwd**, and because a resumed build boots a
  fresh VM from a cached layer snapshot (which does not carry the runtime virtiofs
  mount), every source-touching step re-establishes the mount and `cd`s into the
  workdir on its own. That is why the step commands are wrapped with a mount
  prelude here rather than assuming any ambient state.

  ## The ops seam (macOS-testable)

  Like `Builder`/`Runtime`, every effect (detect, hashing, build, run, secrets
  lookup) goes through an injectable `ops` map whose defaults capture the real
  modules. Tests pass fakes so the detect → translate → build → run choreography
  — and the exact step-inputs / spawn opts produced — is verified without KVM,
  BTRFS, or a filesystem. What is *not* unit-testable and needs a real server:
  the actual VM boot/exec/snapshot, the virtiofs `src` mount inside the guest,
  and gateway routing.
  """

  require Logger

  alias Mjolnir.Deploy.{Builder, CacheKey, Detector, Diagnostics, Guest, Manifest, Runtime}

  @default_base_image "deploy-node-bun"
  @workdir "/app"
  @src_mount "/mnt/deploy-src"
  @default_memory_mb 256

  # Commands Detector emits, used to classify each step's cache-input source.
  @install_commands [
    "npm ci",
    "bun install",
    "pnpm install --frozen-lockfile",
    "yarn install --frozen-lockfile"
  ]
  @lockfiles ~w(package-lock.json bun.lock bun.lockb pnpm-lock.yaml yarn.lock)

  @typedoc "Injectable effect seam; defaults capture the real deploy modules."
  @type ops :: %{
          detect: (String.t() -> {:ok, map()} | {:error, term()}),
          hash_file: (String.t() -> {:ok, String.t()} | {:error, term()}),
          hash_tree: (String.t(), keyword() -> {:ok, String.t()} | {:error, term()}),
          hash_globs: (String.t(), [String.t()] -> {:ok, String.t()} | {:error, term()}),
          build: (String.t(), [map()], keyword() -> {:ok, map()} | {:error, term()}),
          run: (String.t(), String.t(), map(), keyword() -> {:ok, map()} | {:error, term()}),
          read_secrets: (String.t() -> {:ok, map()} | :none | {:error, term()}),
          resolve_guest: (map() -> {:ok, map() | nil} | {:error, term()})
        }

  @typedoc """
  A successful deploy. The five optional fields say that the cutover is not complete
  and, when it displaced another VM, whether that VM was kept or its end is unknown,
  with the one word of `Mjolnir.Deploy.Stop` or of the deploy.
  """
  @type result :: %{
          required(:url) => String.t(),
          required(:app_name) => String.t(),
          required(:release_snapshot) => String.t(),
          required(:service_vm_id) => String.t(),
          optional(:route) => String.t(),
          optional(:route_detail) => String.t(),
          optional(:previous_vm) => String.t(),
          optional(:previous_vm_id) => String.t(),
          optional(:previous_vm_reason) => String.t(),
          optional(:guest_kind) => String.t(),
          optional(:guest_pin) => String.t()
        }

  @doc """
  Deploys `src_dir` as `app_name` and returns its gateway URL.

  ## Options

    - `:deployer` — owner_id stamped on the build + service VMs.
    - `:memory_mb` — service VM memory. Default `#{@default_memory_mb}`.
    - `:custom_domain` — explicit fqdn to assign on first deploy (preserved
      across redeploys thereafter by `Runtime.start`).
    - `:base_image` — deploy base image / base layer id. Wins over
      `mjolnir.toml` `base_image`. When both are omitted, default
      `#{inspect(@default_base_image)}` (gge.1.10 / mjolnir-6ee1).
    - `:on_progress` — `(stage :: String.t(), line :: String.t() -> any)` invoked
      as each stage advances. Defaults to a no-op. The HTTP endpoint wires this to
      the NDJSON progress stream.
    - `:ops` — effect-seam overrides (map); tests pass fakes.

  Returns `{:ok, result}` (see `t:result/0`) or `{:error, %{stage: String.t(),
  reason: term()}}` naming the stage that failed.
  """
  @spec deploy(String.t(), String.t(), keyword()) ::
          {:ok, result()} | {:error, %{stage: String.t(), reason: term()}}
  def deploy(app_name, src_dir, opts \\ []) when is_binary(app_name) and is_binary(src_dir) do
    ops = Map.merge(default_ops(), Map.new(Keyword.get(opts, :ops, [])))
    progress = Keyword.get(opts, :on_progress, fn _stage, _line -> :ok end)
    deployer = Keyword.get(opts, :deployer)
    requested_memory_mb = Keyword.get(opts, :memory_mb)
    custom_domain = Keyword.get(opts, :custom_domain)

    Logger.info("Deploy.Orchestrator: deploying '#{app_name}' from #{src_dir}")

    with {:detect, {:ok, plan}} <- {:detect, ops.detect.(src_dir)},
         :ok <- emit(progress, "detect", detect_summary(plan)),
         {:guest, {:ok, guest}} <- {:guest, ops.resolve_guest.(plan)},
         {:guest, {:ok, memory_mb}} <- {:guest, service_memory(guest, requested_memory_mb)},
         :ok <- emit_guest(progress, guest),
         {:translate, {:ok, steps}} <- {:translate, plan_to_steps(plan, src_dir, ops)},
         build_size = build_size(plan),
         :ok <- emit_build_size(progress, build_size),
         :ok <- emit(progress, "build", "#{length(steps)} layer(s); building"),
         base_image = resolve_base_image(opts, plan),
         :ok <- emit(progress, "build", "base image #{base_image}"),
         {:build, {:ok, build}} <-
           {:build,
            tag_build_result(
              build_with_inputs(
                ops,
                base_image,
                steps,
                build_opts(base_image, src_dir, deployer, build_size)
                |> with_guest_build(guest)
              ),
              build_size
            )},
         :ok <-
           emit(
             progress,
             "build",
             "release #{build.release_snapshot} " <>
               "(#{build.cache_hits} hit / #{build.cache_misses} miss)"
           ),
         :ok <- emit_layers(progress, build),
         :ok <- emit_image(progress, build),
         :ok <- emit(progress, "run", "booting service VM"),
         {:run, {:ok, svc}} <-
           {:run,
            ops.run.(
              app_name,
              build.release_snapshot,
              plan,
              run_opts(app_name, memory_mb, custom_domain, deployer, ops, guest, build, progress)
            )},
         :ok <- emit_ready(progress, svc),
         :ok <- emit_route(progress, svc) do
      emit(progress, "done", svc.url)

      {:ok,
       %{
         url: svc.url,
         app_name: app_name,
         release_snapshot: build.release_snapshot,
         service_vm_id: svc.service_vm_id
       }
       |> put_route(svc)
       |> with_guest_result(guest)}
    else
      {:build, {:error, {reason, build_size}}} ->
        Logger.error("Deploy.Orchestrator: '#{app_name}' failed at build: #{inspect(reason)}")
        for line <- failure_lines(reason, build_size), do: emit(progress, "build", line)
        {:error, %{stage: "build", reason: reason}}

      {stage, {:error, reason}} ->
        Logger.error("Deploy.Orchestrator: '#{app_name}' failed at #{stage}: #{inspect(reason)}")
        for line <- failure_lines(reason), do: emit(progress, to_string(stage), line)
        {:error, %{stage: to_string(stage), reason: reason}}
    end
  end

  # Turn a failure into lines a human can act on.
  #
  # `inspect(reason)` on a step failure is a ~1KB tuple containing the whole
  # shell command twice, and it buries the one thing that matters: what the
  # guest kernel said before it died. Lead with the cause, then the guest's own
  # words, then where the full serial log lives.
  defp failure_lines(reason, build_size \\ nil)

  defp failure_lines({:step_failed, command, reason, _built, diag}, build_size) do
    highlights = Map.get(diag, :highlights, [])
    dir = Map.get(diag, :diagnostics_dir)

    [
      "error: build step failed: #{truncate(command, 120)}",
      "cause: #{describe(reason, build_size)}"
    ] ++
      Enum.map(highlights, &"guest: #{truncate(&1, 200)}") ++
      cond do
        dir && highlights == [] ->
          ["note: the guest logged no kernel-level cause; full serial log at #{dir}"]

        dir ->
          ["note: full serial log at #{dir}"]

        true ->
          []
      end
  end

  # Worth naming rather than inspecting: this one is a deliberate refusal, and
  # the operator needs to know it was a refusal and not a crash.
  defp failure_lines({:spawn_failed, :boot_timeout}, _build_size) do
    [
      "error: guest agent never pinged on vsock (boot_timeout)",
      "note: the build VM image booted without an agent answer; check that base image, not the host build"
    ]
  end

  defp failure_lines({:secrets_unlock_failed, reason}, _build_size) do
    [
      "error: managed secrets never mounted (#{reason})",
      "note: the service was NOT started — /secrets would have been plain rootfs, " <>
        "and the rootfs is captured by snapshots, release layers and @trash",
      "note: fix the unlock (mj doctor <id> shows the failure) and redeploy"
    ]
  end

  defp failure_lines({:pack_failed, {:entry_missing, entry}}, _build_size) do
    [
      "error: entry #{entry} was not built: it is not under /app after the last build step",
      "note: start_command names the entry; a build step must create it"
    ]
  end

  defp failure_lines({:pack_failed, {:symlink_escape, rel}}, _build_size) do
    ["error: #{rel} is a symlink that leaves /app; the image packs only files under /app"]
  end

  defp failure_lines({:pack_failed, reason}, _build_size) do
    ["error: packing the bun-microkernel image failed: #{inspect(reason)}"]
  end

  defp failure_lines({:spawn_failed, {:not_ready, cause, %{} = info}}, _build_size) do
    tail = Map.get(info, :serial_tail) || ""

    exit_line =
      case Map.get(info, :exit_code) do
        code when is_integer(code) -> ["cause: bun-microkernel: exit #{code}"]
        _ -> []
      end

    ["error: service VM was not ready (#{describe_not_ready(cause)})"] ++
      exit_line ++
      (tail |> String.split("\n", trim: true) |> Enum.take(-40) |> Enum.map(&"serial: #{&1}")) ++
      ["note: the previous release keeps serving; nothing was cut over"]
  end

  defp failure_lines(reason, _build_size) do
    Guest.describe(reason) || ["error: #{inspect(reason)}"]
  end

  defp describe_not_ready(:boot_timeout), do: "no answer on the app port by the deadline"
  defp describe_not_ready(:guest_exit), do: "the guest powered off before it was ready"
  defp describe_not_ready({:env_handoff, reason}), do: "environment handoff failed: #{reason}"
  defp describe_not_ready(other), do: inspect(other)

  # The shapes worth naming. Everything else falls back to inspect/1.
  defp describe({:vsock_unavailable, _}, %{memory_mb: memory_mb}),
    do: Diagnostics.build_agent_loss(memory_mb)

  defp describe({:vsock_unavailable, _}, _build_size),
    do: "the build VM's guest agent stopped responding mid-step (VM died or was killed)"

  defp describe({:exit_code, code, out}, _build_size),
    do: "command exited #{code}: #{truncate(String.trim(to_string(out)), 300)}"

  defp describe(:timeout, _build_size), do: "the step exceeded its timeout"
  defp describe(other, _build_size), do: inspect(other)

  defp truncate(s, max) do
    s = to_string(s)
    if String.length(s) > max, do: String.slice(s, 0, max) <> "…", else: s
  end

  # --- step translation ------------------------------------------------------

  # `--base` / rpc `:base_image` wins; then the manifest pin; then today's
  # Node-specialised default. Do not flip the global default to ubuntu-24.04
  # (mjolnir-6ee1): inferred SvelteKit apps still want bun on PATH.
  defp resolve_base_image(opts, plan) do
    case Keyword.get(opts, :base_image) do
      img when is_binary(img) and img != "" ->
        img

      _ ->
        case plan_base_image(plan) do
          img when is_binary(img) and img != "" -> img
          _ -> @default_base_image
        end
    end
  end

  defp plan_base_image(%{base_image: img}) when is_binary(img) and img != "", do: img
  defp plan_base_image(_), do: nil

  # The one operator-facing line describing what we decided to build. A manifest
  # app has no package_manager (nil) and may declare no runtime, so the inferred
  # phrasing "detected  app ()" would be both ugly and wrong: nothing was
  # detected, the app said so itself. Say which.
  @doc false
  @spec detect_summary(map()) :: String.t()
  def detect_summary(plan) do
    runtime = Map.get(plan, :runtime, "")

    case Map.get(plan, :package_manager) do
      nil when runtime == "" -> "declared app (#{Manifest.filename()})"
      nil -> "declared app (#{Manifest.filename()}, #{runtime})"
      pm -> "detected #{pm} app (#{runtime})"
    end
  end

  @doc """
  Translate a `BuildPlan` into `Mjolnir.Deploy.Builder` step-inputs.

  Each step becomes `%{command, input_hash}` where `input_hash` is computed from
  the right source for its role (runtime spec / lockfile / source tree / table
  step globs) and source-touching commands are wrapped with the appropriate
  virtiofs mount + copy prelude. Exposed for unit testing.
  """
  @spec plan_to_steps(map(), String.t(), ops()) ::
          {:ok, [%{command: String.t(), input_hash: String.t()}]} | {:error, term()}
  def plan_to_steps(plan, src_dir, ops) do
    commands = Map.fetch!(plan, :steps)
    pm = Map.get(plan, :package_manager)
    runtime = Map.get(plan, :runtime, "")

    commands
    |> Enum.with_index()
    |> Enum.reduce_while({:ok, []}, fn {declared_step, index}, {:ok, acc} ->
      case step_input(declared_step, pm, runtime, src_dir, ops, index) do
        {:ok, step} -> {:cont, {:ok, [step | acc]}}
        {:error, _} = err -> {:halt, err}
      end
    end)
    |> case do
      {:ok, rev} -> {:ok, Enum.reverse(rev)}
      other -> other
    end
  end

  defp step_input(%{run: command, inputs: globs}, _pm, _runtime, src_dir, ops, index) do
    hash_globs = Map.get(ops, :hash_globs, &CacheKey.hash_globs/2)

    with {:ok, hash} <- hash_globs.(src_dir, globs),
         {:ok, rel_paths} <- CacheKey.matching_files(src_dir, globs) do
      list_name = if globs == [], do: nil, else: "#{index}.files"
      command = table_prelude(list_name) <> " && " <> command
      {:ok, %{command: command, input_hash: hash, input_files: rel_paths, input_list: list_name}}
    end
  end

  defp step_input(command, pm, runtime, src_dir, ops, _index) when is_binary(command) do
    case classify(command) do
      :runtime ->
        {:ok, %{command: command, input_hash: sha_hex(runtime)}}

      :install ->
        with {:ok, hash} <- lockfile_hash(src_dir, pm, ops) do
          {:ok, %{command: manifest_prelude() <> " && " <> command, input_hash: hash}}
        end

      :build ->
        with {:ok, hash} <- ops.hash_tree.(src_dir, []) do
          {:ok, %{command: source_prelude() <> " && " <> command, input_hash: hash}}
        end
    end
  end

  # Classify a plan command by its cache-input source. Unknown commands are
  # treated as source-dependent (the conservative choice: hash the full tree).
  defp classify(command) do
    cond do
      String.starts_with?(command, "mise") -> :runtime
      command in @install_commands -> :install
      true -> :build
    end
  end

  # The install layer is keyed on the lockfile so a source edit that leaves the
  # lockfile untouched stays a cache hit. Fall back to the source-tree hash when
  # no lockfile is present (e.g. a lockfile-less npm project).
  defp lockfile_hash(src_dir, pm, ops) do
    present =
      pm
      |> lockfile_candidates()
      |> Enum.map(&Path.join(src_dir, &1))
      |> Enum.find(&File.exists?/1)

    case present do
      nil -> ops.hash_tree.(src_dir, [])
      path -> ops.hash_file.(path)
    end
  end

  defp lockfile_candidates(:npm), do: ["package-lock.json"]
  defp lockfile_candidates(:bun), do: ["bun.lock", "bun.lockb"]
  defp lockfile_candidates(:pnpm), do: ["pnpm-lock.yaml"]
  defp lockfile_candidates(:yarn), do: ["yarn.lock"]
  defp lockfile_candidates(_), do: []

  # Idempotent virtiofs mount + copy preludes. Each is a self-contained shell
  # snippet (bare, non-login shell) that (1) ensures the workdir + mountpoint
  # exist, (2) mounts the `src` share if not already mounted, (3) `cd`s into the
  # workdir, then (4) copies. Joined to the plan command with ` && `.
  defp mount_prelude do
    "set -e; mkdir -p #{@workdir} #{@src_mount}; " <>
      "mountpoint -q #{@src_mount} || mount -t virtiofs src #{@src_mount}; cd #{@workdir}"
  end

  # Install prelude: copy only the manifest + any lockfiles (keeps the install
  # layer's inputs lockfile-scoped).
  defp manifest_prelude do
    copies =
      Enum.map_join(["package.json" | @lockfiles], "; ", fn f ->
        "cp #{@src_mount}/#{f} #{@workdir}/ 2>/dev/null || true"
      end)

    mount_prelude() <> "; " <> copies
  end

  # Build prelude: copy the full source tree into the workdir.
  defp source_prelude do
    mount_prelude() <> "; cp -a #{@src_mount}/. #{@workdir}/"
  end

  # NUL-delimited lists live on a separate temporary share, outside the hashed source.
  defp table_prelude(nil), do: "set -e; mkdir -p #{@workdir}; cd #{@workdir}"

  defp table_prelude(list_name) do
    mount_prelude() <>
      "; mkdir -p /mnt/deploy-inputs; " <>
      "mountpoint -q /mnt/deploy-inputs || mount -t virtiofs inputs /mnt/deploy-inputs; " <>
      "tar -C #{@src_mount} --null -T /mnt/deploy-inputs/#{list_name} " <>
      "-cf /tmp/deploy-#{list_name}.tar && " <>
      "tar -C #{@workdir} -xf /tmp/deploy-#{list_name}.tar && " <>
      "rm -f /tmp/deploy-#{list_name}.tar"
  end

  defp build_with_inputs(ops, base_image, steps, opts) do
    lists = Enum.filter(steps, &(Map.get(&1, :input_list) != nil))

    if lists == [] do
      ops.build.(base_image, steps, opts)
    else
      suffix = :crypto.strong_rand_bytes(12) |> Base.encode16(case: :lower)
      dir = Path.join(System.tmp_dir!(), "deploy-inputs-#{suffix}")
      File.mkdir_p!(dir)

      try do
        for step <- lists do
          File.write!(Path.join(dir, step.input_list), Enum.map(step.input_files, &[&1, 0]))
        end

        opts =
          update_in(opts[:spawn_opts][:extra_mounts], fn mounts ->
            mounts ++ [%{tag: "inputs", shared_dir: dir, opts: []}]
          end)

        ops.build.(base_image, steps, opts)
      after
        File.rm_rf(dir)
      end
    end
  end

  defp sha_hex(value) when is_binary(value) do
    :crypto.hash(:sha256, value) |> Base.encode16(case: :lower)
  end

  # --- build / run option assembly -------------------------------------------

  # restart_policy :never makes Reconcile finalize a stranded build VM instead
  # of resuming it. Finalize keeps the rootfs (that is the Buzz-agent desk),
  # so Builder.discard_vm still trashes @vms/<id> and deletes the row.
  # metadata purpose "deploy-build" labels the row. CI reaping matches only
  # purpose "ci", and this tag must stay a different string.
  defp build_opts(base_image, src_dir, deployer, build_size) do
    [
      base_image: base_image,
      spawn_opts: %{
        extra_mounts: [%{tag: "src", shared_dir: src_dir, opts: []}],
        owner_id: deployer,
        vcpus: build_size.vcpus,
        memory_mb: build_size.memory_mb,
        restart_policy: :never,
        metadata: %{"purpose" => "deploy-build"}
      }
    ]
  end

  # Build VMs, unlike service VMs, hold a whole dependency graph plus a
  # bundler or compiler run in memory. Before build VMs were sized at all,
  # they inherited :default_memory_mb (512) and died mid-`bun install`,
  # surfacing only as {:vsock_unavailable, ...} with the host showing 29 GB
  # free. Size comes from the manifest's `build` table, else the host's
  # :deploy_build_* defaults, clamped to :deploy_build_max_*.
  defp build_size(plan) do
    requested = Map.get(plan, :build) || %{}
    vcpus = Map.get(requested, :vcpus) || Application.get_env(:mjolnir, :deploy_build_vcpus, 4)

    memory_mb =
      Map.get(requested, :memory_mb) ||
        Application.get_env(:mjolnir, :deploy_build_memory_mb, 4096)

    max_vcpus = Application.get_env(:mjolnir, :deploy_build_max_vcpus, 6)
    max_memory_mb = Application.get_env(:mjolnir, :deploy_build_max_memory_mb, 16_384)

    %{
      vcpus: min(vcpus, max_vcpus),
      memory_mb: min(memory_mb, max_memory_mb),
      requested_vcpus: vcpus,
      requested_memory_mb: memory_mb
    }
  end

  defp emit_build_size(progress, build_size) do
    with :ok <-
           emit(
             progress,
             "build",
             "build VM: #{build_size.vcpus} vCPU, #{build_size.memory_mb} MB"
           ),
         :ok <- emit_clamp(progress, "vcpus", build_size.requested_vcpus, build_size.vcpus),
         :ok <-
           emit_clamp(progress, "memory_mb", build_size.requested_memory_mb, build_size.memory_mb) do
      :ok
    end
  end

  defp emit_clamp(_progress, _key, requested, clamped) when requested == clamped, do: :ok

  defp emit_clamp(progress, key, requested, clamped) do
    emit(progress, "build", "#{key} #{requested} -> #{clamped} (host max)")
  end

  defp tag_build_result({:ok, _} = result, _build_size), do: result
  defp tag_build_result({:error, reason}, build_size), do: {:error, {reason, build_size}}

  defp run_opts(app_name, memory_mb, custom_domain, deployer, ops, guest, build, progress) do
    # A microkernel guest gets its environment over the vsock handoff (Deploy
    # secrets resolved by the VM from env_source), never the Linux LUKS path.
    secrets = if guest, do: %{}, else: secrets_spawn_opts(app_name, ops)

    spawn_opts =
      %{memory_mb: memory_mb}
      |> Map.merge(secrets)
      |> then(fn o -> if deployer, do: Map.put(o, :owner_id, deployer), else: o end)

    # owner_id is recorded on the REGISTRY ENTRY too, not just the service VM:
    # Policy.App authorizes redeploy and domain changes off the entry, which
    # outlives any individual VM (mjolnir-xuv).
    base = [spawn_opts: spawn_opts, owner_id: deployer]

    base =
      if guest do
        base ++
          [
            guest: %{
              pin: guest.pin,
              entry: guest.entry,
              image: Map.fetch!(build, :image),
              app_slug: slug(app_name)
            }
          ]
      else
        base
      end

    base =
      if is_binary(custom_domain) and custom_domain != "" do
        [{:custom_domain, custom_domain} | base]
      else
        base
      end

    Keyword.put(base, :ops, %{progress: progress})
  end

  # A per-app secrets file (managed by an operator out of band) enrolls the
  # service VM in :managed (LUKS-escrowed) secrets, injecting the key/values on
  # first boot. Absent → no secrets, plain boot.
  defp secrets_spawn_opts(app_name, ops) do
    case ops.read_secrets.(app_name) do
      {:ok, secrets} when is_map(secrets) and map_size(secrets) > 0 ->
        %{secrets_mode: :managed, secrets: secrets}

      _ ->
        %{}
    end
  end

  # --- bun-microkernel guest ---------------------------------------------------

  # Linux keeps today's default (256 MB) and floor (128 MB). The router passes
  # X-Memory-MB through as nil or 64..32768; below the Linux floor resets to the
  # default, as the router did before guest kinds.
  @linux_memory_floor_mb 128
  defp service_memory(nil, requested)
       when is_integer(requested) and requested >= @linux_memory_floor_mb,
       do: {:ok, requested}

  defp service_memory(nil, _requested), do: {:ok, @default_memory_mb}

  defp service_memory(guest, requested),
    do: Guest.service_memory(requested, Map.get(guest, :memory_mb))

  defp with_guest_build(opts, nil), do: opts

  defp with_guest_build(opts, guest) do
    Keyword.put(opts, :guest, %{pin: guest.pin, entry: guest.entry, files: guest.files})
  end

  defp put_route(result, svc) do
    result
    |> copy_field(svc, :route)
    |> copy_field(svc, :route_detail)
    |> copy_field(svc, :previous_vm)
    |> copy_field(svc, :previous_vm_id)
    |> copy_field(svc, :previous_vm_reason)
  end

  defp copy_field(result, svc, key) do
    case Map.get(svc, key) do
      nil -> result
      value -> Map.put(result, key, value)
    end
  end

  defp with_guest_result(result, nil), do: result

  defp with_guest_result(result, guest) do
    Map.merge(result, %{guest_kind: "bun-microkernel", guest_pin: guest.pin.pin})
  end

  defp emit_guest(_progress, nil), do: :ok

  defp emit_guest(progress, guest) do
    emit(progress, "guest", "guest: #{guest.base} → #{guest.pin.pin}")
  end

  defp emit_image(progress, %{image: image}) when is_map(image) do
    extra = max(length(image.files || []) - 1, 0)
    noun = if extra == 1, do: "file", else: "files"
    reused = if Map.get(image, :reused), do: ", reused", else: ""

    emit(
      progress,
      "build",
      "image: #{format_size(image.size)} (entry #{image.entry}, #{extra} extra #{noun}#{reused})"
    )
  end

  defp emit_image(_progress, _build), do: :ok

  defp emit_ready(progress, %{ready_ms: ms}) when is_integer(ms) do
    emit(progress, "run", "service VM ready in #{ms} ms")
  end

  defp emit_ready(_progress, _svc), do: :ok

  defp emit_route(progress, %{route_detail: line}) when is_binary(line) do
    emit(progress, "run", line)
  end

  defp emit_route(_progress, _svc), do: :ok

  @doc false
  def format_size(bytes) when is_integer(bytes) and bytes >= 1_048_576,
    do: :erlang.float_to_binary(bytes / 1_048_576, decimals: 1) <> " MB"

  def format_size(bytes) when is_integer(bytes) and bytes >= 1024,
    do: :erlang.float_to_binary(bytes / 1024, decimals: 1) <> " KB"

  def format_size(bytes) when is_integer(bytes), do: "#{bytes} B"
  def format_size(other), do: inspect(other)

  # --- default (server-gated) effect seam ------------------------------------

  defp emit(progress, stage, line) do
    progress.(stage, line)
    :ok
  end

  # One progress line per layer, so `mj deploy` shows which layers were
  # reused and, for a miss, its first cause. Builder logs the same lines;
  # Logger output never reaches the deploying client.
  defp emit_layers(progress, %{plan: %{layers: layers}}) when is_list(layers) do
    layers
    |> Enum.with_index(1)
    |> Enum.each(fn
      {%{status: :hit}, index} ->
        emit(progress, "build", "layer #{index}: hit")

      {%{status: :miss, miss_reason: reason}, index} ->
        emit(progress, "build", "layer #{index}: miss (#{reason})")
    end)
  end

  defp emit_layers(_progress, _build), do: :ok

  defp default_ops do
    %{
      detect: &Detector.detect/1,
      hash_file: &CacheKey.hash_file/1,
      hash_tree: &CacheKey.hash_tree/2,
      hash_globs: &CacheKey.hash_globs/2,
      build: &Builder.build/3,
      run: &Runtime.start/4,
      read_secrets: &default_read_secrets/1,
      resolve_guest: &Guest.resolve/1
    }
  end

  @doc false
  # Read `<deploy_secrets_dir>/<slug>.json` as a flat string map, if present.
  def default_read_secrets(app_name) do
    dir =
      Application.get_env(
        :mjolnir,
        :deploy_secrets_dir,
        "/var/lib/mjolnir/deploy/secrets"
      )

    path = Path.join(dir, slug(app_name) <> ".json")

    with true <- File.exists?(path),
         {:ok, bin} <- File.read(path),
         {:ok, map} <- Jason.decode(bin),
         true <- is_map(map) and Enum.all?(map, fn {k, v} -> is_binary(k) and is_binary(v) end) do
      {:ok, map}
    else
      false -> :none
      _ -> :none
    end
  end

  defp slug(app_name) do
    app_name
    |> String.downcase()
    |> String.replace(~r/[^a-z0-9_-]/, "_")
  end
end
