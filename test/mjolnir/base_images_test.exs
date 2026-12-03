defmodule Mjolnir.BaseImagesTest do
  use ExUnit.Case, async: true

  alias Mjolnir.BaseImages

  test "declared catalog is always listed, missing names stay present: false" do
    images = BaseImages.list(["ubuntu-24.04", "arch"])
    by_name = Map.new(images, &{&1.name, &1})

    assert by_name["ubuntu-24.04"].status == "declared"
    assert by_name["ubuntu-24.04"].present == true
    assert by_name["ubuntu-24.04"].default == true

    assert by_name["ci-ubuntu-24.04"].status == "declared"
    assert by_name["ci-ubuntu-24.04"].present == false
    assert by_name["ci-ubuntu-24.04"].default == false

    assert by_name["buzz-agent"].present == false
    assert by_name["arch"].present == true
    assert by_name["arch"].default == false
  end

  test "a recipe pin is archived and an unknown subvolume is unmanaged" do
    images =
      BaseImages.list([
        "tatastu-agent",
        "ubuntu-24.04-20260827",
        "deploy-node-bun",
        "ci-ubuntu-24.04-20260827"
      ])

    by_name = Map.new(images, &{&1.name, &1})

    assert by_name["ubuntu-24.04-20260827"].status == "archived"
    assert by_name["ci-ubuntu-24.04-20260827"].status == "archived"
    assert by_name["tatastu-agent"].status == "unmanaged"
    assert by_name["deploy-node-bun"].status == "unmanaged"

    refute Map.has_key?(by_name, "node-env")
  end

  test "list_host reads @base directories and does not require btrfs" do
    root =
      Path.join(System.tmp_dir!(), "mj-bases-#{System.unique_integer([:positive])}")

    base = Path.join(root, "@base")
    File.mkdir_p!(Path.join(base, "tatastu-agent"))
    File.mkdir_p!(Path.join(base, "ubuntu-24.04"))
    File.write!(Path.join(base, "not-a-subvolume.txt"), "skip")
    on_exit(fn -> File.rm_rf!(root) end)

    assert {:ok, images} = BaseImages.list_host(root)
    by_name = Map.new(images, &{&1.name, &1})

    assert by_name["ubuntu-24.04"].present == true
    assert by_name["tatastu-agent"].status == "unmanaged"
    refute Map.has_key?(by_name, "not-a-subvolume.txt")
    assert by_name["arch"].present == false
  end

  test "a missing @base directory is an empty host, not an error" do
    root = Path.join(System.tmp_dir!(), "mj-bases-missing-#{System.unique_integer([:positive])}")
    File.mkdir_p!(root)
    on_exit(fn -> File.rm_rf!(root) end)

    assert {:ok, images} = BaseImages.list_host(root)
    assert Enum.all?(images, &(&1.status == "declared" and &1.present == false))
  end
end
