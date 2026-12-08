defmodule Mjolnir.BunMicrokernel.SpawnTest do
  @moduledoc """
  `POST /api/vms` and MCP `spawn_vm` for a base of kind bun-microkernel,
  against fake catalog, image and VM modules (lanes B and D own the real ones).
  """
  use ExUnit.Case, async: false
  import Plug.Test
  import Plug.Conn

  alias Mjolnir.API.Router
  alias Mjolnir.BunMicrokernel.Spawn

  @opts Router.init([])
  # 32 bytes of 0xAB, base58.
  @owner "CZ8YUVdk7znjrUmnb5n7kgySk9yRAsQDYmyCxzfSky9t"
  @secret "s3cr3t-value-never-shown"

  defmodule FakeCatalog do
    def kind("bun-microkernel"), do: {:ok, :bun_microkernel}
    def kind("bun-microkernel-" <> _), do: {:ok, :bun_microkernel}
    def kind("ubuntu-24.04"), do: {:ok, :linux}
    def kind(base), do: {:error, {:base_not_in_catalog, base}}

    def resolve(base, runtime) do
      case {kind(base), runtime} do
        {{:ok, :bun_microkernel}, "bun@1.3.0"} ->
          {:error, {:bun_version_unavailable, "1.3.0", ["1.5.0", "1.4.5"]}}

        {{:ok, :bun_microkernel}, _} ->
          {:ok,
           %{
             alias: if(base == "bun-microkernel", do: base),
             pin: "bun-microkernel-1.4.5-20261208",
             bun_version: "1.4.5",
             cmdline: "console=ttyS0 quiet root=/dev/pmem0 init=/init",
             tree: "/nonexistent",
             guest: %{}
           }}

        {{:ok, :linux}, _} ->
          {:error, {:guest_kind_mismatch, base, :linux}}

        {err, _} ->
          err
      end
    end

    def parse_command(cmd), do: Spawn.local_parse_command(cmd)
    def validate_rel(path), do: Spawn.local_validate_rel(path)
  end

  defmodule FakeImage do
    def select(root, entry, globs) do
      if File.regular?(Path.join(root, entry)) do
        rest =
          globs
          |> Enum.flat_map(&Path.wildcard(Path.join(root, &1)))
          |> Enum.filter(&File.regular?/1)
          |> Enum.map(&Path.relative_to(&1, root))
          |> Enum.reject(&(&1 == entry))
          |> Enum.sort()
          |> Enum.uniq()

        {:ok, [entry | rest]}
      else
        {:error, {:entry_missing, entry}}
      end
    end

    def cmdline(pin, net, entry, dns) do
      "#{pin.cmdline} ip=#{net.guest_ip}::10.200.0.1:255.255.0.0::eth0:off:#{Enum.join(dns, ":")} MJ_ENV=vsock BUN_APP=/app/#{entry}"
    end

    def pack(pin, root, entry, globs, _opts) do
      {:ok, files} = select(root, entry, globs)
      send(:spawn_test, {:packed, pin.pin, files, File.read!(Path.join(root, entry))})

      {:ok,
       %{
         path: "/images/abc.ext4",
         digest: "abc",
         size: 1,
         entry: entry,
         files: files,
         reused: false
       }}
    end
  end

  defmodule FakeVM do
    def spawn(opts) do
      send(:spawn_test, {:vm_spawn, opts})
      {:error, :fake_no_boot}
    end
  end

  setup do
    Process.register(self(), :spawn_test)
    original = Application.get_env(:mjolnir, :auth, [])
    Application.put_env(:mjolnir, :auth, bypass_localhost: true)

    staging = Path.join(System.tmp_dir!(), "mk-staging-#{System.unique_integer([:positive])}")

    for {k, v} <- [
          bun_microkernel_catalog: FakeCatalog,
          bun_microkernel_image: FakeImage,
          bun_microkernel_vm: FakeVM,
          bun_microkernel_spawn_staging_dir: staging
        ] do
      Application.put_env(:mjolnir, k, v)
    end

    on_exit(fn ->
      Application.put_env(:mjolnir, :auth, original)

      for k <- [
            :bun_microkernel_catalog,
            :bun_microkernel_image,
            :bun_microkernel_vm,
            :bun_microkernel_spawn_staging_dir
          ],
          do: Application.delete_env(:mjolnir, k)

      File.rm_rf(staging)
    end)

    %{staging: staging}
  end

  defp tar_b64(files) do
    dir = Path.join(System.tmp_dir!(), "mk-src-#{System.unique_integer([:positive])}")

    entries =
      for {rel, body} <- files do
        path = Path.join(dir, rel)
        File.mkdir_p!(Path.dirname(path))
        File.write!(path, body)
        {String.to_charlist(rel), String.to_charlist(path)}
      end

    tar = Path.join(dir, "app.tar.gz")
    :ok = :erl_tar.create(String.to_charlist(tar), entries, [:compressed])
    b64 = tar |> File.read!() |> Base.encode64()
    File.rm_rf!(dir)
    b64
  end

  defp app, do: tar_b64([{"dist/server.js", "console.log(1)"}, {"public/hello.txt", "hi"}])

  defp post(body) do
    conn(:post, "/api/vms", Jason.encode!(body))
    |> Map.put(:remote_ip, {127, 0, 0, 1})
    |> put_req_header("content-type", "application/json")
    |> put_req_header("x-owner-id", @owner)
    |> Router.call(@opts)
  end

  defp mk(extra) do
    Map.merge(
      %{
        "base_image" => "bun-microkernel",
        "command" => "bun dist/server.js",
        "files" => ["public/**"],
        "port" => 3000,
        "env" => %{"GREETING" => @secret},
        "app_tar_gz_b64" => app()
      },
      extra
    )
  end

  defp error(conn), do: Jason.decode!(conn.resp_body)["error"]

  describe "dry run" do
    test "returns the file list and command line, env keys only", %{staging: staging} do
      conn = post(mk(%{"dry_run" => true}))
      assert conn.status == 200
      body = Jason.decode!(conn.resp_body)
      assert body["kind"] == "bun-microkernel"
      assert body["pin"] == "bun-microkernel-1.4.5-20261208"
      assert body["alias"] == "bun-microkernel"
      assert body["files"] == ["dist/server.js", "public/hello.txt"]
      assert body["cmdline"] =~ "ip=<guest-ip>::"
      assert body["cmdline"] =~ "BUN_APP=/app/dist/server.js"
      assert body["memory_mb"] == 128
      assert body["port"] == 3000
      assert body["env_keys"] == ["GREETING"]
      refute conn.resp_body =~ @secret
      refute_received {:vm_spawn, _}
      refute_received {:packed, _, _, _}
      # The staging directory is gone.
      assert File.ls!(staging) == []
    end

    test "--kind bun-microkernel with no base uses the alias" do
      body = mk(%{"dry_run" => true, "kind" => "bun-microkernel"}) |> Map.delete("base_image")
      conn = post(body)
      assert conn.status == 200
      assert Jason.decode!(conn.resp_body)["alias"] == "bun-microkernel"
    end

    test "the same inputs give the same answer" do
      a = post(mk(%{"dry_run" => true}))
      b = post(mk(%{"dry_run" => true}))
      assert a.resp_body == b.resp_body
    end
  end

  describe "spawn" do
    test "packs and calls VM.spawn with the microkernel options; values stay out of the response" do
      conn = post(mk(%{"memory_mb" => 96}))
      assert_received {:packed, "bun-microkernel-1.4.5-20261208", files, "console.log(1)"}
      assert files == ["dist/server.js", "public/hello.txt"]
      assert_received {:vm_spawn, opts}
      assert opts.kind == :bun_microkernel
      assert opts.image_path == "/images/abc.ext4"
      assert opts.guest_pin == "bun-microkernel-1.4.5-20261208"
      assert opts.boot_cmdline == "console=ttyS0 quiet root=/dev/pmem0 init=/init"
      assert opts.entry == "dist/server.js"
      assert opts.port == 3000
      assert opts.memory_mb == 96
      assert opts.owner_id == @owner
      assert opts.env_source == {:static, @owner, %{"GREETING" => @secret}}
      assert conn.status >= 400
      refute conn.resp_body =~ @secret
    end

    test "memory defaults to 128" do
      post(mk(%{}))
      assert_received {:vm_spawn, %{memory_mb: 128}}
    end
  end

  describe "refusals before any process starts" do
    test "memory below the 64 MB floor" do
      conn = post(mk(%{"memory_mb" => 32}))
      assert conn.status == 400
      assert error(conn) == "memory_below_floor"
      refute_received {:vm_spawn, _}
    end

    test "64 MB is allowed" do
      post(mk(%{"memory_mb" => 64}))
      assert_received {:vm_spawn, %{memory_mb: 64}}
    end

    test "a base of kind bun-microkernel without a command" do
      conn = post(mk(%{}) |> Map.delete("command"))
      assert conn.status == 400
      assert error(conn) == "command_required"
    end

    test "a command that is not bun names the command" do
      conn = post(mk(%{"command" => "node dist/server.js"}))
      assert conn.status == 400
      assert error(conn) == "command_not_bun"
      assert Jason.decode!(conn.resp_body)["command"] == "node dist/server.js"
    end

    test "--kind bun-microkernel with a linux base" do
      conn = post(mk(%{"kind" => "bun-microkernel", "base_image" => "ubuntu-24.04"}))
      assert conn.status == 400
      assert error(conn) == "kind_mismatch"
    end

    test "--kind linux with a bun-microkernel base" do
      conn = post(mk(%{"kind" => "linux"}))
      assert conn.status == 400
      assert error(conn) == "kind_mismatch"
    end

    test "microkernel fields on a linux base" do
      conn = post(mk(%{"base_image" => "ubuntu-24.04"}))
      assert conn.status == 400
      assert error(conn) == "kind_mismatch"
    end

    test "a base not in the catalog is named and does not fall back to linux" do
      conn = post(mk(%{"base_image" => "nope"}))
      assert conn.status == 400
      assert error(conn) == "base_not_in_catalog"
      assert Jason.decode!(conn.resp_body)["base"] == "nope"
    end

    test "a missing entry" do
      conn = post(mk(%{"command" => "bun dist/other.js"}))
      assert conn.status == 400
      assert error(conn) == "entry_missing"
    end

    test "absolute and parent paths in files" do
      for glob <- ["/etc/**", "../x/**"] do
        conn = post(mk(%{"files" => [glob]}))
        assert conn.status == 400
        assert error(conn) == "path_not_relative"
      end
    end

    test "an upload entry that climbs out" do
      b64 = tar_b64([{"dist/server.js", "x"}])
      # A hand-built tar whose member is ../evil.
      tar = make_raw_tar("../evil.js", "x")
      conn = post(mk(%{"app_tar_gz_b64" => Base.encode64(:zlib.gzip(tar))}))
      assert conn.status == 400
      assert error(conn) == "path_not_relative"
      assert is_binary(b64)
    end

    test "an unknown Bun version lists the host's" do
      conn = post(mk(%{"runtime" => "bun@1.3.0"}))
      assert conn.status == 400
      body = Jason.decode!(conn.resp_body)
      assert body["error"] == "bun_version_unavailable"
      assert body["have"] == ["1.5.0", "1.4.5"]
    end

    test "bun@latest is refused" do
      conn = post(mk(%{"runtime" => "bun@latest"}))
      assert conn.status == 400
      assert error(conn) == "runtime_not_exact"
    end

    test "reserved and malformed env keys name the key, never the value" do
      for {k, code} <- [
            {"PATH", "env_key_reserved"},
            {"LD_PRELOAD", "env_key_reserved"},
            {"1BAD", "env_key_invalid"}
          ] do
        conn = post(mk(%{"env" => %{k => @secret}}))
        assert conn.status == 400
        assert error(conn) == code
        refute conn.resp_body =~ @secret
      end
    end

    test "env that is not an object" do
      conn = post(mk(%{"env" => [@secret]}))
      assert conn.status == 400
      refute conn.resp_body =~ @secret
    end

    test "no upload" do
      conn = post(mk(%{}) |> Map.delete("app_tar_gz_b64"))
      assert conn.status == 400
      assert error(conn) == "app_required"
    end

    test "garbage upload" do
      conn = post(mk(%{"app_tar_gz_b64" => Base.encode64("not gzip")}))
      assert conn.status == 400
      assert error(conn) == "app_invalid"
    end

    test "an upload over the unpacked cap" do
      Application.put_env(:mjolnir, :bun_microkernel_spawn_max_bytes, 1024)
      on_exit(fn -> Application.delete_env(:mjolnir, :bun_microkernel_spawn_max_bytes) end)
      big = tar_b64([{"dist/server.js", String.duplicate("a", 100_000)}])
      conn = post(mk(%{"app_tar_gz_b64" => big}))
      assert conn.status == 413
      assert error(conn) == "app_too_large"
    end

    test "linux-only fields are refused" do
      conn = post(mk(%{"snapshot" => "s"}))
      assert conn.status == 400
      assert error(conn) == "unsupported_for_bun_microkernel"
    end

    test "env on a linux spawn is refused rather than dropped" do
      conn = post(%{"base_image" => "ubuntu-24.04", "env" => %{"A" => @secret}})
      assert conn.status == 400
      refute conn.resp_body =~ @secret
    end

    test "the owner rules are today's" do
      conn =
        conn(:post, "/api/vms", Jason.encode!(mk(%{"dry_run" => true})))
        |> Map.put(:remote_ip, {127, 0, 0, 1})
        |> put_req_header("content-type", "application/json")
        |> Router.call(@opts)

      assert conn.status == 400
      assert error(conn) == "owner_required"
    end
  end

  test "env leaves the request when the body is parsed" do
    conn =
      conn(:post, "/api/vms", Jason.encode!(%{env: %{"A" => @secret}}))
      |> put_req_header("content-type", "application/json")
      |> Plug.Parsers.call(Plug.Parsers.init(parsers: [:json], json_decoder: Jason))
      |> Router.scrub_spawn_env()

    refute inspect(conn, limit: :infinity, printable_limit: :infinity) =~ @secret
    refute Map.has_key?(conn.body_params, "env")
    assert conn.private.spawn_env.() == %{"A" => @secret}
  end

  test "a linux spawn with no microkernel fields keeps today's path" do
    assert Spawn.route(%{"base_image" => "ubuntu-24.04"}) == :linux
    assert Spawn.route(%{"base_image" => "not-in-catalog"}) == :linux
    assert Spawn.route(%{}) == :linux
    assert Spawn.route(%{"kind" => "unikernel"}) == :linux

    assert {:bun_microkernel, "bun-microkernel"} =
             Spawn.route(%{"base_image" => "bun-microkernel"})
  end

  # ustar header for one regular file, then the body, then two zero blocks.
  defp make_raw_tar(name, body) do
    header =
      [
        String.pad_trailing(name, 100, <<0>>),
        "0000644\0",
        "0000000\0",
        "0000000\0",
        String.pad_leading(Integer.to_string(byte_size(body), 8), 11, "0") <> "\0",
        "00000000000\0",
        "        ",
        "0",
        :binary.copy(<<0>>, 100),
        "ustar\0",
        "00",
        :binary.copy(<<0>>, 247)
      ]
      |> IO.iodata_to_binary()

    sum = header |> :binary.bin_to_list() |> Enum.sum()
    chk = String.pad_leading(Integer.to_string(sum, 8), 6, "0") <> "\0 "
    header = binary_part(header, 0, 148) <> chk <> binary_part(header, 156, 512 - 156)
    pad = rem(512 - rem(byte_size(body), 512), 512)
    header <> body <> :binary.copy(<<0>>, pad) <> :binary.copy(<<0>>, 1024)
  end
end
