defmodule Mjolnir.Hypervisor.CloudHypervisor do
  @moduledoc """
  Cloud Hypervisor backend implementation.

  Implements the `Mjolnir.Hypervisor` behaviour for Cloud Hypervisor v54.0.

  Cloud Hypervisor is a modern, lightweight VMM built in Rust, focused on
  running cloud workloads with minimal overhead. It supports virtio-vsock
  for host-guest communication, virtio-fs for shared filesystem access,
  and provides a REST API over Unix sockets.

  Pinned to Cloud Hypervisor v54.0.
  """

  @behaviour Mjolnir.Hypervisor

  require Logger

  alias Mjolnir.CloudHypervisor.{Client, Config}

  @impl true
  def start_vm(config) do
    ch_bin = Application.get_env(:mjolnir, :cloud_hypervisor_bin, "cloud-hypervisor")
    socket_path = config.socket_path
    vm_id = config.vm_id

    args = [
      "--api-socket",
      socket_path,
      "--log-file",
      Path.join(Path.dirname(socket_path), "cloud-hypervisor-#{vm_id}.log")
    ]

    Mjolnir.VmmScope.start(vm_id, [ch_bin | args], Map.get(config, :virtiofs_daemons, []))
  end

  @impl true
  def configure_vm(socket_path, %{guest_kind: kind} = config)
      when kind in [:unikernel, :bun_microkernel] do
    known_keys = Config.__struct__() |> Map.keys() |> MapSet.new()
    filtered = Map.filter(config, fn {k, _v} -> MapSet.member?(known_keys, k) end)
    ch_config = struct!(Config, filtered)
    payload = Config.vm_create_payload(ch_config, nil)

    with :ok <- validate_kernel(config, payload), do: Client.create_vm(socket_path, payload)
  end

  def configure_vm(socket_path, config) do
    # Use initramfs if configured (two-phase boot: initramfs → virtiofs rootfs)
    # Boot args must omit root=/rootfstype= when initramfs handles mounting (TC6)
    config =
      if initramfs_path = Application.get_env(:mjolnir, :initramfs_path) do
        Map.merge(config, %{
          initramfs_path: initramfs_path,
          boot_args: "console=ttyS0 reboot=k panic=1 rw"
        })
      else
        config
      end

    # Build the full vm.create payload, filtering to known Config fields
    known_keys = Config.__struct__() |> Map.keys() |> MapSet.new()
    filtered = Map.filter(config, fn {k, _v} -> MapSet.member?(known_keys, k) end)
    ch_config = struct!(Config, filtered)
    socket_dir = Path.dirname(socket_path)
    vsock_path = vsock_path(socket_dir, ch_config.vm_id)
    payload = Config.vm_create_payload(ch_config, vsock_path)

    # Single API call to create the VM with full configuration
    case Client.create_vm(socket_path, payload) do
      :ok ->
        Logger.debug("Cloud Hypervisor VM created: #{config.vm_id}")
        :ok

      {:error, reason} ->
        Logger.error("Cloud Hypervisor vm.create failed: #{inspect(reason)}")
        {:error, reason}
    end
  end

  defp validate_kernel(%{guest_kind: :bun_microkernel, kernel_sha256: sha} = config, payload)
       when is_binary(sha) do
    script = Application.app_dir(:mjolnir, "priv/bun_kernel_check.py")
    root = Path.dirname(Mjolnir.BunMicrokernel.Catalog.base_dir())
    args = ["-I", "-B", script, root, config.guest_pin, sha, Jason.encode!(payload)]

    case System.cmd("python3", args, stderr_to_stdout: true) do
      {_, 0} -> :ok
      {reason, _} -> {:error, {:invalid_kernel_pin, String.trim(reason)}}
    end
  end

  defp validate_kernel(_, _), do: :ok

  @impl true
  def start_instance(socket_path) do
    Client.boot_vm(socket_path)
  end

  @impl true
  def pause_instance(socket_path) do
    Client.pause_vm(socket_path)
  end

  @impl true
  def resume_instance(socket_path) do
    Client.resume_vm(socket_path)
  end

  @impl true
  def stop_instance(socket_path) do
    with :ok <- Client.shutdown_vm(socket_path),
         :ok <- Client.delete_vm(socket_path) do
      :ok
    else
      {:error, reason} ->
        Logger.warning("Cloud Hypervisor shutdown/delete failed: #{inspect(reason)}")
        {:error, reason}
    end
  end

  @impl true
  def cleanup(state) do
    # IMPORTANT: Logger is async and may drop messages late in BEAM shutdown.
    # These IO.puts-to-stderr writes are synchronous and land in journald
    # directly via systemd's StandardError=journal. Timing markers let us
    # diagnose shutdown hangs (see docs/plans/durability.md followups).
    mark = fn label ->
      Logger.warning(
        "[ch-cleanup] #{state.id || "?"} #{label} @ #{System.monotonic_time(:millisecond)}"
      )
    end

    mark.("start")

    # NOTE: `state` is a `%Mjolnir.VM{}` struct. Use dot syntax for field
    # access. `state[:key]` would raise ArgumentError because structs don't
    # implement the Access behaviour, and that error would be silently eaten
    # by the `rescue _ -> :ok` in `Mjolnir.VM.cleanup/2` — which is exactly
    # what made cleanup a silent no-op and prod shutdowns hang for 30s
    # until systemd SIGKILL. See docs/plans/durability.md.

    # Stop persistent vsock connection. When the hypervisor dies (crash or a
    # deliberate kill for `mj reboot`), the vsock connection GenServer often
    # exits first — so `GenServer.stop` on it would exit `:noproc` and, since
    # that's an exit (not a rescuable exception), crash `terminate/2` BEFORE the
    # TAP is removed, leaving a stale `mj-*` device that fails the next boot with
    # "Device or resource busy" (mjolnir-l4i). Guard + catch so cleanup always
    # proceeds to the TAP/socket teardown below.
    if state.vsock_conn && Process.alive?(state.vsock_conn) do
      mark.("vsock_conn stop begin")

      try do
        GenServer.stop(state.vsock_conn, :normal, 5000)
        mark.("vsock_conn stopped")
      catch
        :exit, reason -> mark.("vsock_conn stop skipped: #{inspect(reason)}")
      end
    end

    # Exact Slice= is checked inside stop. A missing systemctl or a unit
    # this BEAM does not own must not abort TAP and socket teardown.
    case Mjolnir.VmmScope.stop(state.id) do
      :ok ->
        :ok

      error ->
        Logger.warning("[ch-cleanup] #{state.id} scope stop: #{inspect(error)}")
    end

    Mjolnir.VmmScope.detach(state.hypervisor_port)
    extra_ports = state.extra_virtiofsd_ports || []

    # Clean up virtiofsd socket
    if state.id do
      mark.("virtiofsd socket rm begin")
      socket_dir = Application.get_env(:mjolnir, :socket_dir)
      virtiofsd_socket = Mjolnir.VirtioFS.socket_path(socket_dir, state.id)
      Mjolnir.VirtioFS.cleanup(virtiofsd_socket)

      # Clean up extra virtiofsd sockets
      Enum.each(extra_ports, fn {_tag, _port, sock} ->
        Mjolnir.VirtioFS.cleanup(sock)
      end)

      mark.("virtiofsd socket rm done")
    end

    # Remove TAP interface and route
    if state.net_config do
      mark.("TAP delete begin")

      try do
        Mjolnir.Network.delete_tap(state.net_config.tap_name, state.net_config.guest_ip)
        mark.("TAP deleted")
      rescue
        e ->
          Logger.warning("TAP cleanup failed for #{state.id}: #{inspect(e)}")
          mark.("TAP cleanup raised")
      end
    end

    # Remove socket files
    if state.socket_path, do: File.rm(state.socket_path)
    if state.vsock_path, do: File.rm(state.vsock_path)

    # Remove PTY link and Cloud Hypervisor log file
    if state.id do
      socket_dir = Application.get_env(:mjolnir, :socket_dir, "/tmp/mjolnir")
      File.rm(Path.join(socket_dir, "pty-#{state.id}"))
      File.rm(Path.join(socket_dir, "cloud-hypervisor-#{state.id}.log"))
    end

    # Soft-delete rootfs subvolume (skipped when state.rootfs_path is nil — the
    # preserve-for-reconcile signal set by Mjolnir.VM.cleanup/2). We trash
    # rather than hard-delete so even an intended teardown is recoverable from
    # @trash for the retention window; the reaper reclaims it later.
    if state.rootfs_path do
      mark.("subvolume trash begin")

      try do
        Mjolnir.BTRFS.trash_subvolume(state.rootfs_path)
        mark.("subvolume trashed")
      rescue
        e ->
          Logger.warning("Rootfs subvolume cleanup failed: #{inspect(e)}")
          mark.("subvolume trash raised")
      end
    end

    mark.("done")
    :ok
  rescue
    e ->
      Logger.warning("Cleanup error for VM #{state.id}: #{inspect(e)}")
      :ok
  end

  @impl true
  def vsock_path(socket_dir, vm_id) do
    # Cloud Hypervisor convention: {socket_dir}/{vm_id}_vsock
    Path.join(socket_dir, "#{vm_id}_vsock")
  end

  @impl true
  def process_name do
    "cloud-hypervisor"
  end
end
