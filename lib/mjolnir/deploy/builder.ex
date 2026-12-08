defmodule Mjolnir.Deploy.Builder do
  @moduledoc """
  Snapshot-layer build executor — the VM/BTRFS half of the deploy builder.

  Given a base layer and an ordered list of build steps, `build/3`:

    1. Lists the deploy layer snapshots that already exist in the BTRFS cache.
    2. Asks the pure `Mjolnir.Deploy.Builder.Plan` planner which layers hit, where
       to resume, and which steps still need to run.
    3. On a **full cache hit** (nothing to run) returns immediately — no VM is
       booted; the release snapshot already exists.
    4. Otherwise boots a single **ephemeral build VM** from `resume_from` (the
       base image when resuming from the base, else the deepest cached layer
       snapshot), runs each remaining step over vsock with `VM.exec`, and
       snapshots the result after each step to that layer's content-addressed
       name. The ephemeral VM is **always torn down** when the build finishes,
       fails, or aborts — build-then-promote, never reused as a service VM.

  Because `VM.snapshot` quiesces-then-resumes the guest, the entire layer chain
  is built on one VM: exec a step, snapshot it to its cache key, then exec the
  next step on the still-live VM. There is no per-layer reboot.

  ## The ops seam (why this module is unit-testable on macOS)

  All VM and BTRFS effects go through an injectable `ops` map. The default
  `ops` are thin captures of `Mjolnir.VM` / `Mjolnir.BTRFS`, which only run on a
  real Mjolnir server (KVM + BTRFS). Tests pass fake `ops` that record the call
  sequence, so the boot → exec → snapshot → teardown *choreography* — including
  the cache-hit short-circuit and guaranteed teardown on failure — is verified
  without any infrastructure. Only the captures themselves are server-gated.

  ## Layer id ↔ snapshot name

  The planner is deliberately snapshot-name-agnostic: it works in opaque layer
  ids (content-addressed cache keys). This module owns the one translation the
  planner avoids — a layer id `K` is stored as the BTRFS snapshot `"deploy-" <>
  K` (prefix configurable via the `:prefix` option). The base layer id is *not*
  a deploy layer: it names the spawnable base image directly.

  ## Caller contract

  `steps` is `[%{command: String.t(), input_hash: String.t()}]` with each
  `input_hash` precomputed by the caller (lockfile hash for install steps,
  source-tree hash for build steps — see `Mjolnir.Deploy.CacheKey`). This is the
  same shape the planner consumes; the Builder forwards it through unchanged.
  """

  require Logger

  alias Mjolnir.Deploy.Builder.Plan

  @default_prefix "deploy-"

  @typedoc """
  The injectable effect seam. Each entry is a function capture; the defaults
  target `Mjolnir.VM` / `Mjolnir.BTRFS`. Tests override with fakes.
  """
  @type ops :: %{
          list_snapshots: (-> {:ok, [map()]} | {:error, term()}),
          spawn: (map() -> {:ok, map()} | {:error, term()}),
          exec: (String.t(), String.t(), keyword() -> {:ok, String.t()} | {:error, term()}),
          snapshot: (String.t(), String.t(), keyword() -> {:ok, map()} | {:error, term()}),
          update_snapshot_metadata: (String.t(), map() -> {:ok, map()} | {:error, term()}),
          stop: (String.t() -> :ok | {:error, term()}),
          get_record: (String.t() -> {:ok, map()} | :not_found | term()),
          trash_subvolume: (String.t(), keyword() -> :ok | {:ok, String.t()} | {:error, term()}),
          delete_record: (String.t() -> :ok | {:error, term()}),
          await_stopped: (String.t() -> :ok)
        }

  @typedoc "A successful build outcome."
  @type result :: %{
          release_layer_id: String.t(),
          release_snapshot: String.t(),
          plan: Plan.t(),
          built: [String.t()],
          cache_hits: non_neg_integer(),
          cache_misses: non_neg_integer()
        }

  @doc """
  Builds the layer chain for `base_layer_id` + `steps`, reusing cached layers.

  ## Options

    - `:ops` — effect seam overrides (map). Merged over the real-server defaults;
      tests pass fakes here. See `t:ops/0`.
    - `:prefix` — BTRFS snapshot-name prefix for deploy layers. Default
      `#{inspect(@default_prefix)}`.
    - `:base_image` — image name to spawn when resuming from the base layer.
      Defaults to `base_layer_id` (the base layer id *is* the base image name in
      the P0 flow).
    - `:spawn_opts` — extra spawn options merged into the boot map (e.g.
      `%{memory_mb: 2048, vcpus: 4}`).
    - `:exec_timeout` — per-step exec timeout passed to `VM.exec`. Default
      `:infinity` (builds can be long).
    - `:guest` — `%{pin, entry, files}` for a bun-microkernel service. After the
      last step (or on a full cache hit) the builder packs the image from the
      final layer's `/app` and adds `:image` to the result. A missing entry or
      any pack error is `{:error, {:pack_failed, reason}}`.

  Returns `{:ok, result}` (see `t:result/0`) or `{:error, reason}`. On any
  spawn/exec/snapshot failure the ephemeral VM is still torn down before the
  error is returned.
  """
  @spec build(String.t(), [Plan.step_input()], keyword()) :: {:ok, result()} | {:error, term()}
  def build(base_layer_id, steps, opts \\ [])
      when is_binary(base_layer_id) and is_list(steps) do
    ops = Map.merge(default_ops(), Map.new(Keyword.get(opts, :ops, [])))
    prefix = Keyword.get(opts, :prefix, @default_prefix)
    base_image = Keyword.get(opts, :base_image, base_layer_id)
    spawn_opts = Keyword.get(opts, :spawn_opts, %{})
    exec_timeout = Keyword.get(opts, :exec_timeout, :infinity)

    guest = Keyword.get(opts, :guest)

    with {:ok, existing} <- existing_layer_ids(ops, prefix) do
      plan = Plan.compute(base_layer_id, steps, existing)
      release_snapshot = release_snapshot_name(plan, base_layer_id, base_image, prefix)
      log_cache_plan(plan)

      built =
        if plan.steps_to_run == [] do
          # Full cache hit: the release snapshot already exists. No VM is booted.
          Logger.info("Deploy.Builder: full cache hit, release=#{release_snapshot}")

          {:ok, finalize(plan, release_snapshot, [])}
        else
          run_build(ops, plan, base_layer_id, base_image, prefix, spawn_opts, exec_timeout,
            release_snapshot: release_snapshot
          )
        end

      maybe_pack_guest(built, ops, guest, base_layer_id)
    end
  end

  # --- microkernel image packing ----------------------------------------------

  # A microkernel release is an ext4 image packed from the pin's guest tree plus
  # the entry and `files` matches under the final layer's `/app`. The final
  # layer is a BTRFS subvolume on this host (`@snapshots/deploy-<key>` is the
  # build VM's root tree), so the files are read there, not through a VM.
  #
  # The image digest is mapped from (final layer key, pin, entry, globs). A full
  # cache hit with a mapping whose image file still exists packs nothing; a
  # missing mapping or image repacks from the final snapshot. Pack failure is a
  # build failure, so nothing cuts over.
  defp maybe_pack_guest({:ok, result}, ops, %{} = guest, base_layer_id) do
    case pack_guest(ops, result, guest, base_layer_id) do
      {:ok, image} -> {:ok, Map.put(result, :image, image)}
      {:error, reason} -> {:error, {:pack_failed, reason}}
    end
  end

  defp maybe_pack_guest(other, _ops, _guest, _base_layer_id), do: other

  defp pack_guest(ops, result, guest, base_layer_id) do
    %{pin: pin, entry: entry, files: globs} = guest
    key = image_map_key(result.release_layer_id, pin_name(pin), entry, globs)

    case ops.image_map_get.(key) do
      {:ok, %{"path" => path} = mapped} when is_binary(path) ->
        if ops.image_exists?.(path) do
          Logger.info("Deploy.Builder: image hit #{mapped["digest"]} for layer #{key}")
          {:ok, image_from_map(mapped)}
        else
          pack_fresh(ops, result, guest, base_layer_id, key)
        end

      _ ->
        pack_fresh(ops, result, guest, base_layer_id, key)
    end
  end

  defp pack_fresh(ops, result, guest, base_layer_id, key) do
    source =
      if result.release_layer_id == base_layer_id,
        do: {:base, result.release_snapshot},
        else: {:snapshot, result.release_snapshot}

    src_root = Path.join(ops.release_root.(source), "app")

    case ops.pack.(guest.pin, src_root, guest.entry, guest.files, []) do
      {:ok, image} ->
        record = %{
          "digest" => image.digest,
          "path" => image.path,
          "size" => image.size,
          "entry" => image.entry,
          "files" => image.files,
          "pin" => pin_name(guest.pin),
          "layer" => result.release_layer_id
        }

        case ops.image_map_put.(key, record) do
          :ok ->
            :ok

          other ->
            Logger.warning("Deploy.Builder: image map write failed: #{inspect(other)}")
        end

        {:ok, image}

      {:error, _} = error ->
        error
    end
  end

  @doc false
  # Key for the layer → image association: the final layer key, the pin name
  # (pins are immutable), the entry and the globs in manifest order.
  def image_map_key(layer_id, pin_name, entry, globs) do
    :crypto.hash(:sha256, Jason.encode!([layer_id, pin_name, entry, globs]))
    |> Base.encode16(case: :lower)
  end

  defp image_from_map(m) do
    %{
      path: m["path"],
      digest: m["digest"],
      size: m["size"],
      entry: m["entry"],
      files: m["files"] || [],
      reused: true
    }
  end

  defp pin_name(%{pin: name}), do: name
  defp pin_name(name) when is_binary(name), do: name

  @doc false
  def image_dir do
    Application.get_env(
      :mjolnir,
      :bun_microkernel_image_dir,
      "/var/lib/mjolnir/images/bun-microkernel"
    )
  end

  defp image_map_path(key), do: Path.join([image_dir(), "by-layer", key <> ".json"])

  defp default_image_map_get(key) do
    with {:ok, bin} <- File.read(image_map_path(key)),
         {:ok, map} when is_map(map) <- Jason.decode(bin) do
      {:ok, map}
    else
      _ -> :none
    end
  end

  defp default_image_map_put(key, record) do
    path = image_map_path(key)
    tmp = path <> ".tmp"

    with :ok <- File.mkdir_p(Path.dirname(path)),
         :ok <- File.write(tmp, Jason.encode!(record)),
         :ok <- File.rename(tmp, path) do
      :ok
    end
  end

  defp default_release_root({:snapshot, name}) do
    Path.join([Application.get_env(:mjolnir, :btrfs_root), "@snapshots", name])
  end

  defp default_release_root({:base, name}) do
    Path.join([Application.get_env(:mjolnir, :btrfs_root), "@base", name])
  end

  defp default_pack(pin, src_root, entry, globs, opts) do
    image = Application.get_env(:mjolnir, :bun_image, Mjolnir.BunMicrokernel.Image)
    image.pack(pin, src_root, entry, globs, opts)
  end

  # --- build execution -------------------------------------------------------

  defp run_build(ops, plan, base_layer_id, base_image, prefix, spawn_opts, exec_timeout, meta) do
    release_snapshot = Keyword.fetch!(meta, :release_snapshot)
    boot = boot_opts(plan, base_layer_id, base_image, prefix, spawn_opts)

    Logger.info(
      "Deploy.Builder: resume from #{inspect(boot)}, #{length(plan.steps_to_run)} step(s) to run"
    )

    case ops.spawn.(boot) do
      {:ok, vm} ->
        vm_id = Map.fetch!(vm, :id)

        try do
          case run_steps(ops, vm_id, plan.steps_to_run, prefix, exec_timeout) do
            {:ok, built} -> {:ok, finalize(plan, release_snapshot, built)}
            {:error, _} = err -> err
          end
        after
          # Build-then-promote: the ephemeral VM is never a service VM.
          discard_vm(ops, vm_id)
        end

      {:error, reason} ->
        {:error, {:spawn_failed, reason}}
    end
  end

  # Run each remaining step in order: exec the command, then snapshot the result
  # to the layer's content-addressed name. Aborts on the first failure, returning
  # the layers built so far so the caller can see partial progress.
  defp run_steps(ops, vm_id, steps_to_run, prefix, exec_timeout) do
    # `skip_verify` is applied ONLY to the final layer's snapshot. Intermediate
    # layers must keep the post-snapshot guest health-verify: run_steps snapshots
    # the SAME running VM and keeps exec-ing it for the next step, so a guest that
    # the snapshot's pause/resume left wedged (mjolnir-8ie) must surface loudly
    # *now* rather than as a baffling exec failure on the next step. The final
    # layer has no successor exec and the ephemeral VM is torn down immediately
    # after, so a post-snapshot guest hiccup there should not fail an otherwise
    # intact snapshot — the whole point of the cold/skip-verify mode.
    last_index = length(steps_to_run) - 1

    steps_to_run
    |> Enum.with_index()
    |> Enum.reduce_while({:ok, []}, fn {step, index}, {:ok, built} ->
      snapshot_name = prefix <> step.cache_key
      snapshot_opts = if index == last_index, do: [skip_verify: true], else: []

      with {:ok, _out} <- ops.exec.(vm_id, step.command, timeout: exec_timeout),
           {:ok, _meta} <- ops.snapshot.(vm_id, snapshot_name, snapshot_opts),
           {:ok, _meta} <-
             ops.update_snapshot_metadata.(snapshot_name, %{
               "deploy_parent_id" => step.parent_id,
               "deploy_command_digest" => step.command_digest,
               "deploy_input_digest" => step.input_digest
             }) do
        {:cont, {:ok, [step.cache_key | built]}}
      else
        {:error, reason} ->
          Logger.error("Deploy.Builder: step #{inspect(step.command)} failed: #{inspect(reason)}")

          # Capture the guest's side of the story BEFORE run_build's `after`
          # clause discards the VM. The serial console is the only place the
          # guest KERNEL speaks, and without it an OOM-killed build and a
          # genuinely broken command are indistinguishable — both arrive as
          # {:vsock_unavailable, ...}. See Mjolnir.Deploy.Diagnostics.
          diag = capture_diagnostics(ops, vm_id, step.command, reason)

          {:halt, {:error, {:step_failed, step.command, reason, Enum.reverse(built), diag}}}
      end
    end)
    |> case do
      {:ok, built} -> {:ok, Enum.reverse(built)}
      other -> other
    end
  end

  # Never lets a diagnostics problem mask the build failure that triggered it:
  # a missing serial log, a full disk, an unwritable state dir — all of those
  # must still leave the caller with the original {:step_failed, ...}.
  defp capture_diagnostics(ops, vm_id, command, reason) do
    case ops.diagnostics.(vm_id, command: command, reason: reason) do
      {:ok, capture} ->
        Logger.error("Deploy.Builder: #{Mjolnir.Deploy.Diagnostics.summarize(capture)}")
        %{diagnostics_dir: capture.dir, highlights: capture.highlights}

      {:error, _} ->
        %{diagnostics_dir: nil, highlights: []}
    end
  rescue
    e ->
      Logger.warning("Deploy.Builder: diagnostics capture raised: #{Exception.message(e)}")
      %{diagnostics_dir: nil, highlights: []}
  end

  # VM.stop deletes the row only when the GenServer is still :running and the
  # stop is :normal. Three leak paths leave the row (and the @vms subvolume):
  # the hypervisor already exited, so stop is :not_found; a wedged :infinity
  # exec makes stop time out, force-kill, and return :ok while terminate
  # preserves the rootfs; the BEAM dies before this `after` runs and Reconcile
  # later sees a :running row. The build has already promoted its layers to
  # deploy-* snapshots, so this subvolume is not a desk. Trash it and delete
  # the row. :never on the spawn is what stops a row this purge misses from
  # being resumed; it does not delete the disk.
  defp discard_vm(ops, vm_id) do
    case ops.stop.(vm_id) do
      :ok ->
        :ok

      {:error, reason} ->
        # Teardown failure must not mask the build outcome; log and move on.
        Logger.warning("Deploy.Builder: failed to discard build VM #{vm_id}: #{inspect(reason)}")
    end

    _ = await_stopped(ops, vm_id)
    _ = purge_preserved_record(ops, vm_id)
    :ok
  end

  defp await_stopped(ops, vm_id) do
    ops.await_stopped.(vm_id)
  rescue
    e ->
      Logger.warning(
        "Deploy.Builder: wait for build VM #{vm_id} to exit raised: #{Exception.message(e)}"
      )

      :ok
  end

  # Bound the wait so a GenServer that never deregisters cannot pin the deploy.
  # Same budget as VM.stop. Already-gone is the common case and returns at once.
  defp await_vm_stopped(vm_id) do
    timeout = Application.get_env(:mjolnir, :vm_stop_timeout_ms, 10_000)
    deadline = System.monotonic_time(:millisecond) + timeout
    poll_until_stopped(vm_id, deadline)
  end

  defp poll_until_stopped(vm_id, deadline) do
    case Mjolnir.VM.status(vm_id) do
      {:error, :not_found} ->
        :ok

      _ ->
        if System.monotonic_time(:millisecond) >= deadline do
          Logger.warning("Deploy.Builder: build VM #{vm_id} still registered after stop")
          :ok
        else
          Process.sleep(50)
          poll_until_stopped(vm_id, deadline)
        end
    end
  end

  defp purge_preserved_record(ops, vm_id) do
    case ops.get_record.(vm_id) do
      {:ok, record} ->
        trash_preserved_rootfs(ops, vm_id, record)

      :not_found ->
        :ok

      other ->
        Logger.warning(
          "Deploy.Builder: could not read record for build VM #{vm_id}: #{inspect(other)}"
        )

        :ok
    end
  rescue
    e ->
      Logger.warning("Deploy.Builder: purge of build VM #{vm_id} raised: #{Exception.message(e)}")

      :ok
  end

  defp trash_preserved_rootfs(ops, vm_id, record) do
    case preserved_rootfs(record) do
      {:ok, path} ->
        case ops.trash_subvolume.(path, []) do
          :ok ->
            delete_preserved_record(ops, vm_id)

          {:ok, _dest} ->
            delete_preserved_record(ops, vm_id)

          other ->
            # Leave the row. Deleting it would orphan a subvolume nothing lists.
            Logger.warning(
              "Deploy.Builder: build VM #{vm_id} rootfs stayed at #{path}: #{inspect(other)}"
            )

            :ok
        end

      :error ->
        Logger.warning("Deploy.Builder: build VM #{vm_id} record has no uuid; row kept")
        :ok
    end
  end

  defp delete_preserved_record(ops, vm_id) do
    case ops.delete_record.(vm_id) do
      :ok ->
        :ok

      other ->
        Logger.warning(
          "Deploy.Builder: failed to delete preserved record for build VM #{vm_id}: #{inspect(other)}"
        )

        :ok
    end
  end

  # No resume sidecar. deploy-* snapshots already hold the layers. A sidecar
  # copied from the :running record would let `mj trash restore` hand the
  # builder back to Reconcile.
  defp preserved_rootfs(%{uuid: uuid}) when is_binary(uuid) do
    {:ok, Mjolnir.Reconcile.rootfs_path(uuid)}
  end

  defp preserved_rootfs(_), do: :error

  # --- planning helpers ------------------------------------------------------

  defp log_cache_plan(plan) do
    Logger.info("Deploy.Builder: #{plan.cache_hits} hit / #{plan.cache_misses} miss")

    plan.layers
    |> Enum.with_index(1)
    |> Enum.each(fn
      {%{status: :hit}, index} ->
        Logger.info("Deploy.Builder: layer #{index}: hit")

      {%{status: :miss, miss_reason: reason}, index} ->
        Logger.info("Deploy.Builder: layer #{index}: miss (#{reason})")
    end)
  end

  # The boot map for the ephemeral build VM: spawn from the base image when the
  # plan resumes at the base, otherwise reflink-clone the deepest cached layer.
  defp boot_opts(plan, base_layer_id, base_image, prefix, spawn_opts) do
    base =
      if plan.resume_from == base_layer_id do
        %{base_image: base_image}
      else
        %{snapshot: prefix <> plan.resume_from}
      end

    Map.merge(base, Map.new(spawn_opts))
  end

  # The snapshot to spawn the eventual service VM from. When there are no steps
  # the release is the base image itself; otherwise it is the final layer.
  defp release_snapshot_name(plan, base_layer_id, base_image, prefix) do
    if plan.release_layer_id == base_layer_id do
      base_image
    else
      prefix <> plan.release_layer_id
    end
  end

  defp existing_layer_ids(ops, prefix) do
    case ops.list_snapshots.() do
      {:ok, snapshots} ->
        ids =
          snapshots
          |> Enum.filter(&String.starts_with?(snapshot_name(&1), prefix))
          |> Map.new(fn metadata ->
            {String.replace_prefix(snapshot_name(metadata), prefix, ""), metadata}
          end)

        {:ok, ids}

      {:error, reason} ->
        {:error, {:list_snapshots_failed, reason}}
    end
  end

  # Snapshot metadata maps come back with atom keys from BTRFS.list_snapshots/0;
  # tolerate string keys too so fakes/JSON round-trips don't need atomizing.
  defp snapshot_name(%{name: name}) when is_binary(name), do: name
  defp snapshot_name(%{"name" => name}) when is_binary(name), do: name

  defp finalize(plan, release_snapshot, built) do
    %{
      release_layer_id: plan.release_layer_id,
      release_snapshot: release_snapshot,
      plan: plan,
      built: built,
      cache_hits: plan.cache_hits,
      cache_misses: plan.cache_misses
    }
  end

  # --- default (server-gated) effect seam ------------------------------------

  defp default_ops do
    %{
      list_snapshots: &Mjolnir.BTRFS.list_snapshots/0,
      spawn: &Mjolnir.VM.spawn/1,
      exec: &Mjolnir.VM.exec/3,
      snapshot: &Mjolnir.VM.snapshot/3,
      update_snapshot_metadata: &Mjolnir.BTRFS.update_snapshot_metadata/2,
      stop: &Mjolnir.VM.stop/1,
      get_record: &Mjolnir.StateStore.get/1,
      trash_subvolume: &Mjolnir.BTRFS.trash_subvolume/2,
      delete_record: &Mjolnir.StateStore.delete/1,
      await_stopped: &await_vm_stopped/1,
      diagnostics: &Mjolnir.Deploy.Diagnostics.capture/2,
      release_root: &default_release_root/1,
      pack: &default_pack/5,
      image_map_get: &default_image_map_get/1,
      image_map_put: &default_image_map_put/2,
      image_exists?: &File.regular?/1
    }
  end
end
