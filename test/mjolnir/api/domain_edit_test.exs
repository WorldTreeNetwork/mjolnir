defmodule Mjolnir.API.DomainEditTest do
  @moduledoc """
  A domain edit as the API makes it (`add-domain-edit-on-current-row`): through
  the router, held between its read of the row and its write, and `Domains` by
  itself. The names in brackets are the conditions of D3 and the TA lines.
  """

  use ExUnit.Case, async: false

  import ExUnit.CaptureLog
  import Plug.Conn
  import Plug.Test

  alias Mjolnir.API.{Adopt, Domains, Router}
  alias Mjolnir.Deploy.Registry
  alias Mjolnir.Gateway.RouteReconciler
  alias Mjolnir.Test.GatewayCutover, as: Cutover
  alias Mjolnir.Test.GatewaySim
  alias Mjolnir.Test.OldCertPath

  @domain "app.example.com"
  @next "next.example.com"
  @wait 10_000

  @alice OldCertPath.person(1)
  @bob OldCertPath.person(2)
  @operator "localhost"

  setup do
    dir = Path.join(System.tmp_dir!(), "domain-edit-#{Mjolnir.VmId.generate()}")
    on_exit(fn -> File.rm_rf!(dir) end)
    {:ok, dir: dir, app: "edit-#{System.unique_integer([:positive])}"}
  end

  # ── The stand ──────────────────────────────────────────────────────────────

  defp put!(app, attrs) do
    on_exit(fn -> Registry.delete(app) end)

    fields = %{
      release_snapshot: "snap",
      service_vm_id: "vm-a",
      port: 3000,
      custom_domain: @domain,
      owner_id: @alice,
      guest_kind: "bun-microkernel",
      guest_pin: "pin",
      updated_at: 1
    }

    {:ok, _} = Registry.put(app, Map.merge(fields, attrs))
    row(app)
  end

  defp row(app) do
    case Registry.get(app) do
      {:ok, row} -> row
      {:error, :not_found} -> nil
    end
  end

  defp path(app) do
    slug = app |> String.downcase() |> String.replace(~r/[^a-z0-9_-]/, "_")
    Path.join(Application.fetch_env!(:mjolnir, :deploy_state_dir), slug <> ".json")
  end

  # The stored record, and the one that a row is stored as.
  defp stored(app), do: app |> path() |> File.read!() |> Jason.decode!()

  defp record(row) do
    for {key, value} <- Map.from_struct(row), key != :displacement, into: %{} do
      {Atom.to_string(key), value}
    end
  end

  defp count(vm) do
    {:ok, %{count: count}} = Registry.generation(vm)
    count
  end

  # What an edit of any of `apps` could change.
  defp state(apps, vms) do
    files = for app <- apps, file <- [path(app), path(app) <> ".tmp"], do: File.read(file)
    {files, Enum.map(apps, &row/1), Enum.map(vms, &count/1)}
  end

  defp forced_adoption!(app, vm, owner) do
    assert {:ok, %{owner_id: ^owner, service_vm_id: ^vm}} =
             Adopt.adopt(app, vm, 3000,
               force: true,
               owner_id: owner,
               release_snapshot: "adopted",
               ops: [vm_get: fn _ -> {:ok, %{}} end, reconcile: fn -> :ok end]
             )
  end

  # The effects of an edit but the registry's: they tell the test.
  defp effects(test, more \\ %{}) do
    Map.merge(
      %{
        apexes: fn -> {:ok, ["example.com"]} end,
        reserved_hosts: fn -> {:ok, MapSet.new()} end,
        cert_present: fn _ -> false end,
        reconcile: fn -> send(test, :reconciled) end
      },
      more
    )
  end

  # A read of the row that waits `:after` it was made, or `:before`.
  defp gate(test, at) do
    hold = fn ->
      send(test, {:held, self()})

      receive do
        :go -> :ok
      after
        @wait -> exit(:not_released)
      end
    end

    %{
      registry_get: fn app ->
        if at == :before, do: hold.()
        read = Registry.get(app)
        if at == :after, do: hold.()
        read
      end
    }
  end

  defp call(verb, app, who, fqdn) do
    body = if verb == :put, do: Jason.encode!(%{fqdn: fqdn})

    conn(verb, "/api/apps/#{app}/domain", body)
    |> put_req_header("content-type", "application/json")
    |> as(who)
    |> Router.call(Router.init([]))
  end

  defp as(conn, @operator), do: put_private(conn, :mjolnir_operator, true)
  defp as(conn, token), do: put_req_header(conn, "authorization", "Bearer " <> token)

  # Who signs is known to this process only, so the token is made in it.
  defp credential(@operator), do: @operator
  defp credential(user), do: OldCertPath.user_token(user)

  # The whole answer of an edit that nothing holds.
  defp answer(verb, app, who, fqdn \\ @next) do
    Process.put(:mjolnir_domain_ops, effects(self()))
    answer_of(call(verb, app, credential(who), fqdn))
  after
    Process.delete(:mjolnir_domain_ops)
  end

  defp answer_of(conn),
    do: {conn.status, get_resp_header(conn, "content-type"), conn.resp_body}

  # The answer of an edit during which `meanwhile` runs: the request has passed
  # the router's authorisation, and is held at its own read of the row.
  defp held(verb, app, who, opts \\ [], meanwhile) do
    test = self()
    who = credential(who)
    fqdn = Keyword.get(opts, :fqdn, @next)

    request =
      Task.async(fn ->
        ops = effects(test, gate(test, Keyword.get(opts, :at, :after)))
        Process.put(:mjolnir_domain_ops, ops)
        answer_of(call(verb, app, who, fqdn))
      end)

    assert_receive {:held, pid}, @wait
    result = meanwhile.()
    send(pid, :go)
    {Task.await(request, @wait), result}
  end

  # ── Races ──────────────────────────────────────────────────────────────────

  describe "a deploy between the read and the write [TA2, N1]" do
    setup do
      ctx = Cutover.start!()
      own = ctx.registry
      # The router reads the one registry of the controller.
      ctx = %{ctx | registry: Registry} |> Cutover.on_a!()
      put!("app", %{service_vm_id: ctx.a, custom_domain: Cutover.domain()})
      stop_supervised!(own)
      {:ok, ctx: ctx}
    end

    for {verb, domain} <- [put: @next, delete: nil] do
      test "#{verb}: the row names the new VM, and the old one stays stopped",
           %{dir: dir, ctx: ctx} do
        OldCertPath.signed_in(dir, fn ->
          reconciler = Cutover.reconciler!(ctx)

          {answer, {count_of_a, deployed}} =
            held(unquote(verb), "app", @alice, fn ->
              log =
                capture_log(fn ->
                  send(self(), {:run, Cutover.redeploy(ctx, reconciler: reconciler)})
                end)

              assert_received {:run, run}
              assert {:ok, _} = run.result
              assert run.a == :stopped, log
              {count(ctx.a), row("app")}
            end)

          assert {200, _, _} = answer
          assert_received :reconciled
          assert deployed.service_vm_id == ctx.b

          now = row("app")
          assert now == %{deployed | custom_domain: unquote(domain), updated_at: now.updated_at}
          assert stored("app") == record(now)
          assert count(ctx.a) == count_of_a
          assert count(ctx.b) == 2
          refute Process.alive?(ctx.vm_a)

          capture_log(fn -> RouteReconciler.publish(reconciler, 10_000) end)
          routes = File.read!(ctx.sim.path)
          refute routes =~ Cutover.ip_a()
          refute routes =~ ~s(subdomain = "app")

          if unquote(domain),
            do: assert(routes =~ ~s(subdomain = "next") and routes =~ Cutover.ip_b()),
            else: refute(routes =~ Cutover.ip_b())
        end)
      end
    end
  end

  describe "the row changed under the request [TA3, N2]" do
    for verb <- [:put, :delete], change <- [:adopted, :deleted, :created_again] do
      test "#{verb}, #{change}: the answer is that of a missing app and nothing is written",
           %{dir: dir, app: app} do
        put!(app, %{})

        OldCertPath.signed_in(dir, fn ->
          {answer, before} =
            held(unquote(verb), app, @alice, fn ->
              change!(unquote(change), app)
              state([app], ["vm-a", "vm-b"])
            end)

          assert state([app], ["vm-a", "vm-b"]) == before
          refute_received :reconciled

          if unquote(change) == :adopted do
            assert {200, _, _} = answer(unquote(verb), app, @operator)
            assert row(app).owner_id == @bob
          end

          Registry.delete(app)
          assert {404, _, _} = missing = answer(unquote(verb), app, @alice)
          assert answer == missing
          assert row(app) == nil
          refute File.exists?(path(app))
        end)
      end
    end

    defp change!(:adopted, app), do: forced_adoption!(app, "vm-b", @bob)
    defp change!(:deleted, app), do: :ok = Registry.delete(app)

    defp change!(:created_again, app) do
      :ok = Registry.delete(app)
      put!(app, %{owner_id: @bob, service_vm_id: "vm-b"})
    end

    for verb <- [:put, :delete] do
      test "#{verb}: another owner, and another name on the stored record", %{dir: dir, app: app} do
        shop = "Shop-" <> app
        apps = [shop, String.downcase(shop)]
        vms = ["vm-a", "vm-b", "vm-c"]
        put!(shop, %{})

        OldCertPath.signed_in(dir, fn ->
          {answer, before} =
            held(unquote(verb), shop, @alice, fn ->
              forced_adoption!(shop, "vm-b", @bob)
              put!(String.downcase(shop), %{service_vm_id: "vm-c", owner_id: @bob})
              state(apps, vms)
            end)

          assert state(apps, vms) == before
          refute_received :reconciled
          Registry.delete(shop)
          assert {404, _, _} = missing = answer(unquote(verb), shop, @alice)
          assert answer == missing
        end)
      end
    end

    test "a token for sites is refused for its scope", %{dir: dir, app: app} do
      put!(app, %{})

      OldCertPath.signed_in(dir, fn ->
        token = OldCertPath.sites_token(dir)
        before = state([app], ["vm-a"])
        for verb <- [:put, :delete], do: assert(%{status: 403} = call(verb, app, token, @next))
        assert state([app], ["vm-a"]) == before
      end)
    end
  end

  describe "two names, one stored record [TA4]" do
    test "the edit of the name it does not hold is a failed write that names nobody",
         %{dir: dir, app: app} do
      shop = "Shop-" <> app
      winner = String.downcase(shop)
      put!(shop, %{})
      put!(winner, %{service_vm_id: "vm-b", owner_id: @bob})
      before = state([shop, winner], ["vm-a", "vm-b"])

      OldCertPath.signed_in(dir, fn ->
        log =
          capture_log(fn ->
            for who <- [@alice, @operator] do
              assert {500, _, ~s({"error":"domain_set_failed"})} = answer(:put, shop, who)
              assert {500, _, ~s({"error":"domain_remove_failed"})} = answer(:delete, shop, who)
            end
          end)

        assert log =~ "row_identity"
        assert state([shop, winner], ["vm-a", "vm-b"]) == before
        refute_received :reconciled

        assert {200, _, _} = answer(:put, winner, @bob)
        assert row(winner).custom_domain == @next
        assert {200, _, _} = answer(:delete, winner, @bob)
        assert row(winner).custom_domain == nil
      end)
    end
  end

  describe "a former owner and a name under no apex [TA5]" do
    test "held before the read: 400 after a transfer, 404 after a deletion",
         %{dir: dir, app: app} do
      OldCertPath.signed_in(dir, fn ->
        for {change, status, error} <- [
              {:adopted, 400, "apex_not_registered"},
              {:deleted, 404, "app_not_found"}
            ] do
          put!(app, %{})

          {{got, _, body}, before} =
            held(:put, app, @alice, [at: :before, fqdn: "x.nowhere.dev"], fn ->
              change!(change, app)
              state([app], ["vm-a", "vm-b"])
            end)

          assert {got, Jason.decode!(body)["error"]} == {status, error}
          assert state([app], ["vm-a", "vm-b"]) == before
          refute_received :reconciled
        end
      end)
    end
  end

  # ── Domains by itself ──────────────────────────────────────────────────────

  # Effects that tell the test of each call, in order, on a row that is there.
  defp told(more \\ %{}) do
    test = self()
    row = %Registry.Entry{app_name: "app", release_snapshot: "s", updated_at: 1}

    tell = fn name, result ->
      send(test, {:called, name})
      result
    end

    ops =
      Map.merge(
        %{
          apexes: {:ok, ["example.com"]},
          reserved_hosts: {:ok, MapSet.new(["taken.example.com"])},
          registry_get: {:ok, row},
          registry_set_domain: {:ok, row}
        },
        more
      )

    %{
      apexes: fn -> tell.(:apexes, ops.apexes) end,
      reserved_hosts: fn -> tell.(:reserved_hosts, ops.reserved_hosts) end,
      registry_get: fn _ -> tell.(:registry_get, ops.registry_get) end,
      registry_set_domain: fn app, domain, action, actor ->
        send(test, {:written, app, domain, action, actor})
        tell.(:registry_set_domain, ops.registry_set_domain)
      end,
      cert_present: fn _ -> false end,
      reconcile: fn -> tell.(:reconcile, :ok) end
    }
  end

  defp calls do
    receive do
      {:called, name} -> [name | calls()]
    after
      0 -> []
    end
  end

  defp set(fqdn, ops), do: Domains.set_domain("app", fqdn, actor: %{user_id: "u"}, ops: ops)

  describe "the actor and the action [N2]" do
    test "each function writes for the actor given, and by its own action" do
      actor = %{user_id: "somebody"}
      assert {:ok, _} = Domains.set_domain("app", @next, actor: actor, ops: told())
      assert_received {:written, "app", @next, :set_domain, ^actor}
      assert {:ok, _} = Domains.remove_domain("app", actor: actor, ops: told())
      assert_received {:written, "app", nil, :remove_domain, ^actor}
    end

    test "without an actor nothing is read" do
      assert_raise KeyError, fn -> Domains.set_domain("app", @next, ops: told()) end
      assert_raise KeyError, fn -> Domains.remove_domain("app", ops: told()) end
      assert calls() == []
    end
  end

  describe "the arguments" do
    @actor %{user_id: "localhost"}

    test "a set for an app that is no string has no effect" do
      for app <- [:app, nil, 1] do
        assert_raise FunctionClauseError, fn ->
          Domains.set_domain(app, @next, actor: @actor, ops: told())
        end
      end

      assert calls() == []
    end

    test "a set of a name that is no string has no effect" do
      for fqdn <- [nil, :app, 1] do
        assert_raise FunctionClauseError, fn ->
          Domains.set_domain("app", fqdn, actor: @actor, ops: told())
        end
      end

      assert calls() == []
    end

    test "a removal for an app that is no string has no effect" do
      for app <- [:app, nil, 1] do
        assert_raise FunctionClauseError, fn ->
          Domains.remove_domain(app, actor: @actor, ops: told())
        end
      end

      assert calls() == []
    end

    test "the option wins over the map of the process [D5]" do
      Process.put(:mjolnir_domain_ops, told(%{registry_get: {:error, :not_found}}))
      assert {:ok, _} = set(@next, told())
      assert Domains.remove_domain("app", actor: @actor) == {:error, :not_found}
    end
  end

  describe "the refusals before the write [TA5]" do
    test "a name that is no canonical host is refused before anything is read [N3]" do
      for name <- ["NOT A HOST", "App.example.com", "app.example.com.", ""] do
        assert set(name, told()) == {:error, :invalid_fqdn}
        assert calls() == []
      end
    end

    # What the first check says; a second one sees another configuration.
    defp checked do
      test = self()
      {:ok, seen} = Agent.start_link(fn -> 0 end)
      route = %{"fqdn" => "taken.example.com", "backend" => "10.0.0.50:80"}

      runner = fn ["config", "check" | _] ->
        first? = Agent.get_and_update(seen, &{&1 == 0, &1 + 1})
        send(test, :checked)

        body = %{
          "version" => 1,
          "digest" => String.duplicate("ab", 32),
          "apexes" => [%{"suffix" => if(first?, do: "example.com", else: "nowhere.dev")}],
          "hosts" =>
            if(first?, do: [GatewaySim.host(Map.put(route, "source", "gateway.toml"))], else: []),
          "names" => []
        }

        {:ok, Jason.encode!(body), "", 0}
      end

      told()
      |> Map.drop([:apexes, :reserved_hosts])
      |> Map.put(:check_opts, runner: runner, routes_enabled: true)
    end

    test "the reserved hosts and the apexes come from one check [N4]" do
      assert {:ok, _} = set(@next, checked())
      assert calls() == [:registry_get, :registry_set_domain, :reconcile]
      assert_received :checked
      refute_received :checked
    end

    test "a host that the check reserves is refused before the app is looked for [N4, N6]" do
      assert set("taken.example.com", checked()) == {:error, :host_reserved}
      assert calls() == []
      assert_received :checked
      refute_received :checked
    end

    test "a configuration that cannot be read refuses [N5]" do
      unreadable = {:error, :gateway_config_unreadable}

      for more <- [%{apexes: unreadable}, %{reserved_hosts: unreadable}] do
        assert set(@next, told(more)) == unreadable
        called = calls()
        refute :registry_set_domain in called
        refute :reconcile in called
      end

      ops =
        told()
        |> Map.drop([:apexes, :reserved_hosts])
        |> Map.put(:check_opts, runner: fn _ -> {:ok, "", "no", 1} end, routes_enabled: true)

      capture_log(fn -> assert set(@next, ops) == unreadable end)
      assert calls() == []
    end

    test "a reserved host is refused [N6]" do
      assert set("taken.example.com", told()) == {:error, :host_reserved}
      assert calls() == [:apexes, :reserved_hosts]
    end

    test "a name under no apex is refused [N7]" do
      assert set("x.nowhere.dev", told()) ==
               {:error, {:apex_not_registered, "x.nowhere.dev", ["example.com"]}}

      assert calls() == [:apexes, :reserved_hosts, :registry_get]
    end

    test "each refusal comes before the next one [N10]" do
      unreadable = {:error, :gateway_config_unreadable}
      missing = {:error, :not_found}
      taken = {:ok, MapSet.new(["x.nowhere.dev"])}
      refused = {:error, :enospc}
      all = %{registry_get: missing, registry_set_domain: refused, reserved_hosts: taken}

      assert set("X.nowhere.dev", told(Map.put(all, :apexes, unreadable))) ==
               {:error, :invalid_fqdn}

      assert set("x.nowhere.dev", told(Map.put(all, :apexes, unreadable))) == unreadable
      assert set("x.nowhere.dev", told(all)) == {:error, :host_reserved}

      open = Map.delete(all, :reserved_hosts)
      assert set("x.nowhere.dev", told(open)) == missing

      there = Map.delete(open, :registry_get)
      assert {:error, {:apex_not_registered, _, _}} = set("x.nowhere.dev", told(there))
      assert set(@next, told(there)) == {:error, {:registry_failed, :enospc}}
    end
  end

  describe "the reconciliation [N8]" do
    test "once after a write, and never after a write that was refused or failed" do
      remove = fn ops -> Domains.remove_domain("app", actor: %{user_id: "u"}, ops: ops) end

      for edit <- [&set(@next, &1), remove] do
        assert {:ok, _} = edit.(told())
        assert Enum.count(calls(), &(&1 == :reconcile)) == 1

        for {reason, answer} <- [
              {:not_found, :not_found},
              {:row_identity, {:registry_failed, :row_identity}},
              {{:error, :enospc}, {:registry_failed, {:error, :enospc}}}
            ] do
          assert edit.(told(%{registry_set_domain: {:error, reason}})) == {:error, answer}
          assert List.last(calls()) == :registry_set_domain
        end

        assert edit.(told(%{registry_get: {:error, :not_found}})) == {:error, :not_found}
        refute :reconcile in calls()
      end
    end
  end

  describe "the lists of two owners [N9]" do
    test "each sees their own app with its own fields, and their own certificate",
         %{dir: dir, app: app} do
      n = System.unique_integer([:positive])

      mine = %{
        app: app <> "-1",
        owner: @alice,
        host: "one-#{n}.example.com",
        vm: "vm-1",
        port: 1001
      }

      theirs = %{
        app: app <> "-2",
        owner: @bob,
        host: "two-#{n}.example.com",
        vm: "vm-2",
        port: 1002
      }

      for it <- [mine, theirs] do
        put!(it.app, %{
          service_vm_id: it.vm,
          port: it.port,
          custom_domain: it.host,
          owner_id: it.owner
        })
      end

      certs = for it <- [mine, theirs], do: %{host: it.host, not_after: nil}
      Process.put(:mjolnir_cert_ops, %{list_certs: fn -> {:ok, certs} end})

      # These two rows alone: another test may have left one in the registry.
      rows = fn -> Enum.filter(Registry.list(), &(&1.app_name in [mine.app, theirs.app])) end
      Process.put(:mjolnir_domain_ops, effects(self(), %{registry_list: rows}))

      OldCertPath.signed_in(dir, fn ->
        for it <- [mine, theirs] do
          token = credential(it.owner)
          assert [seen] = get(token, "/api/apps")["apps"]

          assert {seen["app_name"], seen["custom_domain"], seen["service_vm_id"], seen["port"]} ==
                   {it.app, it.host, it.vm, it.port}

          refute Map.has_key?(seen, "owner_id")
          assert [%{"host" => host}] = get(token, "/api/certs")["certs"]
          assert host == it.host
        end
      end)
    end

    defp get(token, path) do
      conn = conn(:get, path) |> as(token) |> Router.call(Router.init([]))
      assert conn.status == 200
      Jason.decode!(conn.resp_body)
    end
  end

  describe "the seams are a test's alone [TA6]" do
    test "nothing under lib or config writes the key, and no start gives a rename" do
      sources =
        for file <- Path.wildcard("{lib,config}/**/*.{ex,exs}"), do: {file, File.read!(file)}

      assert [{"lib/mjolnir/api/domains.ex", line}] =
               for(
                 {file, text} <- sources,
                 line <- String.split(text, "\n"),
                 line =~ "mjolnir_domain_ops",
                 do: {file, String.trim(line)}
               )

      assert line =~ "Process.get(:mjolnir_domain_ops)"

      {_, supervisor} = List.keyfind(sources, "lib/mjolnir/deploy/supervisor.ex", 0)
      refute supervisor =~ "rename"
    end
  end
end
