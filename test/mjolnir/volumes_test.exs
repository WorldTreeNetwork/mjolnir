defmodule Mjolnir.VolumesTest do
  use ExUnit.Case, async: false
  import Plug.Test
  import Plug.Conn
  alias Mjolnir.{Volumes, VirtioFS, VmmScope, VM}
  alias Mjolnir.Deploy.{Runtime, Manifest}
  @owner "CZ8YUVdk7znjrUmnb5n7kgySk9yRAsQDYmyCxzfSky9t"
  @spec_rw %{"workspace" => "study", "mode" => "rw", "scratch_gib" => 4}

  setup %{tmp_dir: root} do
    # A command double exercises the real argv, publication and error paths.
    # Kernel CoW and quota enforcement have a separate Linux test.
    bin = Path.join(root, "btrfs")

    File.write!(bin, ~S"""
    #!/bin/sh
    echo "$@" >> "$0.log"
    case "$1 $2" in
      'subvolume create') mkdir "$3";;
      'subvolume show') test -d "$3";;
      'subvolume snapshot') shift 2; if [ "$1" = "-r" ]; then shift; fi; cp -R "$1" "$2";;
      'subvolume delete') rm -rf "$3";;
      'qgroup limit') test ! -f "$0.fail";;
      *) exit 2;;
    esac
    """)

    File.chmod!(bin, 0o755)

    for {key, val} <- [volume_btrfs_bin: bin, btrfs_root: root, auth: [bypass_localhost: true]] do
      old = Application.fetch_env(:mjolnir, key)
      Application.put_env(:mjolnir, key, val)

      on_exit(fn ->
        case old do
          {:ok, v} -> Application.put_env(:mjolnir, key, v)
          :error -> Application.delete_env(:mjolnir, key)
        end
      end)
    end

    {:ok, bin: bin}
  end

  @moduletag :tmp_dir

  defp request(method, path, body) do
    conn(method, path, Jason.encode!(body))
    |> put_req_header("content-type", "application/json")
    |> put_req_header("x-owner-id", @owner)
    |> Mjolnir.API.Router.call(Mjolnir.API.Router.init([]))
  end

  test "scoped API, duplicate, malformed and missing mounts fail closed", %{bin: bin} do
    assert request(:post, "/api/volumes", %{name: "study"}).status == 200
    assert request(:post, "/api/volumes", %{name: "study"}).status == 409
    assert request(:post, "/api/volumes", %{name: "../oops"}).status == 400
    assert request(:post, "/api/vms", %{volumes: %{workspace: "missing"}}).status == 400

    assert request(:post, "/api/vms", %{volumes: %{workspace: "study", scratch_gib: 0}}).status ==
             400

    assert [%{"quota_gib" => 16, "owner" => @owner}] =
             Jason.decode!(request(:get, "/api/volumes", %{}).resp_body)["result"]

    assert {:ok, []} = Volumes.list("someone")
    assert {:error, :volume_not_found} = Volumes.resolve("someone", @spec_rw)
    File.touch!(bin <> ".fail")
    assert {:error, :volume_storage_failed} = Volumes.create(@owner, %{"name" => "unlimited"})
    assert {:error, :volume_storage_failed} = Volumes.prepare(@owner, @spec_rw, "vm", [])
    assert {:ok, [_]} = Volumes.list(@owner)
  end

  test "replacement, snapshot and fork keep only workspace; reader cannot write or fork shared data",
       %{bin: bin} do
    {:ok, _} = Volumes.create(@owner, %{"name" => "study"})
    {:ok, _} = Volumes.create("lab", %{"name" => "raw", "readers" => [@owner]})
    s = Map.merge(@spec_rw, %{"data" => "raw", "data_owner" => "lab"})
    assert {:ok, [w, d, t]} = Volumes.prepare(@owner, s, "first", [])
    assert d.opts[:readonly]
    refute w.opts[:readonly]

    assert {:error, :volume_not_found} =
             Volumes.create(@owner, %{"action" => "fork", "source" => "raw", "name" => "steal"})

    assert {:error, :volume_not_found} = Volumes.resolve(@owner, %{s | "data_owner" => "other"})
    assert {:error, :reserved_volume_tag} = Volumes.prepare(@owner, s, "first", [%{tag: "data"}])
    for m <- [w, d, t], do: File.write!(Path.join(m.shared_dir, m.tag), "one")
    assert :ok = Volumes.discard_scratch("first")
    refute File.exists?(t.shared_dir)
    assert {:ok, [^w, ^d, new]} = Volumes.prepare(@owner, s, "second", [])
    assert File.ls!(new.shared_dir) == []
    assert File.read!(Path.join(w.shared_dir, "workspace")) == "one"

    for {action, src, name} <- [{"snapshot", "study", "point"}, {"fork", "point", "branch"}] do
      assert {:ok, _} =
               Volumes.create(@owner, %{"name" => name, "action" => action, "source" => src})
    end

    assert {:error, :readonly_snapshot} = Volumes.resolve(@owner, %{"workspace" => "point"})
    assert {:ok, [snap]} = Volumes.resolve(@owner, %{"workspace" => "point", "mode" => "ro"})
    assert {:ok, [fork]} = Volumes.resolve(@owner, %{"workspace" => "branch"})
    assert snap.opts[:readonly]
    assert File.ls!(fork.shared_dir) == ["workspace"]
    File.write!(Path.join(fork.shared_dir, "workspace"), "two")
    assert File.read!(Path.join(w.shared_dir, "workspace")) == "one"
    assert File.read!(Path.join(snap.shared_dir, "workspace")) == "one"
    assert File.read!(bin <> ".log") =~ "subvolume snapshot -r #{w.shared_dir}"
    assert File.read!(bin <> ".log") =~ "qgroup limit 4294967296 #{new.shared_dir}"

    assert {:ok, %{argv: ["unshare" | argv]}} =
             VirtioFS.prepare(d.shared_dir, "sock", "data", d.opts)

    assert Enum.any?(argv, &String.contains?(&1, "remount,bind,ro"))

    assert {:ok, %{writer_lock: lock}} =
             VirtioFS.prepare(w.shared_dir, "sock", "workspace", w.opts)

    assert lock == w.opts[:writer_lock]
    assert Volumes.protected_path?(w.shared_dir)
    assert VM.resume_opts(record(s)).volumes == s
  end

  defp record(s),
    do:
      Mjolnir.StateStore.Record.new("old", :running,
        spawn_config: %{"volumes" => s, "owner_id" => @owner}
      )

  test "manifest and unit verify exact sources, modes and destinations before exec", %{
    tmp_dir: root
  } do
    file = Path.join(root, "mjolnir.toml")

    File.write!(file, """
    start_command = "python server.py"
    steps = ["true"]
    port = 8080
    [volumes]
    workspace = "study"
    data = "raw"
    """)

    assert {:ok, plan} = Manifest.load(root)
    assert plan.volumes == Map.put(@spec_rw, "data", "raw")
    unit = Runtime.systemd_unit("app", "run", 8080, "/app", volumes: plan.volumes)
    assert unit =~ "ExecStartPre=/bin/sh -ec"
    assert unit =~ "findmnt -rn -M /data -t virtiofs -S data -O ro"
    assert unit =~ "findmnt -rn -M /workspace -t virtiofs -S workspace -O rw"
    assert unit =~ "UV_PROJECT_ENVIRONMENT=/scratch/"
    File.write!(file, "mode = 'bad'\n", [:append])
    assert {:error, {:invalid_manifest, _}} = Manifest.load(root)
  end

  test "only a confirmed handoff retires the previous root; failures recover after teardown" do
    {:ok, _} = Volumes.create(@owner, %{"name" => "study"})
    plan = %{port: 8080, start_command: "app", volumes: @spec_rw}
    prev = %{service_vm_id: "old", owner_id: @owner, custom_domain: nil}

    for stage <- [:spawn, :mount, :health, :register, :route, :success] do
      ops = %{
        registry_get: fn _ -> {:ok, prev} end,
        record: fn _ -> {:ok, record(@spec_rw)} end,
        exclusive: fn _, _ -> true end,
        park: fn "old", _, "app.service" ->
          send(self(), :park)
          :ok
        end,
        recover: fn _, "app.service" ->
          send(self(), :recover)
          :ok
        end,
        retire: fn "old" ->
          send(self(), :retire)
          :ok
        end,
        spawn: fn %{volumes: @spec_rw} ->
          send(self(), :spawn)
          if stage == :spawn, do: {:error, :busy}, else: {:ok, %{id: "new"}}
        end,
        get_ticket: fn _ -> {:ok, "ticket"} end,
        exec: fn _, cmd, _ ->
          if (stage == :mount and cmd =~ "enable --now") or
               (stage == :health and cmd =~ "/dev/tcp"), do: {:error, :failed}, else: {:ok, ""}
        end,
        routes_enabled: stage == :route,
        publish: fn -> {:error, :pending} end,
        registry_put: fn _, attrs ->
          if attrs.service_vm_id == "old", do: send(self(), :restore_route)

          if stage == :register,
            do: {:error, :failed},
            else:
              {:ok, Map.put(attrs, :custom_domain, if(stage == :route, do: "app.example.org"))}
        end,
        disarm: fn "new" ->
          send(self(), :disarm)
          :ok
        end,
        stop: fn "new" ->
          send(self(), :stop)
          :ok
        end
      }

      result =
        Runtime.start("app", "release", plan,
          owner_id: @owner,
          spawn_opts: %{owner_id: @owner},
          ops: ops
        )

      assert_received :park
      assert_received :spawn

      if stage == :success do
        assert {:ok, _} = result
        assert_received :retire
        refute_received :recover
      else
        assert {:error, _} = result
        if stage == :route, do: assert_received(:restore_route)

        if stage != :spawn do
          assert_received :disarm
          assert_received :stop
        end

        assert_received :recover
        refute_received :retire
      end
    end
  end

  test "the handoff reservation spans nested spawn and rollback, including process failure" do
    launch = fn -> Volumes.with_writer(@owner, @spec_rw, fn -> :started end) end

    assert_raise RuntimeError, fn ->
      Volumes.with_writer(@owner, @spec_rw, fn ->
        assert :started = launch.()
        assert {:error, :volume_busy} = Task.async(launch) |> Task.await()
        assert :started = launch.()
        assert {:error, :volume_busy} = Task.async(launch) |> Task.await()
        raise "failed cutover"
      end)
    end

    assert :started = Task.async(launch) |> Task.await()
  end

  test "a competing scope fails before launching anything, and failure releases the writer", %{
    tmp_dir: root
  } do
    # Use the same flock(2) operation on macOS, which lacks util-linux flock.
    File.write!(Path.join(root, "flock"), """
    #!/usr/bin/env python3
    import sys, fcntl
    fcntl.flock(int(sys.argv[2]),fcntl.LOCK_EX|fcntl.LOCK_NB)
    """)

    File.chmod!(Path.join(root, "flock"), 0o755)
    lock = Path.join(root, "lock")
    File.touch!(lock)

    daemon = %{
      tag: "workspace",
      socket: Path.join(root, "sock"),
      argv: ["true"],
      writer_lock: lock
    }

    [prefix, _] = String.split(VmmScope.wrapper(["true"], [daemon]), "# virtiofs tag:", parts: 2)
    bash = System.find_executable("bash")
    env = [{"PATH", System.get_env("PATH") <> ":" <> root}]

    cmd = fn script ->
      System.cmd(bash, ["-c", prefix <> script], env: env, stderr_to_stdout: true)
    end

    ready = Path.join(root, "ready")

    t =
      Task.async(fn ->
        cmd.(
          "touch '#{ready}'; for i in {1..300}; do test -f '#{ready}.done' && exit 42; sleep .01; done"
        )
      end)

    Enum.reduce_while(1..200, nil, fn _, _ ->
      if File.exists?(ready),
        do: {:halt, nil},
        else:
          (
            Process.sleep(10)
            {:cont, nil}
          )
    end)

    assert File.exists?(ready)
    assert {_, 75} = cmd.("exit 0")
    File.touch!(ready <> ".done")
    assert {_, 42} = Task.await(t)
    assert {_, 0} = cmd.("exit 0")
  end
end
