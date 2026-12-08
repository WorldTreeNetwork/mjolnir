defmodule Mjolnir.BunMicrokernel.BootTest do
  use ExUnit.Case, async: false

  alias Mjolnir.BunMicrokernel.{Boot, EnvEscrow}

  @owner "OwnerA"
  @pin_cmdline "console=ttyS0 reboot=k panic=1 quiet root=/dev/pmem0 rw rootfstype=ext4 rootflags=dax init=/init initcall_blacklist=a,b"

  setup do
    tmp = Path.join(System.tmp_dir!(), "mj-boot-#{System.unique_integer([:positive])}")
    File.mkdir_p!(tmp)
    image = Path.join(tmp, String.duplicate("a", 64) <> ".ext4")
    File.write!(image, "img")
    old = Application.get_env(:mjolnir, :bun_env_escrow_dir)
    Application.put_env(:mjolnir, :bun_env_escrow_dir, Path.join(tmp, "escrow"))

    on_exit(fn ->
      if old,
        do: Application.put_env(:mjolnir, :bun_env_escrow_dir, old),
        else: Application.delete_env(:mjolnir, :bun_env_escrow_dir)

      File.rm_rf(tmp)
    end)

    {:ok, tmp: tmp, image: image}
  end

  defp opts(ctx, extra \\ %{}) do
    Map.merge(
      %{
        kind: :bun_microkernel,
        image_path: ctx.image,
        guest_pin: "bun-microkernel-1.4.5-20261208",
        boot_cmdline: @pin_cmdline,
        entry: "dist/server.js",
        port: 3000,
        env_source: {:static, @owner, %{"GREETING" => "hello\nworld"}}
      },
      extra
    )
  end

  describe "kind?/1" do
    test "accepts the three spellings and nothing else" do
      assert Boot.kind?(%{kind: :bun_microkernel})
      assert Boot.kind?(%{"kind" => "bun-microkernel"})
      assert Boot.kind?(%{kind: "bun_microkernel"})
      refute Boot.kind?(%{kind: :unikernel})
      refute Boot.kind?(%{})
    end
  end

  describe "prepare_spawn/1" do
    test "defaults: 128 MB, one vCPU, no iroh, value-free env source", ctx do
      assert {:ok, o} = Boot.prepare_spawn(opts(ctx))
      assert o.kind == :bun_microkernel
      assert o.memory_mb == 128
      assert o.vcpus == 1
      assert o.enable_iroh == false
      assert o.owner_id == @owner
      assert o.base_image == "bun-microkernel-1.4.5-20261208"
      assert %{"type" => "static", "owner" => @owner, "source" => "src-" <> _} = o.env_source
      refute inspect(o) =~ "hello"
      assert {:ok, %{"GREETING" => "hello\nworld"}} = EnvEscrow.resolve(o.env_source)
    end

    test "memory floor is 64 MB, checked before anything is stored", ctx do
      assert {:error, {:memory_below_floor, 63}} = Boot.prepare_spawn(opts(ctx, %{memory_mb: 63}))
      assert {:ok, %{memory_mb: 64}} = Boot.prepare_spawn(opts(ctx, %{memory_mb: 64}))
      assert {:ok, %{memory_mb: 512}} = Boot.prepare_spawn(opts(ctx, %{"memory_mb" => "512"}))
    end

    test "refusals before any process starts", ctx do
      assert {:error, :image_missing} =
               Boot.prepare_spawn(opts(ctx, %{image_path: Path.join(ctx.tmp, "nope.ext4")}))

      assert {:error, {:invalid_guest_options, :port}} = Boot.prepare_spawn(opts(ctx, %{port: 0}))

      assert {:error, {:path_not_relative, "/abs.js"}} =
               Boot.prepare_spawn(opts(ctx, %{entry: "/abs.js"}))

      assert {:error, {:path_not_relative, "../x.js"}} =
               Boot.prepare_spawn(opts(ctx, %{entry: "../x.js"}))

      assert {:error, {:invalid_guest_options, :entry}} =
               Boot.prepare_spawn(opts(ctx, %{entry: "a b.js"}))

      assert {:error, {:invalid_guest_options, :boot_cmdline}} =
               Boot.prepare_spawn(opts(ctx, %{boot_cmdline: @pin_cmdline <> " BUN_APP=/x"}))

      assert {:error, :unsupported_guest_kind} =
               Boot.prepare_spawn(opts(ctx, %{snapshot: "s"}))

      assert {:error, {:env_invalid, {:reserved_key, "LD_PRELOAD"}}} =
               Boot.prepare_spawn(
                 opts(ctx, %{env_source: {:static, @owner, %{"LD_PRELOAD" => "x"}}})
               )

      assert {:error, {:invalid_guest_options, :env_owner}} =
               Boot.prepare_spawn(opts(ctx, %{owner_id: "someone-else"}))
    end

    test "deploy source keeps owner and app, not values", ctx do
      {:ok, o} =
        Boot.prepare_spawn(opts(ctx, %{env_source: {:deploy, @owner, "my-app", %{"T" => "v"}}}))

      assert %{"type" => "deploy", "owner" => @owner, "app" => "my-app", "source" => _} =
               o.env_source
    end

    test "no env source is an explicitly empty static map", ctx do
      {:ok, o} = Boot.prepare_spawn(opts(ctx) |> Map.delete(:env_source))
      assert {:ok, %{}} = EnvEscrow.resolve(o.env_source)
    end
  end

  describe "cmdline/4" do
    test "appends ip= with gateway, mask, DNS, the selector and BUN_APP" do
      line =
        Boot.cmdline(@pin_cmdline, %{guest_ip: "10.201.2.3"}, "dist/server.js", [
          "8.8.8.8",
          "1.1.1.1"
        ])

      assert line ==
               @pin_cmdline <>
                 " ip=10.201.2.3::10.200.0.1:255.192.0.0::eth0:off:8.8.8.8:1.1.1.1" <>
                 " MJ_ENV=vsock BUN_APP=/app/dist/server.js"
    end

    test "a class with no resolvers passes none; at most two; non-IPv4 dropped" do
      assert Boot.cmdline("x", %{guest_ip: "10.201.2.3"}, "a.js", []) =~
               "ip=10.201.2.3::10.200.0.1:255.192.0.0::eth0:off MJ_ENV"

      assert Boot.cmdline("x", %{guest_ip: "10.201.2.3"}, "a.js", [
               "9.9.9.9",
               "bad",
               "1.1.1.1",
               "8.8.4.4"
             ]) =~
               ":off:9.9.9.9:1.1.1.1 MJ_ENV"
    end

    test "default DNS is 8.8.8.8 and 1.1.1.1" do
      assert Boot.dns_servers() == ["8.8.8.8", "1.1.1.1"]
    end

    test "netmask follows the VM network" do
      assert Boot.netmask("10.200.0.0/10") == "255.192.0.0"
      assert Boot.netmask("10.0.0.0/8") == "255.0.0.0"
      assert Boot.netmask("10.0.0.0/24") == "255.255.255.0"
    end
  end

  describe "serial" do
    test "exit_code reads the last exit line" do
      assert Boot.exit_code("x\nbun-microkernel: exit 1\n") == 1
      assert Boot.exit_code("bun-microkernel: exit 3\nbun-microkernel: exit 78\n") == 78
      assert Boot.exit_code("listening on 3000\n") == nil
    end

    test "serial_tail is bounded and valid UTF-8", ctx do
      path = Path.join(ctx.tmp, "serial.log")
      File.write!(path, String.duplicate("é", 3000) <> "\nbun-microkernel: exit 1\n")
      tail = Boot.serial_tail(path)
      assert byte_size(tail) <= 4096
      assert String.valid?(tail)
      assert tail =~ "bun-microkernel: exit 1"
      assert Boot.serial_tail(Path.join(ctx.tmp, "missing")) == ""
    end
  end

  describe "paths" do
    test "listener is <vsock>_5100 inside the VM's private directory" do
      vsock = Boot.vsock_path("/tmp/mjolnir", "abc")
      assert vsock == "/tmp/mjolnir/abc.bunmk/vsock"
      assert Boot.listen_path(vsock) == "/tmp/mjolnir/abc.bunmk/vsock_5100"
    end

    test "reset_private_dir makes a fresh 0700 directory", ctx do
      dir = Path.join(ctx.tmp, "v.bunmk")
      File.mkdir_p!(dir)
      File.write!(Path.join(dir, "vsock_5100"), "stale")
      :ok = Boot.reset_private_dir(dir)
      assert File.ls!(dir) == []
      assert Bitwise.band(File.stat!(dir).mode, 0o777) == 0o700
    end
  end
end
