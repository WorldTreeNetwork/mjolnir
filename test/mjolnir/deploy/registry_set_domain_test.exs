defmodule Mjolnir.Deploy.RegistrySetDomainTest do
  @moduledoc """
  `Registry.set_domain/4` by itself (`add-domain-edit-on-current-row`, D1): the
  row as it is, the policy, the stored record, the file, the table, the count,
  in that order and in one callback. The names in brackets are the conditions of
  D3 and the TA lines of the change.
  """

  # Traces the registry's own functions, so nothing else may run beside it.
  use ExUnit.Case, async: false

  import ExUnit.CaptureLog

  alias Mjolnir.Deploy.Owner
  alias Mjolnir.Deploy.Registry

  @domain "app.example.com"
  @other "other.example.com"
  @operator %{user_id: "localhost"}
  @alice %{user_id: "alice"}
  @bob %{user_id: "bob"}
  @vm "vm-a"

  @edits [{@domain, :set_domain}, {nil, :remove_domain}]

  setup do
    dir = Path.join(System.tmp_dir!(), "set-domain-#{Mjolnir.VmId.generate()}")
    File.mkdir_p!(dir)
    on_exit(fn -> File.rm_rf!(dir) end)
    {:ok, dir: dir}
  end

  # A registry whose rename tells the test what it was given and what the table
  # held at that moment, and then does what `:set_domain_rename` answers.
  defp start!(dir, rename \\ &File.rename/2) do
    test = self()
    name = :"set_domain_#{System.unique_integer([:positive])}"

    seen = fn tmp, final ->
      send(test, {:rename, final, File.read!(tmp), table()})
      rename.(tmp, final)
    end

    start_supervised!(%{
      id: name,
      start: {Registry, :start_link, [[name: name, dir: dir, rename: seen]]}
    })

    name
  end

  # The rows of the process this runs in.
  defp table do
    [table] = for t <- :ets.all(), :ets.info(t, :owner) == self(), do: t
    Map.new(:ets.tab2list(table))
  end

  defp seed!(name, app, attrs \\ %{}) do
    fields = %{
      release_snapshot: "snap-1",
      service_vm_id: @vm,
      url: "https://first.example.com",
      custom_domain: @other,
      port: 3000,
      owner_id: "alice",
      stateful: true,
      guest_kind: "bun-microkernel",
      guest_pin: "pin-1",
      image_digest: "sha256:abc",
      image_path: "/images/abc",
      updated_at: 1
    }

    {:ok, _} = Registry.put(name, app, Map.merge(fields, attrs))
    {:ok, row} = Registry.get(name, app)
    row
  end

  defp count(name, vm) do
    {:ok, %{count: count}} = Registry.generation(name, vm)
    count
  end

  defp row(name, app) do
    case Registry.get(name, app) do
      {:ok, row} -> row
      {:error, :not_found} -> nil
    end
  end

  # Everything an edit may change: the files by name, the rows, the counts.
  defp state(name, dir, vms) do
    files = for file <- Enum.sort(File.ls!(dir)), do: {file, File.read!(Path.join(dir, file))}
    {files, Enum.sort(Registry.list(name)), for(vm <- vms, do: count(name, vm))}
  end

  # The file, as a registry that starts on it reads it.
  defp on_disk(dir, app) do
    name = :"reader_#{System.unique_integer([:positive])}"
    {:ok, pid} = Registry.start_link(name: name, dir: dir)
    row = row(name, app)
    GenServer.stop(pid)
    row
  end

  defp refused!(name, dir, vms, expected, edit) do
    before = state(name, dir, vms)
    pid = Process.whereis(name)
    assert edit.() == expected
    refute_received {:rename, _, _, _}
    assert state(name, dir, vms) == before
    assert Process.whereis(name) == pid
  end

  # ── What happens in the registry's process, in order ───────────────────────

  @watched [
    {{Registry, :lookup, 2}, [:local]},
    {{Registry, :bump, 2}, [:local]},
    {{Registry, :entry_from_map, 1}, [:local]},
    {{Mjolnir.Policy.App, :authorize, 3}, []},
    {{File, :read, 1}, []},
    {{File, :rename, 2}, []},
    {{:file, :open, 2}, []},
    {{:file, :write, 2}, []},
    {{:file, :sync, 1}, []},
    {{:ets, :insert, 2}, []}
  ]

  @steps %{
    lookup: :row,
    authorize: :policy,
    read: :read_record,
    entry_from_map: :decode_record,
    open: :open,
    write: :write,
    sync: :sync,
    rename: :rename,
    insert: :table,
    bump: :count
  }

  defp traced(name, fun) do
    pid = Process.whereis(name)
    {:module, :file} = Code.ensure_loaded(:file)
    {:module, _} = Code.ensure_loaded(Mjolnir.Policy.App)
    :erlang.trace(pid, true, [:call, :receive])
    for {mfa, flags} <- @watched, do: 1 = :erlang.trace_pattern(mfa, true, flags)

    try do
      result = fun.()
      ref = :erlang.trace_delivered(pid)
      assert_receive {:trace_delivered, ^pid, ^ref}
      {result, steps(pid)}
    after
      :erlang.trace(pid, false, [:call, :receive])
      for {mfa, flags} <- @watched, do: :erlang.trace_pattern(mfa, false, flags)
    end
  end

  defp steps(pid) do
    receive do
      {:trace, ^pid, :receive, {:"$gen_call", _, _}} -> [:call | steps(pid)]
      {:trace, ^pid, :receive, _} -> steps(pid)
      {:trace, ^pid, :call, {_, fun, _}} -> [Map.fetch!(@steps, fun) | steps(pid)]
    after
      0 -> []
    end
  end

  describe "the order [D1, R7]" do
    test "row, policy, record, file, table and count, in the one call", %{dir: dir} do
      name = start!(dir)
      seed!(name, "app")

      for {domain, action} <- @edits do
        {result, steps} =
          traced(name, fn -> Registry.set_domain(name, "app", domain, action, @alice) end)

        assert {:ok, %{custom_domain: ^domain}} = result

        assert steps ==
                 [:call, :row, :policy, :read_record, :decode_record] ++
                   [:open, :write, :sync, :rename, :table, :count]
      end
    end

    test "a refusal stops at the step that refuses", %{dir: dir} do
      name = start!(dir)
      seed!(name, "app")

      for {domain, action} <- @edits do
        edit = fn app, actor ->
          fn -> Registry.set_domain(name, app, domain, action, actor) end
        end

        assert {{:error, :not_found}, [:call, :row]} = traced(name, edit.("none", @operator))
        assert {{:error, :not_found}, [:call, :row, :policy]} = traced(name, edit.("app", @bob))
      end

      File.rm!(Path.join(dir, "app.json"))

      capture_log(fn ->
        assert {{:error, :row_identity}, [:call, :row, :policy, :read_record]} =
                 traced(name, fn ->
                   Registry.set_domain(name, "app", @domain, :set_domain, @alice)
                 end)
      end)
    end

    test "the table holds the old row at the rename, and the file has the new one", %{dir: dir} do
      name = start!(dir)
      old = seed!(name, "app")
      final = Path.join(dir, "app.json")

      assert {:ok, new} = Registry.set_domain(name, "app", @domain, :set_domain, @alice)
      assert_received {:rename, ^final, json, %{"app" => ^old}}
      assert Jason.decode!(json)["custom_domain"] == @domain
      assert row(name, "app") == new
    end

    test "a rename that fails leaves the file, the row, the count and no temporary file",
         %{dir: dir} do
      name = start!(dir, fn _, _ -> {:error, :exdev} end)
      old = seed!(name, "app")
      before = state(name, dir, [@vm])
      assert {[{"app.json", _}], _, [1]} = before

      for {domain, action} <- @edits do
        assert Registry.set_domain(name, "app", domain, action, @alice) ==
                 {:error, {:error, :exdev}}

        assert_received {:rename, _, _, %{"app" => ^old}}
        assert state(name, dir, [@vm]) == before
      end
    end
  end

  describe "what is written and what is left [TA1, R1]" do
    test "a set and a remove change the domain and the time of update alone", %{dir: dir} do
      name = start!(dir)
      old = seed!(name, "app")
      assert old.updated_at == 1

      for {{domain, action}, edits} <- Enum.with_index(@edits, 1) do
        since = System.os_time(:second)
        assert {:ok, new} = Registry.set_domain(name, "app", domain, action, @alice)
        assert new.updated_at >= since
        assert new == %{old | custom_domain: domain, updated_at: new.updated_at}
        assert row(name, "app") == new
        assert on_disk(dir, "app") == new
        assert count(name, @vm) == 1 + edits
      end
    end

    test "each edit replaces the time of update that the row had", %{dir: dir} do
      name = start!(dir)

      for {domain, action} <- @edits do
        seed!(name, "app")
        assert {:ok, new} = Registry.set_domain(name, "app", domain, action, @alice)
        assert new.updated_at > 1
      end
    end

    test "the count is that of the VM, whichever way the row spells its id", %{dir: dir} do
      name = start!(dir)
      uuid = UUID.uuid4()
      id = Mjolnir.VmId.storage_id(uuid)
      assert id != uuid
      seed!(name, "app", %{service_vm_id: uuid})
      seed!(name, "beside", %{service_vm_id: @vm})

      for {{domain, action}, edits} <- Enum.with_index(@edits, 1) do
        assert {:ok, %{service_vm_id: ^uuid}} =
                 Registry.set_domain(name, "app", domain, action, @alice)

        assert count(name, id) == 1 + edits
        assert count(name, uuid) == 1 + edits
        assert count(name, @vm) == 1
      end
    end

    test "a registry that started again has another epoch and no counts [R6]", %{dir: dir} do
      name = start!(dir)
      seed!(name, "app")
      assert {:ok, _} = Registry.set_domain(name, "app", @domain, :set_domain, @alice)
      assert {:ok, %{count: 2, epoch: epoch}} = Registry.generation(name, @vm)
      :ok = stop_supervised(name)

      again = start!(dir)
      assert row(again, "app").custom_domain == @domain
      assert {:ok, %{count: 0, epoch: other}} = Registry.generation(again, @vm)
      assert is_reference(other) and other != epoch
    end
  end

  describe "who may [TA1]" do
    test "a missing row is not found, for the operator too, and none is made", %{dir: dir} do
      name = start!(dir)

      for {domain, action} <- @edits, actor <- [@operator, @alice] do
        refused!(name, dir, [@vm], {:error, :not_found}, fn ->
          Registry.set_domain(name, "app", domain, action, actor)
        end)
      end

      assert File.ls!(dir) == []
    end

    test "a name that differs in case alone is a missing row [R12]", %{dir: dir} do
      name = start!(dir)
      seed!(name, "shop")

      for {domain, action} <- @edits, actor <- [@operator, @alice] do
        refused!(name, dir, [@vm], {:error, :not_found}, fn ->
          Registry.set_domain(name, "Shop", domain, action, actor)
        end)
      end
    end

    test "the operator edits any row, an owner their own in either spelling", %{dir: dir} do
      name = start!(dir)
      bytes = :crypto.strong_rand_bytes(32)
      hex = Base.encode16(bytes, case: :lower)
      seed!(name, "app", %{owner_id: hex})
      seed!(name, "unowned", %{owner_id: nil})

      for {domain, action} <- @edits do
        for {app, actor} <- [
              {"app", @operator},
              {"app", %{user_id: Owner.encode(bytes)}},
              {"unowned", @operator}
            ] do
          assert {:ok, %{custom_domain: ^domain}} =
                   Registry.set_domain(name, app, domain, action, actor)
        end
      end

      assert row(name, "app").owner_id == hex
    end

    test "everybody else is refused as not found, and nothing is written", %{dir: dir} do
      name = start!(dir)
      sites = "sites_token:abc"
      seed!(name, "app")
      seed!(name, "unowned", %{owner_id: nil})
      seed!(name, "sites", %{owner_id: sites})

      for {domain, action} <- @edits,
          {app, actor} <- [
            {"app", @bob},
            {"app", nil},
            {"app", %{}},
            {"app", %{user_id: nil}},
            {"app", %{user_id: 1}},
            {"app", %{user_id: <<255>>}},
            {"unowned", @alice},
            {"unowned", %{user_id: nil}},
            {"sites", %{user_id: sites}}
          ] do
        refused!(name, dir, [@vm], {:error, :not_found}, fn ->
          Registry.set_domain(name, app, domain, action, actor)
        end)
      end
    end

    test "an action that is not one of the two, or not with its domain, is refused",
         %{dir: dir} do
      name = start!(dir)
      seed!(name, "app")

      # The policy allows `:list` to every user, whoever owns the row.
      assert Mjolnir.Policy.App.authorize(:list, @bob, row(name, "app")) == :ok

      for {domain, action} <- [
            {@domain, :list},
            {nil, :list},
            {@domain, :deploy_new},
            {@domain, :deploy},
            {nil, :set_domain},
            {"", :set_domain},
            {5, :set_domain},
            {@domain, :remove_domain},
            {"", :remove_domain}
          ],
          actor <- [@bob, @alice, @operator] do
        refused!(name, dir, [@vm], {:error, :invalid_edit}, fn ->
          Registry.set_domain(name, "app", domain, action, actor)
        end)
      end
    end
  end

  describe "the arguments" do
    # JSON cannot hold it, and an exception in the writer would end the registry.
    test "a domain that is no text is refused, and the registry lives on", %{dir: dir} do
      name = start!(dir)
      seed!(name, "app")

      for domain <- [<<255>>, "app" <> <<0xC3>> <> ".example.com"],
          actor <- [@alice, @operator, @bob] do
        refused!(name, dir, [@vm], {:error, :invalid_edit}, fn ->
          Registry.set_domain(name, "app", domain, :set_domain, actor)
        end)
      end
    end

    test "a name that is no string does not reach the registry", %{dir: dir} do
      name = start!(dir)
      seed!(name, "app")
      before = state(name, dir, [@vm])

      for {domain, action} <- @edits, app <- [:app, nil, 1] do
        {_, steps} =
          traced(name, fn ->
            assert_raise FunctionClauseError, fn ->
              Registry.set_domain(name, app, domain, action, @operator)
            end
          end)

        assert steps == []
      end

      assert state(name, dir, [@vm]) == before
    end
  end

  describe "whose record [R12, TA4]" do
    setup %{dir: dir} do
      name = start!(dir)
      seed!(name, "Shop", %{service_vm_id: "vm-a", owner_id: "alice"})
      shop = seed!(name, "shop", %{service_vm_id: "vm-b", owner_id: "bob"})
      assert File.ls!(dir) == ["shop.json"]
      {:ok, name: name, shop: shop}
    end

    test "the app whose name the stored record does not hold is refused",
         %{dir: dir, name: name, shop: shop} do
      log =
        capture_log(fn ->
          for {domain, action} <- @edits, actor <- [@alice, @operator] do
            refused!(name, dir, ["vm-a", "vm-b"], {:error, :row_identity}, fn ->
              Registry.set_domain(name, "Shop", domain, action, actor)
            end)
          end
        end)

      assert length(Regex.scan(~r/\[error\]/, log)) == 4
      assert length(Regex.scan(~r/row_identity for "Shop".*"shop"/, log)) == 4

      # Before any edit of the winner, which would hide an earlier overwrite.
      again = start!(dir)
      assert Registry.list(again) == [shop]

      for {{domain, action}, edits} <- Enum.with_index(@edits, 1) do
        assert {:ok, new} = Registry.set_domain(name, "shop", domain, action, @bob)
        assert on_disk(dir, "shop") == new
        assert count(name, "vm-b") == 1 + edits
        assert count(name, "vm-a") == 1
      end
    end

    test "whom the policy refuses is not told of the other name",
         %{dir: dir, name: name} do
      # Another owner has `Shop` now, and `shop` has the stored record.
      seed!(name, "Shop", %{service_vm_id: "vm-a", owner_id: "carol"})
      seed!(name, "shop", %{service_vm_id: "vm-b", owner_id: "bob"})

      for {domain, action} <- @edits do
        assert capture_log(fn ->
                 refused!(name, dir, ["vm-a", "vm-b"], {:error, :not_found}, fn ->
                   Registry.set_domain(name, "Shop", domain, action, @alice)
                 end)
               end) == ""
      end
    end

    test "a record that is absent or that a start would not load is refused", %{dir: dir} do
      name = start!(dir)
      seed!(name, "app")
      path = Path.join(dir, "app.json")
      record = path |> File.read!() |> Jason.decode!()
      mistyped = Jason.encode!(%{record | "updated_at" => "SECRET"})
      assert Jason.decode!(mistyped)["app_name"] == "app"

      for {write, found} <- [
            {fn -> File.write!(path, mistyped) end, "invalid_record"},
            {fn -> File.write!(path, "SECRET{") end, "invalid json"},
            {fn -> File.rm!(path) end, "enoent"}
          ] do
        write.()

        log =
          capture_log(fn ->
            for {domain, action} <- @edits, actor <- [@alice, @operator] do
              refused!(name, dir, [@vm], {:error, :row_identity}, fn ->
                Registry.set_domain(name, "app", domain, action, actor)
              end)
            end
          end)

        assert length(Regex.scan(~r/row_identity for "app".*#{found}/, log)) == 4
        refute log =~ "SECRET"
      end
    end
  end

  describe "the writer on put's path [R7]" do
    test "a write that fails changes nothing and says so", %{dir: dir} do
      name = start!(dir)
      seed!(name, "app", %{service_vm_id: "vm-a"})
      path = Path.join(dir, "app.json")
      File.mkdir!(path <> ".tmp")
      before = {File.read!(path), row(name, "app"), count(name, "vm-a"), count(name, "vm-b")}

      capture_log(fn ->
        assert {:error, {:error, :eisdir}} =
                 Registry.put(name, "app", %{release_snapshot: "snap-2", service_vm_id: "vm-b"})
      end)

      assert {File.read!(path), row(name, "app"), count(name, "vm-a"), count(name, "vm-b")} ==
               before
    end

    test "put does not use the rename of the option", %{dir: dir} do
      name = start!(dir, fn _, _ -> {:error, :exdev} end)
      seed!(name, "app")
      refute_received {:rename, _, _, _}
      assert on_disk(dir, "app") == row(name, "app")
    end
  end
end
