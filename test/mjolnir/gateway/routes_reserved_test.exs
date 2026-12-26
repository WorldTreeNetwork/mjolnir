defmodule Mjolnir.Gateway.RoutesReservedTest do
  # Call delivery review 2026-12-26, finding 3. The gateway rejects its WHOLE configuration when a
  # generated TCP route has the same (apex, subdomain) as the operator's protected unix: route.
  # A reload then keeps the old table, and the next gateway restart serves nothing. So no
  # generated route may name the call origin's host.
  use ExUnit.Case, async: false

  import ExUnit.CaptureLog

  alias Mjolnir.Deploy.Registry.Entry
  alias Mjolnir.Gateway.Routes

  @apexes ["vm.worldtree.network", "calls.example.org"]

  defp entry(attrs),
    do: struct!(%Entry{app_name: "app", release_snapshot: "snap", updated_at: 0}, attrs)

  defp entries do
    [
      entry(
        app_name: "squatter",
        custom_domain: "call.calls.example.org",
        port: 3000,
        service_vm_id: "vm1"
      ),
      entry(
        app_name: "fine",
        custom_domain: "app.vm.worldtree.network",
        port: 3000,
        service_vm_id: "vm3"
      )
    ]
  end

  defp keys(routes), do: Enum.map(routes, &{&1.subdomain, &1.apex})
  @squat {"call", "calls.example.org"}
  @fine {"app", "vm.worldtree.network"}

  setup do
    saved = Application.get_env(:mjolnir, :call_origin)

    on_exit(fn ->
      if saved == nil,
        do: Application.delete_env(:mjolnir, :call_origin),
        else: Application.put_env(:mjolnir, :call_origin, saved)
    end)

    Application.delete_env(:mjolnir, :call_origin)
    :ok
  end

  defp build(reserved) do
    Routes.build_routes(entries(), [], ["vm1", "vm3"], @apexes, fn _ -> "10.0.0.9" end, reserved)
  end

  test "reserved_hosts/0 is the configured call origin's host, or nothing" do
    assert Routes.reserved_hosts() == []
    Application.put_env(:mjolnir, :call_origin, "https://Call.Calls.Example.org:8443")
    assert Routes.reserved_hosts() == ["call.calls.example.org"]
    Application.put_env(:mjolnir, :call_origin, "not an origin")
    assert Routes.reserved_hosts() == []
  end

  test "an app asking for the call hostname gets no route, and the refusal is loud" do
    log = capture_log(fn -> assert keys(build(["call.calls.example.org"])) == [@fine] end)
    assert log =~ "REFUSING route for call.calls.example.org"
    assert log =~ "squatter"
    assert log =~ "reserved for the protected call origin"
  end

  test "case and a trailing dot in the reserved name do not open it" do
    capture_log(fn -> assert keys(build(["Call.CALLS.example.org."])) == [@fine] end)
  end

  test "with nothing reserved the same entries route as before" do
    assert keys(build([])) == [@squat, @fine]
  end

  test "build_routes/5 and render_and_reload/1 apply the configured reservation" do
    Application.put_env(:mjolnir, :call_origin, "https://call.calls.example.org")

    path =
      Path.join(System.tmp_dir!(), "routes-reserved-#{System.unique_integer([:positive])}.toml")

    on_exit(fn -> File.rm(path) end)

    capture_log(fn ->
      five = Routes.build_routes(entries(), [], ["vm1", "vm3"], @apexes, fn _ -> "10.0.0.9" end)
      assert keys(five) == [@fine]

      {:ok, routes} =
        Routes.render_and_reload(
          registry_entries: entries(),
          extra_domains: [],
          running_vm_ids: ["vm1", "vm3"],
          apexes: @apexes,
          ip_resolver: fn _ -> "10.0.0.9" end,
          path: path,
          reload: fn -> :ok end
        )

      assert keys(routes) == [@fine]
    end)

    refute File.read!(path) =~ ~r/subdomain = "call"/i
    assert File.read!(path) =~ ~s(subdomain = "app")
  end
end
