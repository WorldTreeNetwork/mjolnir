defmodule Mjolnir.Deploy.RegistryCompleteLoadTest do
  @moduledoc """
  A registry whose load was incomplete answers no write count
  (`add-registry-complete-load`, D1), by itself: task TL1. The names in brackets
  are the rules of D4.
  """

  # Reads the log of each start, so nothing else may start a registry beside it.
  use ExUnit.Case, async: false

  import ExUnit.CaptureLog

  alias Mjolnir.Deploy.Registry

  @named "vm-named"
  @unnamed "vm-unnamed"

  setup do
    dir = Path.join(System.tmp_dir!(), "complete-load-#{Mjolnir.VmId.generate()}")
    on_exit(fn -> File.rm_rf!(dir) end)
    {:ok, dir: dir}
  end

  # A registry that starts on the directory, and what its start logged.
  defp start!(dir, opts \\ []) do
    name = :"complete_load_#{System.unique_integer([:positive])}"
    child = %{id: name, start: {Registry, :start_link, [[name: name, dir: dir] ++ opts]}}
    log = capture_log(fn -> start_supervised!(child) end)
    {name, log}
  end

  defp record(app, vm) do
    Jason.encode!(%{
      "app_name" => app,
      "release_snapshot" => "snap-1",
      "service_vm_id" => vm,
      "updated_at" => 1
    })
  end

  defp good!(dir, app, vm \\ @named) do
    File.mkdir_p!(dir)
    File.write!(Path.join(dir, app <> ".json"), record(app, vm))
  end

  defp bad!(dir, app, how \\ :not_json) do
    File.mkdir_p!(dir)
    path = Path.join(dir, app <> ".json")

    case how do
      # No user can read a directory as a file, root included.
      :unreadable -> File.mkdir!(path)
      :not_json -> File.write!(path, "{")
      text when is_binary(text) -> File.write!(path, text)
    end
  end

  defp apps(name), do: name |> Registry.list() |> Enum.map(& &1.app_name) |> Enum.sort()

  defp line(skipped) do
    "[error] Deploy.Registry: load incomplete (#{skipped} skipped); a routed deploy that has " <>
      "not yet read its write count keeps its previous VM, until the registry starts with a " <>
      "complete load"
  end

  defp incomplete!({name, log}, skipped) do
    assert log =~ line(skipped)
    assert length(Regex.scan(~r/load incomplete/, log)) == 1
    assert length(Regex.scan(~r/Deploy\.Registry skipping/, log)) == skipped
    # What the start recorded. Only the log shows the number to anyone.
    assert :sys.get_state(name).load == {:incomplete, skipped}
    refuses!(name)
    name
  end

  defp refuses!(name) do
    for vm <- [@named, @unnamed, "", <<255>>, Mjolnir.VmId.generate()] do
      assert {vm, Registry.generation(name, vm)} == {vm, {:error, :incomplete_load}}
    end
  end

  defp complete!({name, log}) do
    refute log =~ "load incomplete"
    refute log =~ "Deploy.Registry skipping"
    refute log =~ "could not list"
    assert :sys.get_state(name).load == :complete

    epochs =
      for vm <- [@named, @unnamed] do
        assert {:ok, %{count: 0, epoch: epoch}} = Registry.generation(name, vm)
        assert is_reference(epoch)
        epoch
      end

    assert [epoch, epoch] = epochs
    {name, epoch}
  end

  describe "a file that gave no row [L1, L4]" do
    test "one that cannot be read", %{dir: dir} do
      bad!(dir, "bad", :unreadable)
      {_, log} = started = start!(dir)
      assert log =~ "skipping #{Path.join(dir, "bad.json")}: eisdir"
      incomplete!(started, 1)
    end

    test "one that is not JSON", %{dir: dir} do
      for text <- ["", "{", <<255>>, ~s("\\ud800"), "1e999999", String.duplicate("[", 100_000)] do
        bad!(dir, "bad", text)
        incomplete!(start!(dir), 1)
      end
    end

    test "one that is no valid record", %{dir: dir} do
      valid = Jason.decode!(record("bad", @named))

      for other <- [
            nil,
            1,
            [],
            "app",
            %{},
            Map.delete(valid, "app_name"),
            Map.delete(valid, "release_snapshot"),
            Map.delete(valid, "updated_at"),
            %{valid | "app_name" => 1},
            %{valid | "updated_at" => "1"}
          ] do
        bad!(dir, "bad", Jason.encode!(other))
        incomplete!(start!(dir), 1)
      end
    end

    test "each of them is counted, beside records that load", %{dir: dir} do
      good!(dir, "good")
      bad!(dir, "bad-1", :unreadable)
      bad!(dir, "bad-2", :not_json)
      name = incomplete!(start!(dir), 2)
      assert apps(name) == ["good"]

      bad!(dir, "bad-3", "{}")
      incomplete!(start!(dir), 3)
    end

    test "before a good one and after it", %{dir: dir} do
      good!(dir, "good")
      bad!(dir, "bad")

      for files <- [["bad.json", "good.json"], ["good.json", "bad.json"]] do
        name = incomplete!(start!(dir, ls: fn ^dir -> {:ok, files} end), 1)
        assert apps(name) == ["good"]
      end
    end
  end

  describe "a listing that failed [L2, L4]" do
    test "whatever the error", %{dir: dir} do
      good!(dir, "good")

      for reason <- [:enoent, :eacces, :eio, {:no_translation, <<255>>}] do
        {_, log} = started = start!(dir, ls: fn ^dir -> {:error, reason} end)
        assert log =~ "[error] Deploy.Registry could not list #{dir}: #{inspect(reason)}"
        name = incomplete!(started, 0)
        assert apps(name) == []
      end
    end
  end

  describe "a complete load [L2, L3, L4]" do
    test "a directory that the start creates", %{dir: dir} do
      refute File.exists?(dir)
      {name, _} = complete!(start!(dir))
      assert File.dir?(dir)
      assert apps(name) == []
    end

    test "an empty directory", %{dir: dir} do
      File.mkdir_p!(dir)
      complete!(start!(dir))
    end

    test "records that all load, and the count goes on as before", %{dir: dir} do
      good!(dir, "one")
      good!(dir, "two", "vm-2")
      {name, epoch} = complete!(start!(dir))
      assert apps(name) == ["one", "two"]

      assert {:ok, _} =
               Registry.put(name, "one", %{release_snapshot: "s", service_vm_id: @named})

      assert Registry.generation(name, @named) == {:ok, %{count: 1, epoch: epoch}}
      assert Registry.generation(name, @unnamed) == {:ok, %{count: 0, epoch: epoch}}
    end

    test "a file whose name does not end in .json is not looked at", %{dir: dir} do
      good!(dir, "good")

      for other <- ["app.json.tmp", "json", "README", "app.json~"],
          do: File.write!(Path.join(dir, other), "{")

      {name, _} = complete!(start!(dir))
      assert apps(name) == ["good"]
    end
  end

  describe "the whole epoch [L3]" do
    setup %{dir: dir} do
      good!(dir, "good")
      bad!(dir, "bad")
      {:ok, name: incomplete!(start!(dir), 1)}
    end

    defp put!(name, app, vm) do
      {:ok, entry} = Registry.put(name, app, %{release_snapshot: "snap-2", service_vm_id: vm})
      entry
    end

    test "a read does not end it", %{name: name} do
      for _ <- 1..3 do
        assert {:ok, %{service_vm_id: @named}} = Registry.get(name, "good")
        assert Registry.get(name, "bad") == {:error, :not_found}
        assert apps(name) == ["good"]
        refuses!(name)
      end
    end

    test "a write of the skipped app's name does not end it", %{dir: dir, name: name} do
      put!(name, "bad", @unnamed)
      refuses!(name)
      assert {:ok, %{service_vm_id: @unnamed}} = Registry.get(name, "bad")
      assert apps(name) == ["bad", "good"]
      assert %{"app_name" => "bad"} = Jason.decode!(File.read!(Path.join(dir, "bad.json")))
    end

    test "a write of another app does not end it, and is counted", %{name: name} do
      first = put!(name, "good", @named)
      refuses!(name)
      second = put!(name, "good", @named)
      refuses!(name)
      assert %{count: 1, epoch: epoch} = first.displacement
      assert %{count: 2, epoch: ^epoch} = second.displacement
    end

    test "an edit of a domain does not end it", %{name: name} do
      operator = %{user_id: "localhost"}
      assert {:ok, _} = Registry.set_domain(name, "good", "a.example.com", :set_domain, operator)
      refuses!(name)
      assert {:ok, %{custom_domain: "a.example.com"}} = Registry.get(name, "good")
    end

    test "a delete does not end it", %{dir: dir, name: name} do
      for app <- ["good", "bad"] do
        assert Registry.delete(name, app) == :ok
        refute File.exists?(Path.join(dir, app <> ".json"))
        refuses!(name)
      end

      assert apps(name) == []
    end
  end

  describe "a start after it [L1, L3]" do
    test "is judged by itself: one of two repaired, then both", %{dir: dir} do
      name = :"complete_load_again_#{System.unique_integer([:positive])}"
      child = %{id: name, start: {Registry, :start_link, [[name: name, dir: dir]]}}

      again = fn ->
        _ = stop_supervised(name)
        {name, capture_log(fn -> start_supervised!(child) end)}
      end

      epoch_of_put = fn ->
        put!(name, "good", @named).displacement.epoch
      end

      good!(dir, "good")
      bad!(dir, "bad-1")
      bad!(dir, "bad-2")

      incomplete!(again.(), 2)
      first = epoch_of_put.()

      good!(dir, "bad-1")
      incomplete!(again.(), 1)
      second = epoch_of_put.()

      good!(dir, "bad-2")
      {^name, third} = complete!(again.())
      assert apps(name) == ["bad-1", "bad-2", "good"]
      assert length(Enum.uniq([first, second, third])) == 3

      # And the other way: a file that goes bad under a registry that was complete.
      File.write!(Path.join(dir, "bad-2.json"), "{")
      assert {:ok, %{count: 0, epoch: ^third}} = Registry.generation(name, @named)
      incomplete!(again.(), 1)
    end
  end
end
