defmodule Mjolnir.BunMicrokernel.KvmIntegrationTest do
  @moduledoc """
  Real Cloud Hypervisor boots of kind bun_microkernel. Root, KVM and
  systemd are required; run with `--include integration`.

  `MJ_BUN_TEST_IMAGE` is a packed ext4 image whose `/init` supports
  `MJ_ENV=vsock`, with `/app/server.js` (answers `GET /` with
  `{digest, keys}` over its non-system env and `GET /exit` with exit 3, on
  port 3000) and `/app/fail.js` (exits 1). `MJ_BUN_TEST_CMDLINE` is the
  pin command line (defaults to bun-microkernel's). Without the image the
  module is skipped. Set MJ_BUN_TEST_PIN to an immutable catalog pin to
  exercise its recorded kernel and command line. MJ_BUN_TEST_ROOT can
  select a disposable btrfs catalog for this run.
  """
  use ExUnit.Case, async: false

  alias Mjolnir.BunMicrokernel.{Boot, EnvEscrow, EnvFrame, EnvHandoff}
  alias Mjolnir.{StateStore, VM, VmmScope}

  @moduletag :integration
  @moduletag :bun_microkernel_kvm
  @moduletag timeout: 300_000

  @image System.get_env("MJ_BUN_TEST_IMAGE", "")
  if @image == "", do: @moduletag(:skip)

  @cmdline System.get_env("MJ_BUN_TEST_CMDLINE") ||
             "console=ttyS0 reboot=k panic=1 quiet root=/dev/pmem0 rw rootfstype=ext4 " <>
               "rootflags=dax init=/init initcall_blacklist=jent_mod_init,loop_init," <>
               "nvme_core_init,virtio_rng_driver_init,init_acpi_pm_clocksource," <>
               "param_sysfs_builtin_init,svm_init,vmx_init,brd_init"

  @owner "KvmOwner1"
  @secret "kvm-secret-#{System.unique_integer([:positive])}"

  setup do
    tmp = Path.join(System.tmp_dir!(), "mj-bunkvm-#{System.unique_integer([:positive])}")
    File.mkdir_p!(tmp)

    saved =
      for k <- [:bun_env_escrow_dir, :deploy_secrets_dir, :bun_microkernel_stable_ms, :btrfs_root],
          do: {k, Application.get_env(:mjolnir, k)}

    if root = System.get_env("MJ_BUN_TEST_ROOT"),
      do: Application.put_env(:mjolnir, :btrfs_root, root)

    Application.put_env(:mjolnir, :bun_env_escrow_dir, Path.join(tmp, "escrow"))
    Application.put_env(:mjolnir, :deploy_secrets_dir, Path.join(tmp, "secrets"))

    on_exit(fn ->
      for {k, v} <- saved,
          do:
            if(v == nil,
              do: Application.delete_env(:mjolnir, k),
              else: Application.put_env(:mjolnir, k, v)
            )

      File.rm_rf(tmp)
    end)

    {:ok, tmp: tmp}
  end

  defp spawn_opts(source, extra \\ %{}) do
    {name, line} =
      if pin = System.get_env("MJ_BUN_TEST_PIN") do
        {:ok, %{pin: ^pin, cmdline: line}} = Mjolnir.BunMicrokernel.Catalog.resolve(pin, nil)
        {pin, line}
      else
        {"bun-microkernel-test", @cmdline}
      end

    Map.merge(
      %{
        kind: :bun_microkernel,
        image_path: @image,
        guest_pin: name,
        boot_cmdline: line,
        entry: "server.js",
        port: 3000,
        env_source: source
      },
      extra
    )
  end

  defp get(ip, path) do
    {:ok, addr} = :inet.parse_ipv4_address(String.to_charlist(ip))
    {:ok, s} = :gen_tcp.connect(addr, 3000, [:binary, active: false], 2_000)
    :ok = :gen_tcp.send(s, "GET #{path} HTTP/1.0\r\nHost: g\r\n\r\n")
    body = recv_all(s, "")
    :gen_tcp.close(s)
    [_head, json] = String.split(body, "\r\n\r\n", parts: 2)
    json
  end

  defp recv_all(s, acc) do
    case :gen_tcp.recv(s, 0, 5_000) do
      {:ok, data} -> recv_all(s, acc <> data)
      {:error, :closed} -> acc
    end
  end

  defp digest(env) do
    pairs = env |> Enum.sort() |> Enum.map(fn {k, v} -> [k, v] end)
    :crypto.hash(:sha256, Jason.encode!(pairs)) |> Base.encode16(case: :lower)
  end

  defp wait_until(fun, ms \\ 30_000) do
    deadline = System.monotonic_time(:millisecond) + ms

    Stream.repeatedly(fn ->
      cond do
        fun.() -> :ok
        System.monotonic_time(:millisecond) > deadline -> :timeout
        true -> Process.sleep(100) && nil
      end
    end)
    |> Enum.find(& &1)
  end

  defp scope_pids(id) do
    {out, _} = System.cmd("systemctl", ["show", VmmScope.scope_name(id), "-p", "ControlGroup"])
    "ControlGroup=" <> cg = String.trim(out)

    case File.read("/sys/fs/cgroup" <> cg <> "/cgroup.procs") do
      {:ok, procs} -> procs |> String.split() |> Enum.map(&String.to_integer/1)
      _ -> []
    end
  end

  defp ch_pid(id) do
    Enum.find(scope_pids(id), fn pid ->
      {real, 0} = System.cmd("realpath", [Application.get_env(:mjolnir, :cloud_hypervisor_bin)])
      File.read_link("/proc/#{pid}/exe") == {:ok, String.trim(real)}
    end)
  end

  test "static env: exact delivery, value-free state, image unchanged, clean teardown", ctx do
    env = %{"API_KEY" => @secret, "MULTI" => "a\nb=c", "EMPTY" => ""}
    image_hash = :crypto.hash(:sha256, File.read!(@image))
    t0 = System.monotonic_time(:millisecond)

    assert {:ok, vm} = VM.spawn(spawn_opts({:static, @owner, env}))
    ready_ms = System.monotonic_time(:millisecond) - t0
    IO.puts("\n[bunkvm] spawn to ready: #{ready_ms} ms")

    reply = Jason.decode!(get(vm.net_config.guest_ip, "/"))
    assert reply["kind"] == "bun-microkernel"
    assert reply["digest"] == digest(env)
    assert reply["keys"] == Enum.sort(["BUN_APP", "HOME", "PATH" | Map.keys(env)])

    # No rootfs clone, no virtiofsd, and the listener is gone.
    socket_dir = Application.get_env(:mjolnir, :socket_dir)
    refute File.exists?(Mjolnir.Reconcile.rootfs_path(vm.id))
    refute Enum.any?(scope_pids(vm.id), &(File.read!("/proc/#{&1}/comm") =~ "virtiofsd"))
    refute File.exists?(Boot.listen_path(Boot.vsock_path(socket_dir, vm.id)))
    assert vm.config.mem_size_mib == 128

    # The value is in no persistent state, argv, serial or record.
    {:ok, record} = StateStore.get(vm.id)
    json = StateStore.Record.to_json(record)
    refute json =~ @secret
    assert record.spawn_config["kind"] == "bun-microkernel"
    assert record.spawn_config["env_phase"] == "ready"
    pid = ch_pid(vm.id)
    assert is_integer(pid)
    refute File.read!("/proc/#{pid}/cmdline") =~ @secret
    refute File.read!(Boot.serial_path(socket_dir, vm.id)) =~ @secret
    [{vm_pid, _}] = Registry.lookup(Mjolnir.VMRegistry, vm.id)
    refute inspect(:sys.get_state(vm_pid), limit: :infinity) =~ @secret

    # Records: 0600 in 0700.
    ref = record.spawn_config["env_ref"]
    path = EnvEscrow.record_path(@owner, ref)
    assert Bitwise.band(File.stat!(path).mode, 0o777) == 0o600
    assert Bitwise.band(File.stat!(Path.dirname(path)).mode, 0o777) == 0o700

    assert {:error, :unsupported_guest_kind} = VM.exec(vm.id, "id")
    assert {:error, :unsupported_guest_kind} = VM.snapshot(vm.id, "nope")

    :ok = VM.stop(vm.id)
    assert :ok = wait_until(fn -> VmmScope.liveness(vm.id) == :gone end)
    assert :crypto.hash(:sha256, File.read!(@image)) == image_hash
    assert StateStore.get(vm.id) == :not_found
    refute File.exists?(path)
    refute File.exists?(Boot.private_dir(socket_dir, vm.id))
    refute File.exists?(Boot.serial_path(socket_dir, vm.id))
    {links, _} = System.cmd("ip", ["-o", "link"])
    refute links =~ Mjolnir.Network.tap_name(vm.id)
    _ = ctx
  end

  test "the empty environment boots", _ctx do
    assert {:ok, vm} = VM.spawn(spawn_opts({:static, @owner, %{}}, %{vcpus: 2}))

    if pin = System.get_env("MJ_BUN_TEST_PIN") do
      {:ok, %{kernel_sha256: sha}} = Mjolnir.BunMicrokernel.Catalog.resolve(pin, nil)
      assert is_binary(sha)
      assert {:ok, record} = StateStore.get(vm.id)
      assert record.spawn_config["kernel_sha256"] == sha

      assert vm.config.kernel_path
             |> File.read!()
             |> then(&:crypto.hash(:sha256, &1))
             |> Base.encode16(case: :lower) == sha
    end

    reply = Jason.decode!(get(vm.net_config.guest_ip, "/"))
    assert reply["keys"] == ["BUN_APP", "HOME", "PATH"]
    :ok = VM.stop(vm.id)
  end

  test "two VMs at once each get only their own environment", _ctx do
    tasks =
      for n <- 1..2 do
        Task.async(fn -> {n, VM.spawn(spawn_opts({:static, @owner, %{"WHO" => "vm#{n}"}}))} end)
      end

    results = Task.await_many(tasks, 90_000)

    for {n, {:ok, vm}} <- results do
      assert Jason.decode!(get(vm.net_config.guest_ip, "/"))["digest"] ==
               digest(%{"WHO" => "vm#{n}"})

      :ok = VM.stop(vm.id)
    end

    assert length(results) == 2
  end

  test "an app that exits before listening fails with its serial tail and leaves nothing", _ctx do
    assert {:error, {:not_ready, :guest_exit, %{vm_id: id, exit_code: 1, serial_tail: tail}}} =
             VM.spawn(spawn_opts({:static, @owner, %{"K" => @secret}}, %{entry: "fail.js"}))

    assert tail =~ "bun-microkernel: exit 1"
    refute tail =~ @secret
    assert :ok = wait_until(fn -> VmmScope.liveness(id) == :gone end)
    assert StateStore.get(id) == :not_found
    assert File.ls!(Path.join(EnvEscrow.dir(), EnvEscrow.owner_dir(@owner))) == []
  end

  test "deploy env: poweroff restarts as a new boot with rotated secrets; adoption never re-arms",
       ctx do
    Application.put_env(:mjolnir, :bun_microkernel_stable_ms, 0)
    secrets = Path.join(ctx.tmp, "secrets")
    File.mkdir_p!(secrets)
    File.write!(Path.join(secrets, "kvm-app.json"), Jason.encode!(%{"S" => "A", "T" => "keep"}))

    {:ok, vm} =
      VM.spawn(spawn_opts({:deploy, @owner, "kvm-app", %{"T" => "target"}}))

    ip = vm.net_config.guest_ip
    assert Jason.decode!(get(ip, "/"))["digest"] == digest(%{"S" => "A", "T" => "target"})
    {:ok, rec1} = StateStore.get(vm.id)

    # Rotate, then make the app exit 3. The guest powers off.
    File.write!(Path.join(secrets, "kvm-app.json"), Jason.encode!(%{"S" => "B", "T" => "keep"}))
    _ = get(ip, "/exit")

    assert :ok =
             wait_until(fn ->
               match?({:ok, %{runtime: %{"last_exit_code" => 3}}}, StateStore.get(vm.id)) and
                 VM.status(vm.id) != :running
             end)

    # Reconcile boots it again from the recorded image: a new boot.
    assert :ok =
             wait_until(
               fn ->
                 _ = Mjolnir.Reconcile.run()

                 match?({:ok, %{spawn_config: %{"env_phase" => "ready"}}}, StateStore.get(vm.id)) and
                   VM.status(vm.id) == :running
               end,
               60_000
             )

    {:ok, rec2} = StateStore.get(vm.id)
    assert rec2.spawn_config["env_ref"] != rec1.spawn_config["env_ref"]
    assert rec2.runtime["last_exit_code"] == 3
    assert Jason.decode!(get(ip, "/"))["digest"] == digest(%{"S" => "B", "T" => "target"})
    refute File.exists?(EnvEscrow.record_path(@owner, rec1.spawn_config["env_ref"]))

    # Controller restart: the VM process goes away without stopping the
    # VMM, then a new process adopts it. Delivery is never re-armed.
    [{pid, _}] = Registry.lookup(Mjolnir.VMRegistry, vm.id)
    before_pid = ch_pid(vm.id)
    ref = Process.monitor(pid)
    :ok = DynamicSupervisor.terminate_child(Mjolnir.VMSupervisor, pid)
    assert_receive {:DOWN, ^ref, _, _, _}, 10_000
    assert VmmScope.liveness(vm.id) == :active

    {:ok, record} = StateStore.get(vm.id)
    assert {:ok, adopted} = VM.adopt(record)
    assert adopted.state == :running
    socket_dir = Application.get_env(:mjolnir, :socket_dir)
    refute File.exists?(Boot.listen_path(Boot.vsock_path(socket_dir, vm.id)))
    assert ch_pid(vm.id) == before_pid
    assert Jason.decode!(get(ip, "/"))["digest"] == digest(%{"S" => "B", "T" => "target"})

    :ok = VM.stop(vm.id)
    assert :ok = wait_until(fn -> VmmScope.liveness(vm.id) == :gone end)
  end

  test "an unfinished handoff retries the recorded snapshot after the old VMM is gone", ctx do
    secrets = Path.join(ctx.tmp, "secrets")
    File.mkdir_p!(secrets)
    File.write!(Path.join(secrets, "retry-app.json"), Jason.encode!(%{"S" => "A"}))
    {:ok, vm} = VM.spawn(spawn_opts({:deploy, @owner, "retry-app", %{}}))
    ip = vm.net_config.guest_ip

    # Pretend the handoff never finished: phase back to "armed", then the
    # VMM dies. Secrets rotate meanwhile.
    {:ok, rec} = StateStore.get(vm.id)
    armed = put_in(rec.spawn_config["env_phase"], "armed")
    [{pid, _}] = Registry.lookup(Mjolnir.VMRegistry, vm.id)
    ref = Process.monitor(pid)
    :ok = DynamicSupervisor.terminate_child(Mjolnir.VMSupervisor, pid)
    assert_receive {:DOWN, ^ref, _, _, _}, 10_000
    File.write!(Path.join(secrets, "retry-app.json"), Jason.encode!(%{"S" => "B"}))
    :ok = StateStore.put(armed)
    :ok = VmmScope.stop(vm.id)

    # Health.Monitor's Reconcile may get there first; either way it is a
    # retry of the armed record.
    case VM.resume(armed) do
      {:ok, _} -> :ok
      {:error, {:already_started, _}} -> :ok
    end

    assert :ok = wait_until(fn -> VM.status(vm.id) == :running end, 60_000)
    {:ok, rec2} = StateStore.get(vm.id)
    assert rec2.spawn_config["env_ref"] == rec.spawn_config["env_ref"]
    assert Jason.decode!(get(ip, "/"))["digest"] == digest(%{"S" => "A"})

    :ok = VM.stop(vm.id)
  end

  test "real VMM identity: the API peer is cloud-hypervisor in the scope, not the wrapper", ctx do
    id = Mjolnir.VmId.generate()
    socket_dir = Path.join(ctx.tmp, "sock")
    File.mkdir_p!(socket_dir)
    api = Path.join(socket_dir, "#{id}.sock")
    dir = Boot.private_dir(socket_dir, id)
    :ok = Boot.reset_private_dir(dir)
    listen = Boot.listen_path(Boot.vsock_path(socket_dir, id))

    {:ok, port} =
      Mjolnir.Hypervisor.CloudHypervisor.start_vm(%{
        vm_id: id,
        socket_path: api,
        serial_path: Path.join(socket_dir, "serial"),
        virtiofs_daemons: []
      })

    on_exit(fn -> VmmScope.stop(id) end)
    {:os_pid, wrapper} = Port.info(port, :os_pid)
    assert :ok = wait_until(fn -> File.exists?(api) end, 5_000)
    {slice, _} = VmmScope.namespace()
    {:ok, frame} = EnvFrame.encode(%{"K" => "v"})

    {:ok, handle} =
      EnvHandoff.arm(
        api_socket: api,
        listen_path: listen,
        scope: VmmScope.scope_name(id),
        slice: slice,
        deadline_mono: System.monotonic_time(:millisecond) + 5_000,
        frame: frame
      )

    assert handle.pid == ch_pid(id)
    refute handle.pid == wrapper
    assert File.read_link!("/proc/#{handle.pid}/exe") =~ "cloud-hypervisor"

    # A wrong peer (this BEAM) is refused and the shot is still armed.
    {:ok, s} = :gen_tcp.connect({:local, listen}, 0, [:binary, active: false], 1_000)
    assert {:error, :closed} = :gen_tcp.recv(s, 0, 2_000)
    assert File.exists?(listen)

    # Wrong slice: refused before any bind.
    EnvHandoff.cancel(handle)

    assert {:error, {:env_handoff, :vmm_scope_mismatch}} =
             EnvHandoff.arm(
               api_socket: api,
               listen_path: listen,
               scope: VmmScope.scope_name(id),
               slice: "other-vms.slice",
               deadline_mono: System.monotonic_time(:millisecond) + 5_000,
               frame: frame
             )

    :ok = VmmScope.stop(id)

    try do
      Port.close(port)
    rescue
      ArgumentError -> :ok
    end
  end
end
