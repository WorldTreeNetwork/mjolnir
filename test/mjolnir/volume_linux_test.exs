defmodule Mjolnir.VolumeLinuxTest do
  use ExUnit.Case, async: false
  alias Mjolnir.{VM, Volumes}
  @moduletag :integration
  @moduletag :needs_btrfs
  @moduletag timeout: 240_000

  # Run only on an isolated Mjolnir test host with KVM, full Btrfs quotas
  # and at least 3 GiB free. Use fresh owner namespaces for every run.
  test "real guests replace a writer, isolate a fork, deny writes and exhaust both quotas" do
    owner = "test-" <> UUID.uuid4()
    lab = "lab-" <> UUID.uuid4()

    for {account, name, readers} <- [{owner, "study", []}, {lab, "raw", [owner]}] do
      create(account, %{"name" => name, "readers" => readers, "quota_gib" => 1})
    end

    {:ok, [raw]} = Volumes.resolve(lab, %{"workspace" => "raw"})
    File.write!(Path.join(raw.shared_dir, "input"), "raw")
    spec = %{"workspace" => "study", "scratch_gib" => 1, "data" => "raw", "data_owner" => lab}
    first = boot(owner, spec)

    assert {:ok, _} =
             VM.exec(first, "echo first >/workspace/note && touch /scratch/spill && sync")

    assert {:error, :volume_busy} = VM.spawn(%{owner_id: owner, volumes: spec})
    assert :ok = VM.stop(first)
    second = boot(owner, spec)

    assert {:ok, _} =
             VM.exec(
               second,
               "grep first /workspace/note && test ! -e /scratch/spill && grep raw /data/input"
             )

    readonly(second, "data")
    create(owner, %{"action" => "snapshot", "name" => "point", "source" => "study"})
    create(owner, %{"action" => "fork", "name" => "branch", "source" => "point"})
    snapshot = boot(owner, %{"workspace" => "point", "mode" => "ro"})
    readonly(snapshot, "workspace")
    fork = boot(owner, %{"workspace" => "branch"})

    assert {:ok, _} =
             VM.exec(
               fork,
               "test ! -e /data/input && test ! -e /scratch/spill && grep first /workspace/note && echo fork >/workspace/note"
             )

    assert {:ok, _} = VM.exec(second, "grep first /workspace/note")
    assert {:ok, _} = VM.exec(snapshot, "grep first /workspace/note")

    for path <- ["/scratch", "/workspace"] do
      assert {:error, {:exit_code, _, message}} =
               VM.exec(
                 second,
                 "LC_ALL=C dd if=/dev/urandom of=#{path}/full bs=1M count=1050 conv=fsync",
                 timeout: 60_000
               )

      assert message =~ "Disk quota exceeded"
    end
  end

  defp readonly(vm, tag) do
    # Deliberately bypass the guest ro flag. The host must still refuse.
    assert {:ok, _} = VM.exec(vm, "mkdir -p /probe && mount -t virtiofs -o rw #{tag} /probe")
    assert {:error, {:exit_code, _, _}} = VM.exec(vm, "touch /probe/forbidden")
  end

  defp boot(owner, spec) do
    {:ok, vm} = VM.spawn(%{owner_id: owner, volumes: spec})
    on_exit(fn -> VM.stop(vm.id) end)
    vm.id
  end

  defp create(owner, params) do
    {:ok, _} = Volumes.create(owner, params)
    {:ok, [share]} = Volumes.resolve(owner, %{"workspace" => params["name"], "mode" => "ro"})

    on_exit(fn ->
      {_, 0} = System.cmd("btrfs", ["subvolume", "delete", share.shared_dir])
      dir = Path.dirname(share.shared_dir)
      File.rm!(Path.join(dir, "volume.json"))
      File.rmdir!(dir)
      File.rmdir(Path.dirname(dir))
    end)
  end
end
