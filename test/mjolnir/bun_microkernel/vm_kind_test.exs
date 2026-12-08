defmodule Mjolnir.BunMicrokernel.VmKindTest do
  @moduledoc """
  `Mjolnir.VM` for kind bun_microkernel without KVM: spawn refusals, the
  persisted record, resume options, Linux-only operations, readiness,
  the Cloud Hypervisor payload, Reconcile's plan and redaction.
  """
  use ExUnit.Case, async: false

  alias Mjolnir.BunMicrokernel.{Boot, EnvEscrow}
  alias Mjolnir.CloudHypervisor.Config
  alias Mjolnir.StateStore.Record
  alias Mjolnir.VM

  @owner "OwnerVm"
  @secret "s3cr3t-never-shown"
  @cmdline "console=ttyS0 reboot=k panic=1 quiet root=/dev/pmem0 rw rootfstype=ext4 rootflags=dax init=/init"

  setup do
    tmp = Path.join(System.tmp_dir!(), "mj-vmkind-#{System.unique_integer([:positive])}")
    File.mkdir_p!(tmp)
    image = Path.join(tmp, String.duplicate("b", 64) <> ".ext4")
    File.write!(image, "img")
    escrow = Path.join(tmp, "escrow")
    old = Application.get_env(:mjolnir, :bun_env_escrow_dir)
    Application.put_env(:mjolnir, :bun_env_escrow_dir, escrow)

    on_exit(fn ->
      if old,
        do: Application.put_env(:mjolnir, :bun_env_escrow_dir, old),
        else: Application.delete_env(:mjolnir, :bun_env_escrow_dir)

      File.rm_rf(tmp)
    end)

    {:ok, tmp: tmp, image: image, escrow: escrow}
  end

  defp spawn_opts(ctx, extra \\ %{}) do
    Map.merge(
      %{
        kind: :bun_microkernel,
        image_path: ctx.image,
        guest_pin: "bun-microkernel-1.4.5-20261208",
        boot_cmdline: @cmdline,
        entry: "dist/server.js",
        port: 3000,
        env_source: {:static, @owner, %{"API_KEY" => @secret}}
      },
      extra
    )
  end

  defp escrow_files(ctx) do
    case File.ls(Path.join(ctx.escrow, @owner)) do
      {:ok, files} -> files
      _ -> []
    end
  end

  defp vm_struct(ctx) do
    {:ok, opts} = Boot.prepare_spawn(spawn_opts(ctx))
    {:ok, ref} = EnvEscrow.write_snapshot(@owner, %{"API_KEY" => @secret})

    %VM{
      id: "bunkindvm1",
      state: :running,
      enable_iroh: false,
      secrets_mode: :none,
      restart_policy: :always,
      owner_id: @owner,
      metadata: %{},
      net_config: %{tap_name: "mj-x", guest_ip: "10.201.0.9", guest_mac: "02:FC:00:00:00:01"},
      config: %{
        vm_id: "bunkindvm1",
        guest_kind: :bun_microkernel,
        vcpu_count: 1,
        mem_size_mib: 128,
        base_image: opts.base_image,
        image_path: opts.image_path,
        guest_pin: opts.guest_pin,
        boot_cmdline: opts.boot_cmdline,
        entry: opts.entry,
        port: opts.port,
        env_source: opts.env_source,
        env_ref: ref,
        env_phase: "ready",
        published_ports: []
      }
    }
  end

  describe "spawn refusals before a process starts" do
    test "memory below the floor", ctx do
      assert {:error, {:memory_below_floor, 32}} = VM.spawn(spawn_opts(ctx, %{memory_mb: 32}))
      assert escrow_files(ctx) == []
    end

    test "a reserved key", ctx do
      assert {:error, {:env_invalid, {:reserved_key, "PATH"}}} =
               VM.spawn(spawn_opts(ctx, %{env_source: {:static, @owner, %{"PATH" => "/x"}}}))

      assert escrow_files(ctx) == []
    end

    test "a missing image", ctx do
      assert {:error, :image_missing} =
               VM.spawn(spawn_opts(ctx, %{image_path: Path.join(ctx.tmp, "gone.ext4")}))
    end

    test "a refusal after the source is stored leaves no source behind", ctx do
      # Published ports outside the (unset) range are refused after prepare.
      assert {:error, _} =
               VM.spawn(spawn_opts(ctx, %{published_ports: [%{host_port: 1, guest_port: 1}]}))

      assert escrow_files(ctx) == []
    end
  end

  describe "record" do
    test "spawn_config is value-free and names the kind, image and references", ctx do
      record = VM.build_running_record(vm_struct(ctx))
      cfg = record.spawn_config

      assert cfg["kind"] == "bun-microkernel"
      assert cfg["image_path"] == ctx.image
      assert cfg["image_sha256"] == String.duplicate("b", 64)
      assert cfg["guest_pin"] == "bun-microkernel-1.4.5-20261208"
      assert cfg["entry"] == "dist/server.js"
      assert cfg["port"] == 3000
      assert cfg["memory_mb"] == 128
      assert "snap-" <> _ = cfg["env_ref"]
      assert %{"type" => "static", "owner" => @owner, "source" => "src-" <> _} = cfg["env_source"]
      refute Map.has_key?(cfg, "entity")

      json = Record.to_json(record)
      refute json =~ @secret
      refute json =~ "API_KEY"
    end

    test "resume options round-trip through JSON", ctx do
      {:ok, reread} =
        vm_struct(ctx) |> VM.build_running_record() |> Record.to_json() |> Record.from_json()

      opts = VM.resume_opts(reread)

      assert opts.kind == :bun_microkernel
      assert opts.image_path == ctx.image
      assert opts.boot_cmdline == @cmdline
      assert opts.port == 3000
      assert opts.env_phase == "ready"
      assert EnvEscrow.stored_source?(opts.env_source)
      assert {:ok, %{"API_KEY" => @secret}} = EnvEscrow.resolve(opts.env_source)
    end

    test "inspect of the VM struct shows no value", ctx do
      refute inspect(vm_struct(ctx), limit: :infinity) =~ @secret
    end
  end

  describe "Linux-only operations" do
    setup ctx do
      record = VM.build_running_record(vm_struct(ctx))
      :ok = Mjolnir.StateStore.put(record)
      on_exit(fn -> Mjolnir.StateStore.delete(record.uuid) end)
      {:ok, id: record.uuid}
    end

    test "exec, snapshot, connect and terminals refuse before any machinery", %{id: id} do
      assert {:error, :unsupported_guest_kind} = VM.exec(id, "uname -a")
      assert {:error, :unsupported_guest_kind} = VM.snapshot(id, "snap")
      assert {:error, :unsupported_guest_kind} = VM.get_ticket(id)
      assert {:error, :unsupported_guest_kind} = VM.await_pty(id, 10)
      assert {:error, :unsupported_guest_kind} = VM.terminal_open(id, "s")
      assert {:error, :unsupported_guest_kind} = VM.handle_done(id)
    end
  end

  describe "readiness" do
    defp wait(ctx, serial, opts) do
      VM.wait_for_microkernel(
        "vm1",
        "/nonexistent",
        "10.201.0.9",
        3000,
        serial,
        :fake_port,
        System.monotonic_time(:millisecond) + Keyword.get(opts, :budget, 2_000),
        Keyword.merge([alive?: fn _ -> true end], opts)
      )
      |> tap(fn _ -> ctx end)
    end

    test "ready needs the boot agent's pong and the app port", ctx do
      serial = Path.join(ctx.tmp, "s.log")
      File.write!(serial, "")
      {:ok, pings} = Agent.start_link(fn -> 0 end)

      ping = fn _ ->
        n = Agent.get_and_update(pings, &{&1, &1 + 1})
        if n < 2, do: {:error, :no_agent}, else: {:ok, :boot}
      end

      {:ok, conns} = Agent.start_link(fn -> 0 end)
      connect = fn "10.201.0.9", 3000 -> Agent.get_and_update(conns, &{&1 >= 2, &1 + 1}) end

      assert :ok = wait(ctx, serial, ping: ping, connect: connect)
      assert Agent.get(pings, & &1) == 3
    end

    test "an app that exits before listening fails with its exit line", ctx do
      serial = Path.join(ctx.tmp, "s.log")
      File.write!(serial, "boot\nerror: boom\nbun-microkernel: exit 1\n")

      assert {:error, {:not_ready, :guest_exit, %{vm_id: "vm1", exit_code: 1, serial_tail: tail}}} =
               wait(ctx, serial, ping: fn _ -> {:ok, :boot} end, connect: fn _, _ -> false end)

      assert tail =~ "bun-microkernel: exit 1"
    end

    test "a VMM that is gone fails at once", ctx do
      serial = Path.join(ctx.tmp, "s.log")
      File.write!(serial, "")

      assert {:error, {:not_ready, :guest_exit, _}} =
               wait(ctx, serial,
                 alive?: fn _ -> false end,
                 ping: fn _ -> {:error, :x} end,
                 connect: fn _, _ -> false end
               )
    end

    test "the deadline fails with the serial tail", ctx do
      serial = Path.join(ctx.tmp, "s.log")
      File.write!(serial, "listening on 3001\n")

      assert {:error,
              {:not_ready, :boot_timeout, %{serial_tail: "listening on 3001\n", exit_code: nil}}} =
               wait(ctx, serial,
                 budget: 150,
                 ping: fn _ -> {:ok, :boot} end,
                 connect: fn _, _ -> false end
               )
    end
  end

  describe "Cloud Hypervisor payload" do
    test "pmem root with discard_writes, vsock in the private dir, no virtio-fs" do
      config = %Config{
        vm_id: "v",
        kernel_path: "/var/lib/mjolnir/vmlinux-ch",
        rootfs_path: "",
        guest_kind: :bun_microkernel,
        vcpu_count: 1,
        mem_size_mib: 128,
        vsock_cid: 77,
        boot_args: "x ip=1 MJ_ENV=vsock BUN_APP=/app/a.js",
        pmem_path: "/img/abc.ext4",
        vsock_socket: "/tmp/mjolnir/v.bunmk/vsock",
        serial_log: "/tmp/mjolnir/v_serial.log",
        network_interface: %{
          tap_name: "mj-v",
          guest_mac: "02:FC:00:00:00:01",
          guest_ip: "10.201.0.2"
        }
      }

      payload = Config.vm_create_payload(config, nil)
      assert payload["pmem"] == [%{"file" => "/img/abc.ext4", "discard_writes" => true}]
      assert payload["vsock"] == %{"cid" => 77, "socket" => "/tmp/mjolnir/v.bunmk/vsock"}
      assert payload["memory"] == %{"size" => 128 * 1024 * 1024, "shared" => false}
      assert payload["serial"] == %{"mode" => "File", "file" => "/tmp/mjolnir/v_serial.log"}
      refute Map.has_key?(payload, "fs")
      assert [%{"tap" => "mj-v"}] = payload["net"]
      refute inspect(payload) =~ "core_scheduling"
    end
  end

  describe "Reconcile plan" do
    defp record(ctx, runtime \\ %{}, cfg \\ %{}) do
      %Record{} = base = VM.build_running_record(vm_struct(ctx))
      %{base | runtime: runtime, spawn_config: Map.merge(base.spawn_config, cfg)}
    end

    test "boots from the image; a missing image is a missing release artifact", ctx do
      r = record(ctx)
      assert [{:resume, ^r, path}] = Mjolnir.Reconcile.build_plan([r], %{r.uuid => :gone})
      assert path == ctx.image

      gone = record(ctx, %{}, %{"image_path" => Path.join(ctx.tmp, "gone.ext4")})
      assert [{:missing_image, _, _}] = Mjolnir.Reconcile.build_plan([gone], %{})
    end

    test "a live scope is adopted, never booted", ctx do
      r = record(ctx)
      assert [{:attach, ^r, _}] = Mjolnir.Reconcile.build_plan([r], %{r.uuid => :active})
    end

    test "restart_policy never is finalized", ctx do
      r = record(ctx, %{}, %{"restart_policy" => "never"})
      assert [{:finalize, _, _}] = Mjolnir.Reconcile.build_plan([r], %{})
    end

    test "a crash loop backs off exponentially", ctx do
      now = DateTime.utc_now()
      recent = DateTime.to_iso8601(DateTime.add(now, -3, :second))

      r1 = record(ctx, %{"resume_failures" => 1, "last_failure_at" => recent})
      assert [{:backoff, _, _}] = Mjolnir.Reconcile.build_plan([r1], %{}, now)

      assert [{:resume, _, _}] =
               Mjolnir.Reconcile.build_plan([r1], %{}, DateTime.add(now, 3, :second))

      r4 = record(ctx, %{"resume_failures" => 4, "last_failure_at" => recent})

      assert [{:backoff, _, _}] =
               Mjolnir.Reconcile.build_plan([r4], %{}, DateTime.add(now, 30, :second))

      assert [{:resume, _, _}] =
               Mjolnir.Reconcile.build_plan([r4], %{}, DateTime.add(now, 40, :second))
    end
  end
end
