defmodule Mjolnir.Gateway.VetoTest do
  @moduledoc """
  D9. The veto only keeps a VM. The byte comparison allows the added
  `finish_routed` clause, the one conjunct in `maybe_stop`, the
  `publish_route` clause that keeps the term, the veto helpers, and the hunks
  of `remove-elixir-gateway-parser` that ask typed rows, in their places.
  Everything else in the stop files matches 87eec25f. The router is that of
  87eec25f with the four hunks of `add-one-certificate-store` in their places.
  """

  use ExUnit.Case, async: false

  alias Mjolnir.Deploy.Registry
  alias Mjolnir.Deploy.Runtime

  @peer 4242
  @instance String.duplicate("ab", 16)
  @digest String.duplicate("cd", 32)
  @domain "app.worldtree.network"

  test "stop files match 87eec25f outside the veto hunks" do
    for file <- [
          "lib/mjolnir/vm.ex",
          "lib/mjolnir/deploy/vm_lock.ex",
          "lib/mjolnir/deploy/registry.ex",
          "lib/mjolnir/api/domains.ex"
        ] do
      {out, 0} = System.cmd("git", ["show", "87eec25f:#{file}"])
      assert File.read!(file) == out
    end

    {old, 0} = System.cmd("git", ["show", "87eec25f:lib/mjolnir/deploy/runtime.ex"])
    new = File.read!("lib/mjolnir/deploy/runtime.ex")

    assert new =~ "serves_new_only?(body, domain, new_ip, prev_ip, port) and\n"
    assert new =~ "serving_veto?(ops, evidence, domain, new_ip, prev_ip, port) and\n"
    assert new =~ "generation_holds?(ops, prev, report)"
    assert new =~ "maybe_stop(ops, app_name, report, domain, new_vm_id, port, body, :inference)"
    assert new =~ "if domain in omitted do"

    stripped =
      new
      |> String.replace(evidence_clause(), "", global: false)
      |> String.replace(", evidence) do", ") do", global: false)
      |> String.replace(
        "maybe_stop(ops, app_name, report, domain, new_vm_id, port, body, :inference)",
        "maybe_stop(ops, app_name, report, domain, new_vm_id, port, body)",
        global: false
      )
      |> String.replace(
        "              serving_veto?(ops, evidence, domain, new_ip, prev_ip, port) and\n",
        ""
      )
      |> String.replace(publish_clause(), "")
      |> strip_helpers()

    permitted =
      Enum.reduce(row_hunks(), old, fn {deployed, now}, text ->
        assert length(String.split(text, deployed)) == 2, "not one place:\n#{deployed}"
        String.replace(text, deployed, now)
      end)

    assert stripped == permitted
  end

  # The permitted router is built from 87eec25f, each hunk at the one place that
  # its surrounding lines name, and is compared whole.
  test "the router is 87eec25f with the hunks of the certificate store in their places" do
    {old, 0} = System.cmd("git", ["show", "87eec25f:lib/mjolnir/api/router.ex"])
    new = File.read!("lib/mjolnir/api/router.ex")
    permitted = permitted_router(old)
    assert new == permitted

    # The app list of the store, asked before the filter of the readable apps.
    apps = "        |> Mjolnir.API.CertStore.apps()\n"
    filter = "        |> Mjolnir.Policy.App.filter_readable(user)\n"

    moved = new |> String.replace(apps, "") |> String.replace(filter, apps <> filter)

    # The clause that issues for an app, without its authorization.
    unguarded =
      String.replace(
        new,
        "{:store, {:app, app} = subject} ->",
        "{:store, {:app, _} = subject} ->"
      )

    for {what, other} <- [
          moved: moved,
          repeated: String.replace(new, apps, apps <> apps),
          changed: unguarded,
          elsewhere: String.replace(new, "wildcard_not_supported", "wildcards_not_supported"),
          longer: new <> "\n"
        ] do
      assert other != new, "#{what}: nothing was changed"
      refute other == permitted, "#{what}"
    end
  end

  defp permitted_router(old) do
    Enum.reduce(router_hunks(), old, fn {before, lines, later, removed}, text ->
      place = before <> removed <> later
      assert length(String.split(text, place)) == 2, "not one place:\n#{place}"
      String.replace(text, place, before <> lines <> later)
    end)
  end

  test "a clean table stops the previous VM and a live route keeps it" do
    assert stops_of(favorable()) == ["vm-a"]
    assert stops_of(rival("other.worldtree.network", "10.0.0.1", 9)) == []
  end

  test "a timeout, a crash, a heap kill and a bad answer keep the VM and free the lock" do
    for serving <- [sleepy(), crashing(), heap(), bad_frame()] do
      ops = prepare(serving)
      assert {:ok, %{route: "pending"}} = start_app(ops)
      assert stops(ops) == []
      assert lock_free?("vm-a")
    end
  end

  test "a VM the veto kept is not stopped by a later replay" do
    ops = prepare(rival("other.worldtree.network", "10.0.0.1", 80))
    assert {:ok, %{route: "pending"}} = start_app(ops)

    # The first deploy has registered the new VM. Put the previous one back so
    # the same question is asked again, and assert it is still not stopped.
    assert {:ok, _} =
             ops.registry_put.("app", %{
               release_snapshot: "snap",
               service_vm_id: "vm-a",
               port: 3000,
               custom_domain: @domain
             })

    assert {:ok, %{route: "pending"}} = start_app(ops)
    assert stops(ops) == []
    assert lock_free?("vm-a")
  end

  test "port zero and a scoped address count as pointing at the previous VM" do
    assert stops_of(rival("other.worldtree.network", "10.0.0.1", 0)) == []

    scoped =
      host("other.worldtree.network", "10.9.9.9", 80, true)
      |> put_in(["tcp", "scope"], 1)

    assert stops_of(frame(answer(hosts: [ours(), scoped]))) == []
  end

  test "busy, refused, another instance, a lower generation and another digest keep the VM" do
    assert stops_of(
             frame(
               answer(
                 reload: %{"started" => 5, "finished" => 4, "rejected" => nil},
                 generation: 4
               )
             )
           ) ==
             []

    assert stops_of(
             frame(
               answer(
                 reload: %{
                   "started" => 5,
                   "finished" => 5,
                   "rejected" => %{"attempt" => 5, "kind" => "parse"}
                 },
                 generation: 4
               )
             )
           ) == []

    assert stops_of(frame(answer() |> Map.put("instance", String.duplicate("ef", 16)))) == []
    assert stops_of(frame(answer(generation: 1))) == []

    assert stops_of(frame(put_in(answer(), ["applied", "digest"], String.duplicate("ef", 32)))) ==
             []
  end

  test "no entry, a refusal, a foreign peer and a broken answer keep the VM" do
    assert stops_of(fn :lstat -> :absent end) == []

    assert stops_of(fn
             :lstat -> :socket
             {:request, _} -> {:error, :econnrefused}
           end) == []

    assert stops_of(fn
             :lstat -> :socket
             {:request, _} -> {:ok, "{\n", 9}
           end) == []

    assert stops_of(fn
             :lstat -> :socket
             {:request, _} -> {:ok, "{]\n", @peer}
           end) == []
  end

  test "under off the veto is not asked and the deployed decision stops the VM" do
    ops =
      prepare(fn _ -> flunk("asked") end)
      |> Map.put(:gateway_serving_query, :off)

    assert {:ok, result} = start_app(ops)
    refute Map.has_key?(result, :route)
    assert stops(ops) == ["vm-a"]
  end

  test "an unchanged confirmation asks the veto the same way" do
    assert stops_of(favorable(), {:unchanged, @instance, 2, @digest}) == ["vm-a"]

    assert stops_of(
             rival("other.worldtree.network", "10.0.0.1", 80),
             {:unchanged, @instance, 2, @digest}
           ) ==
             []
  end

  defp stops_of(serving, evidence \\ {:socket, @instance, 2, @digest}) do
    ops = prepare(serving, evidence)
    start_app(ops)
    stops(ops)
  end

  defp prepare(serving, evidence \\ {:socket, @instance, 2, @digest}) do
    reg = start_deploy_registry!()
    seed(reg)

    deploy_ops(reg,
      publish: fn -> {:ok, :confirmed, check_body(), [], evidence} end,
      serving: serving,
      unit_pids: fn -> {:ok, [@peer]} end
    )
  end

  defp favorable, do: frame(answer())

  defp rival(fqdn, ip, port), do: frame(answer(hosts: [ours(), host(fqdn, ip, port, true)]))

  defp frame(body) do
    fn
      :lstat -> :socket
      {:request, _} -> {:ok, Jason.encode!(body) <> "\n", @peer}
    end
  end

  defp sleepy do
    fn
      :lstat ->
        :socket

      {:request, _} ->
        Process.sleep(2_000)
        {:ok, Jason.encode!(answer()) <> "\n", @peer}
    end
  end

  defp crashing do
    fn
      :lstat -> :socket
      {:request, _} -> raise "worker boom"
    end
  end

  defp heap do
    fn
      :lstat ->
        :socket

      {:request, _} ->
        _big = String.duplicate("x", 80_000_000)
        :erlang.garbage_collect()
        {:ok, Jason.encode!(answer()) <> "\n", @peer}
    end
  end

  defp bad_frame do
    fn
      :lstat -> :socket
      {:request, _} -> {:ok, ~s({"v":1,"error":"too_large"}\n), @peer}
    end
  end

  defp lock_free?(vm) do
    key = {Mjolnir.VmId.storage_id(vm), self()}
    got = :global.set_lock(key, [node()], 0)
    if got, do: :global.del_lock(key)
    got
  end

  defp evidence_clause do
    """
          {:confirmed, body, omitted, evidence} when is_list(omitted) ->
            if domain in omitted do
              source = conflict(ops, app_name, domain, new_vm_id, port, body)
              keep_previous(ops, app_name, report, new_vm_id, source)
            else
              maybe_stop(ops, app_name, report, domain, new_vm_id, port, body, evidence)
            end

    """
  end

  # What stood there in 87eec25f, and what asks the rows of `Hosts` now.
  defp row_hunks do
    [
      {"""
             not Mjolnir.Gateway.Config.serves_unambiguous?(body, domain, new_ip, port) ->
       """,
       """
             not Mjolnir.Gateway.Hosts.served_alone?(
               Mjolnir.Gateway.Hosts.from_check(body),
               {domain, new_ip, port}
             ) ->
       """},
      {"""
                  Mjolnir.Gateway.Config.conflicting_source(body, domain, ip, port) do
       """,
       """
                  Mjolnir.Gateway.Hosts.rival_source(
                    Mjolnir.Gateway.Hosts.from_check(body),
                    {domain, ip, port}
                  ) do
       """},
      {"""
           hosts = Mjolnir.Gateway.Config.hosts_of(body)

           complete? =
             Enum.all?(hosts, fn host ->
               Mjolnir.Gateway.Config.host_complete?(host)
             end)

           complete? and is_binary(new_ip) and is_binary(prev_ip) and is_integer(port) and
             Mjolnir.Gateway.Config.serves_unambiguous?(body, domain, new_ip, port) and
             not Enum.any?(hosts, &points_at_previous?(&1, prev_ip))
       """,
       """
           hosts = Mjolnir.Gateway.Hosts.from_check(body)

           Mjolnir.Gateway.Hosts.served_alone?(hosts, {domain, new_ip, port}) and
             not Mjolnir.Gateway.Hosts.points_to?(hosts, prev_ip)
       """},
      {"""
         # An unparseable TCP backend counts as the previous VM. A unix socket and
         # an alias never do: production serves the call page that way.
         defp points_at_previous?(host, prev_ip) do
           kind = Mjolnir.Gateway.Config.host_field(host, "kind")

           cond do
             kind in ["alias", :alias] ->
               false

             true ->
               case Mjolnir.Gateway.Config.parse_backend(
                      Mjolnir.Gateway.Config.host_field(host, "backend")
                    ) do
                 {:ok, {:unix, _path}} -> false
                 {:ok, {ip, _port}} when is_binary(ip) -> ip == prev_ip
                 _ -> true
               end
           end
         end

       """, ""},
      {"""
       do: Mjolnir.Gateway.Config.normalize_addr(ip)
       """,
       """
       do: Mjolnir.Gateway.Hosts.address_text(ip)
       """}
    ]
  end

  defp strip_helpers(source) do
    start = "  # D9. Asked only for a socket or unchanged confirmation."
    finish = "  # The file that also declares the name, when the confirmed body shows one.\n"
    [head, rest] = String.split(source, start, parts: 2)
    [_helpers, tail] = String.split(rest, finish, parts: 2)
    head <> finish <> tail
  end

  defp publish_clause do
    """
            {:ok, :confirmed, body, omitted, evidence}
            when is_map(body) and is_list(omitted) and is_tuple(evidence) ->
              {:confirmed, body, omitted, evidence}

    """
  end

  defp start_deploy_registry! do
    dir = Path.join(System.tmp_dir!(), "veto-#{Mjolnir.VmId.generate()}")
    File.mkdir_p!(dir)
    on_exit(fn -> File.rm_rf(dir) end)
    name = :"veto_#{System.unique_integer([:positive])}"

    start_supervised!(%{
      id: name,
      start: {Registry, :start_link, [[name: name, dir: dir]]}
    })

    name
  end

  defp seed(name) do
    assert {:ok, _} =
             Registry.put(name, "app", %{
               release_snapshot: "snap",
               service_vm_id: "vm-a",
               port: 3000,
               custom_domain: @domain
             })
  end

  defp start_app(ops) do
    Runtime.start("app", "snap", %{start_command: "true", port: 3000},
      ops: ops,
      routes_enabled: true,
      custom_domain: nil,
      ticket_timeout: 1_000,
      gateway_domain: "vm.example"
    )
  end

  defp deploy_ops(name, extra) do
    {:ok, agent} = Agent.start_link(fn -> [] end)

    base = %{
      spawn: fn _ -> {:ok, %{id: "vm-b"}} end,
      get_ticket: fn _ -> {:ok, "ticket"} end,
      exec: fn _, _, _ -> {:ok, ""} end,
      registry_get: fn app -> Registry.get(name, app) end,
      registry_put: fn app, attrs -> Registry.put(name, app, attrs) end,
      guest_ip: fn
        "vm-b" -> "10.0.0.2"
        _ -> "10.0.0.1"
      end,
      generation: fn id -> Registry.generation(name, id) end,
      vm_state: fn id ->
        ip = if id == "vm-b", do: "10.0.0.2", else: "10.0.0.1"
        {:ok, %{state: :running, net_config: %{guest_ip: ip}}}
      end,
      unit_pids: fn -> {:ok, [@peer]} end,
      __agent: agent
    }

    merged = Map.merge(base, Map.new(extra))

    Map.put_new(merged, :stop_if, fn id, fun ->
      case merged.vm_state.(id) do
        {:ok, state} ->
          if fun.(state) == true do
            Agent.update(agent, &[{:stop, id} | &1])
            :ok
          else
            {:error, :not_confirmed}
          end

        _ ->
          {:error, :not_found}
      end
    end)
  end

  defp stops(ops), do: for({:stop, id} <- Agent.get(ops.__agent, &Enum.reverse/1), do: id)

  defp ours, do: host(@domain, "10.0.0.2", 3000, true)

  defp host(fqdn, ip, port, serving) do
    %{
      "fqdn" => fqdn,
      "kind" => "route",
      "source" => "gateway.d/apps.toml",
      "backend" => "#{ip}:#{port}",
      "serving" => serving,
      "tcp" => %{"ip" => ip, "port" => port}
    }
  end

  defp answer(opts \\ []) do
    %{
      "v" => 1,
      "instance" => Keyword.get(opts, :instance, @instance),
      "reload" =>
        Keyword.get(opts, :reload, %{"started" => 2, "finished" => 2, "rejected" => nil}),
      "applied" => %{
        "generation" => Keyword.get(opts, :generation, 2),
        "digest" => Keyword.get(opts, :digest, @digest),
        "apexes" => [%{"suffix" => "worldtree.network", "fallthrough" => "none"}],
        "hosts" => Keyword.get(opts, :hosts, [ours()])
      }
    }
  end

  defp check_body do
    %{
      "version" => 1,
      "digest" => @digest,
      "apexes" => [%{"suffix" => "worldtree.network"}],
      "hosts" => [
        %{
          "fqdn" => @domain,
          "kind" => "route",
          "backend" => "10.0.0.2:3000",
          "source" => "gateway.d/apps.toml",
          "tcp" => %{"ip" => "10.0.0.2", "port" => 3000}
        }
      ],
      "names" => []
    }
  end

  # The lines before the place, the text there now, the lines after it, and what
  # stood there. Every line but the second text's is of 87eec25f.
  defp router_hunks do
    [
      {"""
                   case Mjolnir.API.Domains.set_domain(app, fqdn) do
                     {:ok, result} ->
       """,
       """
                       json(conn, 200, Mjolnir.API.CertStore.domain(result))
       """,
       """

                     {:error, :not_found} ->
       """,
       """
                       json(conn, 200, result)
       """},
      {"""
               |> Mjolnir.Policy.App.filter_readable(user)
               |> Enum.map(&Map.delete(&1, :owner_id))
       """,
       """
               |> Mjolnir.API.CertStore.apps()
       """,
       """

             json(conn, 200, %{apps: apps})
       """, ""},
      {"""
             case conn.body_params["fqdn"] do
               fqdn when is_binary(fqdn) and fqdn != "" ->
       """,
       """
                 case Mjolnir.API.CertStore.subject(fqdn) || Mjolnir.API.Certs.resolve(fqdn) do
                   {:store, {:app, app} = subject} ->
                     authorize_app(conn, app, :issue_cert, fn _entry ->
                       issue_stored(conn, fqdn, subject)
                     end)

                   {:store, subject} ->
                     issue_stored(conn, fqdn, subject)

       """,
       """
                   {:app, entry} ->
                     authorize_app(conn, entry.app_name, :issue_cert, fn _entry ->
       """,
       """
                 case Mjolnir.API.Certs.resolve(fqdn) do
       """},
      {"""
             case Mjolnir.API.Certs.list() do
               {:ok, certs} ->
       """,
       """
                 {certs, partial} = Mjolnir.API.CertStore.extend(certs)

       """,
       """
                 visible =
                   Enum.filter(certs, fn cert ->
       """, ""},
      {"""
                     Mjolnir.API.Certs.include_cert?(cert, user, owned_hosts)
                   end)

       """,
       """
                 json(conn, 200, Map.merge(%{certs: visible}, partial))
       """,
       """

               {:error, reason} ->
                 Logger.error("Cert list failed: \#{inspect(reason)}")
       """,
       """
                 json(conn, 200, %{certs: visible})
       """},
      {"""
           json(conn, 500, %{error: "secrets_failed"})
         end

       """,
       """
         defp issue_stored(conn, fqdn, subject) do
           issue_json(conn, fqdn, Mjolnir.API.CertStore.issue(fqdn, subject, conn.assigns[:user_id]))
         end

       """,
       """
         defp issue_json(conn, fqdn, result) do
       """, ""},
      {"""
         defp issue_json(conn, fqdn, result) do
           case result do
       """,
       """
             {:ok, %{status: :pending} = body} ->
               json(conn, 202, body)

             {:error, {:refused, status, body}} ->
               json(conn, status, body)

             {:error, {:name_has_certificate_request, state}} ->
               json(conn, 409, Mjolnir.API.CertStore.claimed(fqdn, state))

       """,
       """
             {:ok, body} ->
               json(conn, 200, body)

             {:error, :wildcard_not_supported} ->
       """, ""}
    ]
  end
end
