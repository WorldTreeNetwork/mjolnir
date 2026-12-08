defmodule Mjolnir.Deploy.BuilderGuestTest do
  use ExUnit.Case, async: true

  alias Mjolnir.Deploy.{Builder, CacheKey}

  @base "deploy-node-bun"
  @pin %{pin: "bun-microkernel-1.4.5-20261207", cmdline: "init=/init", bun_version: "1.4.5"}
  @guest %{pin: @pin, entry: "dist/server.js", files: ["public/**"]}

  defp steps do
    [
      %{command: "bun install", input_hash: "lock"},
      %{command: "bun build", input_hash: "tree"}
    ]
  end

  defp final_key do
    Enum.reduce(steps(), @base, fn s, parent ->
      CacheKey.compute(parent, s.command, s.input_hash)
    end)
  end

  defp image(reused \\ false) do
    %{
      path: "/images/abc.ext4",
      digest: "abc",
      size: 4_096_000,
      entry: "dist/server.js",
      files: ["dist/server.js", "public/hello.txt"],
      reused: reused
    }
  end

  # Fake seam. `existing` are deploy layer ids already cached; `map` seeds the
  # layer → image association; `image_exists` answers whether its file is there.
  defp ops(agent, opts) do
    existing = Keyword.get(opts, :existing, [])
    {:ok, map_box} = Agent.start_link(fn -> Keyword.get(opts, :map, %{}) end)
    image_exists = Keyword.get(opts, :image_exists, true)
    pack_result = Keyword.get(opts, :pack_result, {:ok, image()})
    record = fn ev -> Agent.update(agent, &[ev | &1]) end

    %{
      list_snapshots: fn -> {:ok, Enum.map(existing, &%{name: "deploy-" <> &1})} end,
      spawn: fn boot ->
        record.({:spawn, boot})
        {:ok, %{id: "build-vm"}}
      end,
      exec: fn _vm, cmd, _ ->
        record.({:exec, cmd})
        {:ok, ""}
      end,
      snapshot: fn _vm, name, _ ->
        record.({:snapshot, name})
        {:ok, %{}}
      end,
      update_snapshot_metadata: fn _n, _m -> {:ok, %{}} end,
      stop: fn vm ->
        record.({:stop, vm})
        :ok
      end,
      get_record: fn _ -> :not_found end,
      await_stopped: fn _ -> :ok end,
      diagnostics: fn _, _ -> {:error, :none} end,
      release_root: fn source ->
        record.({:release_root, source})

        case source do
          {:snapshot, name} -> "/btrfs/@snapshots/" <> name
          {:base, name} -> "/btrfs/@base/" <> name
        end
      end,
      pack: fn pin, src_root, entry, globs, o ->
        record.({:pack, pin, src_root, entry, globs, o})
        pack_result
      end,
      image_map_get: fn key ->
        record.({:map_get, key})

        case Agent.get(map_box, &Map.get(&1, key)) do
          nil -> :none
          m -> {:ok, m}
        end
      end,
      image_map_put: fn key, rec ->
        record.({:map_put, key, rec})
        Agent.update(map_box, &Map.put(&1, key, rec))
        :ok
      end,
      image_exists?: fn path ->
        record.({:image_exists?, path})
        image_exists
      end
    }
  end

  defp events(agent), do: agent |> Agent.get(& &1) |> Enum.reverse()

  setup do
    {:ok, agent} = start_supervised({Agent, fn -> [] end})
    {:ok, agent: agent}
  end

  defp build(agent, opts) do
    Builder.build(@base, steps(), ops: ops(agent, opts), guest: @guest)
  end

  defp mapping do
    key = Builder.image_map_key(final_key(), @pin.pin, "dist/server.js", ["public/**"])

    {key,
     %{
       "path" => "/images/abc.ext4",
       "digest" => "abc",
       "size" => 4_096_000,
       "entry" => "dist/server.js",
       "files" => ["dist/server.js", "public/hello.txt"]
     }}
  end

  test "after the last step, packs from the final snapshot's /app and records the mapping",
       %{agent: agent} do
    assert {:ok, result} = build(agent, [])
    assert result.image == image()

    evs = events(agent)
    rel = "deploy-" <> final_key()
    assert {:release_root, {:snapshot, rel}} in evs

    assert {:pack, @pin, "/btrfs/@snapshots/#{rel}/app", "dist/server.js", ["public/**"], []} in evs

    # pack happens after the build VM is gone
    stop_at = Enum.find_index(evs, &match?({:stop, _}, &1))
    pack_at = Enum.find_index(evs, &match?({:pack, _, _, _, _, _}, &1))
    assert stop_at < pack_at

    {key, _} = mapping()
    assert Enum.any?(evs, &match?({:map_put, ^key, %{"digest" => "abc", "pin" => _}}, &1))
  end

  test "a full hit with a mapping and its image packs nothing and boots nothing",
       %{agent: agent} do
    {key, rec} = mapping()
    existing = [CacheKey.compute(@base, "bun install", "lock"), final_key()]

    assert {:ok, result} = build(agent, existing: existing, map: %{key => rec})
    assert result.image.digest == "abc"
    assert result.image.reused == true
    assert result.image.files == ["dist/server.js", "public/hello.txt"]

    evs = events(agent)
    refute Enum.any?(evs, &match?({:spawn, _}, &1))
    refute Enum.any?(evs, &match?({:pack, _, _, _, _, _}, &1))
  end

  test "a full hit whose image file is gone repacks from the final snapshot", %{agent: agent} do
    {key, rec} = mapping()
    existing = [CacheKey.compute(@base, "bun install", "lock"), final_key()]

    assert {:ok, result} =
             build(agent, existing: existing, map: %{key => rec}, image_exists: false)

    assert result.image == image()

    evs = events(agent)
    refute Enum.any?(evs, &match?({:spawn, _}, &1))
    assert Enum.any?(evs, &match?({:pack, _, _, _, _, _}, &1))
  end

  test "a full hit with no mapping repacks from the final snapshot", %{agent: agent} do
    existing = [CacheKey.compute(@base, "bun install", "lock"), final_key()]

    assert {:ok, %{image: _}} = build(agent, existing: existing)

    evs = events(agent)
    refute Enum.any?(evs, &match?({:spawn, _}, &1))
    rel = "deploy-" <> final_key()

    assert Enum.any?(
             evs,
             &match?({:pack, _, "/btrfs/@snapshots/" <> ^rel <> "/app", _, _, _}, &1)
           )
  end

  test "a different pin, entry or file set is a different mapping", %{agent: agent} do
    {_key, rec} = mapping()

    other =
      Builder.image_map_key(final_key(), "bun-microkernel-1.5.0-20261206", "dist/server.js", [
        "public/**"
      ])

    existing = [CacheKey.compute(@base, "bun install", "lock"), final_key()]

    assert {:ok, _} = build(agent, existing: existing, map: %{other => rec})
    assert Enum.any?(events(agent), &match?({:pack, _, _, _, _, _}, &1))
  end

  test "a missing entry fails the build as a pack failure", %{agent: agent} do
    assert {:error, {:pack_failed, {:entry_missing, "dist/server.js"}}} =
             build(agent, pack_result: {:error, {:entry_missing, "dist/server.js"}})

    refute Enum.any?(events(agent), &match?({:map_put, _, _}, &1))
  end

  test "a symlink escape on a cache hit is still a pack failure", %{agent: agent} do
    existing = [CacheKey.compute(@base, "bun install", "lock"), final_key()]

    assert {:error, {:pack_failed, {:symlink_escape, "public/x"}}} =
             build(agent,
               existing: existing,
               pack_result: {:error, {:symlink_escape, "public/x"}}
             )
  end

  test "a step failure never packs", %{agent: agent} do
    o = ops(agent, [])
    o = %{o | exec: fn _, _, _ -> {:error, {:exit_code, 1, "no"}} end}

    assert {:error, {:step_failed, _, _, _, _}} =
             Builder.build(@base, steps(), ops: o, guest: @guest)

    refute Enum.any?(events(agent), &match?({:pack, _, _, _, _, _}, &1))
  end

  test "without :guest the build result has no image and nothing packs", %{agent: agent} do
    assert {:ok, result} = Builder.build(@base, steps(), ops: ops(agent, []))
    refute Map.has_key?(result, :image)
    refute Enum.any?(events(agent), &match?({:pack, _, _, _, _, _}, &1))
    refute Enum.any?(events(agent), &match?({:map_get, _}, &1))
  end

  test "with no steps the base image's /app is the source", %{agent: agent} do
    assert {:ok, _} = Builder.build(@base, [], ops: ops(agent, []), guest: @guest)
    assert {:release_root, {:base, @base}} in events(agent)
  end
end
