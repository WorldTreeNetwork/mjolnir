defmodule Mjolnir.Gateway.VetoTest do
  @moduledoc """
  D9. The veto only keeps a VM. The byte comparison allows the added
  `finish_routed` clause, the one conjunct in `maybe_stop`, the
  `publish_route` clause that keeps the term, the veto helpers, and the hunks
  of `remove-elixir-gateway-parser` that ask typed rows, in their places.
  Everything else in the stop files matches 87eec25f, and `vm.ex` does with the hunks
  of `add-serialised-vm-stop`. The router is that of
  87eec25f with the four hunks of `add-one-certificate-store` and the two actors
  of `add-domain-edit-on-current-row` in their places, and the deploy registry with
  the hunks of the second, and after them those of `add-registry-complete-load`, in
  theirs. `api/domains.ex` is not compared any more:
  `Mjolnir.API.DomainEditTest` holds what it guards.
  """

  use ExUnit.Case, async: false

  alias Mjolnir.Deploy.Registry
  alias Mjolnir.Deploy.Runtime

  @peer 4242
  @instance String.duplicate("ab", 16)
  @digest String.duplicate("cd", 32)
  @domain "app.worldtree.network"

  test "stop files match 87eec25f outside the veto hunks" do
    {out, 0} = System.cmd("git", ["show", "87eec25f:lib/mjolnir/deploy/vm_lock.ex"])
    assert File.read!("lib/mjolnir/deploy/vm_lock.ex") == out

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

  # `add-serialised-vm-stop`, D8.
  test "the VM is 87eec25f with the hunks of the stop that expires in their places" do
    {old, 0} = System.cmd("git", ["show", "87eec25f:lib/mjolnir/vm.ex"])
    new = File.read!("lib/mjolnir/vm.ex")
    permitted = permitted(old, vm_hunks())
    assert new == permitted

    {_, clause, _, _} = Enum.find(vm_hunks(), &(elem(&1, 1) =~ "{:stop_by, expiry}"))
    before = "  # Runs the vsock round-trip OFF the GenServer (mjolnir-8ie).\n"
    exact = "    case Registry.lookup(Mjolnir.VMRegistry, vm_id) do\n      [] ->\n"

    for {what, other} <- [
          moved: new |> String.replace(clause, "") |> String.replace(before, clause <> before),
          repeated: String.replace(new, clause, clause <> clause),
          unexpiring:
            String.replace(
              new,
              "not in_time?(System.monotonic_time(:millisecond), expiry) ->",
              "is_nil(expiry) ->"
            ),
          # The lines beside a hunk.
          surroundings:
            String.replace(
              new,
              "  # Persistent secrets and restart_policy: :never cannot go dormant\n",
              ""
            ),
          # `registered/1` without its second lookup.
          exact_only: String.replace(new, exact, exact <> "        [] ->\n"),
          longer: new <> "\n"
        ] do
      assert other != new, "#{what}: nothing was changed"
      refute other == permitted, "#{what}"
    end
  end

  # The permitted registry is built as the permitted router below: each hunk at the
  # one place that its surrounding lines name, and the whole compared.
  test "the registry is 87eec25f with the hunks of the domain edit in their places" do
    {old, 0} = System.cmd("git", ["show", "87eec25f:lib/mjolnir/deploy/registry.ex"])
    new = File.read!("lib/mjolnir/deploy/registry.ex")
    permitted = permitted(old, registry_hunks())
    assert new == permitted

    # Any action with any domain.
    guard = """
    , _from, state)
          when (action == :set_domain and is_binary(domain) and domain != "") or
                 (action == :remove_domain and is_nil(domain)) do
    """

    # The reader of the stored record, among the clauses of the calls.
    {_, reader, _, _} = Enum.find(registry_hunks(), &(elem(&1, 1) =~ "defp read_record"))
    clause = "  def handle_call({:get, app_name}, _from, %{table: table} = state) do\n"
    moved = new |> String.replace(reader, "") |> String.replace(clause, reader <> clause)

    # Outside the hunks: a record with every key, whatever their types.
    typed =
      "\n         when is_binary(app_name) and is_binary(snap) and is_integer(updated_at) <- map"

    for {what, other} <- [
          any_action: String.replace(new, guard, ", _from, state) do\n"),
          moved: moved,
          untyped: String.replace(new, typed, " <- map"),
          longer: new <> "\n"
        ] do
      assert other != new, "#{what}: nothing was changed"
      refute other == permitted, "#{what}"
    end
  end

  test "a registry with an altered hunk of the complete load is not permitted" do
    {old, 0} = System.cmd("git", ["show", "87eec25f:lib/mjolnir/deploy/registry.ex"])
    new = File.read!("lib/mjolnir/deploy/registry.ex")
    permitted = permitted(old, registry_hunks())
    assert new == permitted

    {_, clause, _, _} = Enum.find(registry_hunks(), &(elem(&1, 1) =~ "{:generation, _vm_id}"))
    internals = "  ## Internals\n"
    moved = new |> String.replace(clause, "") |> String.replace(internals, clause <> internals)

    for {what, other} <- [
          # The count of this epoch, although a record was skipped.
          counted:
            String.replace(
              new,
              "{:reply, {:error, :incomplete_load}, state}",
              "{:reply, {:ok, %{count: 0, epoch: state.epoch}}, state}"
            ),
          no_clause: String.replace(new, clause, ""),
          # After the clause that answers the count.
          moved: moved,
          # The lines after the inserted clause, which no hunk touches.
          spelling:
            String.replace(new, "Map.get(counts, canonical(vm_id), 0)", "counts[vm_id] || 0"),
          longer: new <> "\n"
        ] do
      assert other != new, "#{what}: nothing was changed"
      refute other == permitted, "#{what}"
    end
  end

  # The permitted router is built from 87eec25f, each hunk at the one place that
  # its surrounding lines name, and is compared whole.
  test "the router is 87eec25f with the hunks of the two changes in their places" do
    {old, 0} = System.cmd("git", ["show", "87eec25f:lib/mjolnir/api/router.ex"])
    new = File.read!("lib/mjolnir/api/router.ex")
    permitted = permitted(old, router_hunks())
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

    # Each of the two edits, for the operator and for nobody.
    actor = "actor: %{user_id: conn.assigns[:user_id]}"
    operator = ~s(actor: %{user_id: "localhost"})

    for {what, other} <- [
          set_as_operator:
            String.replace(
              new,
              "                   #{actor}\n",
              "                   #{operator}\n"
            ),
          set_as_nobody:
            String.replace(new, ",\n                   #{actor}\n                 )", ")"),
          remove_as_operator:
            String.replace(new, "remove_domain(app, #{actor})", "remove_domain(app, #{operator})"),
          remove_as_nobody:
            String.replace(new, "remove_domain(app, #{actor})", "remove_domain(app)"),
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

  defp permitted(old, hunks) do
    Enum.reduce(hunks, old, fn {before, lines, later, removed}, text ->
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

  # As `router_hunks/0`: W2 and W3 of `add-serialised-vm-stop`, D8.
  defp vm_hunks do
    [
      # W2, the lookup.
      {~S'''
             [] ->
               {:error, :not_found}
           end
         end

       ''',
       ~S'''
         @doc """
         The registered process of `vm_id`, looked up by the exact id and then by the
         canonical one. Raises `ArgumentError` while the registry itself is restarting.
         """
         @spec registered_process(vm_id()) :: pid() | nil
         def registered_process(vm_id) do
           case registered(vm_id) do
             [{pid, _}] -> pid
             [] -> nil
           end
         end

       ''',
       ~S'''
         @doc "Allow `xid` to open this VM's terminal without becoming the owner."
       ''', ""},
      # W3, the comparison and the clause.
      {~S'''
         defp reply_queued_await_boot(_state, _reply), do: :ok

       ''',
       ~S'''
         @doc "Whether a request that expires at `expiry` is in time at `now`. At the expiry it is."
         @spec in_time?(integer(), integer()) :: boolean()
         def in_time?(now, expiry), do: now <= expiry

       ''',
       ~S'''
         @impl true
         def handle_call(:await_boot, _from, %{state: :running} = state) do
       ''', ""},
      {~S'''
         def handle_call(:get_state, _from, state) do
           {:reply, state, state}
         end

       ''',
       ~S'''
         # A stop that is void after `expiry`, a reading of this node's monotonic clock in
         # milliseconds: whoever sent it may have given up long before this process is
         # free to take it. The answer leaves before the stop begins, and the stop tuple
         # carries none, because OTP would send that one after `terminate/2`.
         def handle_call({:stop_by, expiry}, from, state) do
           cond do
             not in_time?(System.monotonic_time(:millisecond), expiry) ->
               {:reply, {:refused, :expired}, state}

             state.state != :running ->
               {:reply, {:refused, :not_running}, state}

             true ->
               GenServer.reply(from, :accepted)
               {:stop, :normal, state}
           end
         end

       ''',
       ~S'''
         # Persistent secrets and restart_policy: :never cannot go dormant
       ''', ""}
    ]
  end

  # As `router_hunks/0`: P1 to P5 of `add-domain-edit-on-current-row`, D3. Another
  # change of the file adds its own hunks to these.
  defp registry_hunks do
    [
      # P1, the function.
      {~S'''
         def delete(server \\ __MODULE__, app_name) when is_binary(app_name) do
           GenServer.call(server, {:delete, app_name})
         end

       ''',
       ~S'''
         @doc """
         Set (`:set_domain`) or clear (`:remove_domain`, with `nil`) the domain of an
         app, on its row as it is when the registry makes the change and only if
         `actor` may do that to it then. Every other field but `updated_at` stays.

         `{:error, :not_found}` is a missing row and an actor whom `Mjolnir.Policy.App`
         refuses. `{:error, :row_identity}`: the stored record that would be replaced
         is absent, not readable, or another app's. `{:error, :invalid_edit}`: the
         action and the domain are not one of the two pairs above, or the domain is no
         valid UTF-8. After an error of this function nothing was changed.
         """
         @spec set_domain(GenServer.server(), String.t(), String.t() | nil, atom(), map() | nil) ::
                 {:ok, Entry.t()} | {:error, term()}
         def set_domain(server \\ __MODULE__, app_name, domain, action, actor)
             when is_binary(app_name) do
           GenServer.call(server, {:set_domain, app_name, domain, action, actor})
         end

       ''',
       ~S'''
         @doc """
         In-memory write count for `vm_id` and this process's epoch.
       ''', ""},
      # P2, the state.
      {~S'''
           load_from_disk(dir, table)

       ''',
       ~S'''
           {:ok,
            %{
              dir: dir,
              table: table,
              counts: %{},
              epoch: make_ref(),
              rename: Keyword.get(opts, :rename, &File.rename/2)
            }}
       ''',
       ~S'''
         end

         @impl true
         def handle_call({:put, app_name, attrs}, _from, %{dir: dir, table: table} = state) do
       ''',
       ~S'''
           {:ok, %{dir: dir, table: table, counts: %{}, epoch: make_ref()}}
       '''},
      # P3, the operation.
      {~S'''
               Logger.error("Deploy.Registry put failed for #{app_name}: #{inspect(err)}")
               {:reply, err, state}
           end
         end

       ''',
       ~S'''
         # The order is the rule: the row, the policy, whose record is stored, the
         # file, and only then the table and the count.
         def handle_call({:set_domain, app_name, domain, action, actor}, _from, state)
             when (action == :set_domain and is_binary(domain) and domain != "") or
                    (action == :remove_domain and is_nil(domain)) do
           %{dir: dir, table: table, rename: rename} = state

           # A domain that JSON cannot hold would end the registry at the writer.
           with {:text, true} <- {:text, is_nil(domain) or String.valid?(domain)},
                {:row, %Entry{} = current} <- {:row, lookup(table, app_name)},
                {:policy, :ok} <- {:policy, Mjolnir.Policy.App.authorize(action, actor, current)},
                {:record, {:ok, %Entry{app_name: ^app_name}}} <- {:record, read_record(dir, app_name)},
                entry = %{current | custom_domain: domain, updated_at: System.os_time(:second)},
                :ok <- write_atomic(entry, dir, rename) do
             :ets.insert(table, {app_name, entry})
             {:reply, {:ok, entry}, bump(state, entry.service_vm_id)}
           else
             {:text, false} ->
               {:reply, {:error, :invalid_edit}, state}

             {:row, nil} ->
               {:reply, {:error, :not_found}, state}

             {:policy, :error} ->
               {:reply, {:error, :not_found}, state}

             {:record, found} ->
               problem =
                 case found do
                   {:ok, %Entry{app_name: other}} -> "the stored record is of #{inspect(other)}"
                   {:error, reason} -> "the stored record: #{record_problem(reason)}"
                 end

               Logger.error("Deploy.Registry row_identity for #{inspect(app_name)}: #{problem}")
               {:reply, {:error, :row_identity}, state}

             {:error, _} = err ->
               {:reply, err, state}
           end
         end

         # Answered, because a call without a clause would end the registry and with it
         # every count.
         def handle_call({:set_domain, _app_name, _domain, _action, _actor}, _from, state) do
           {:reply, {:error, :invalid_edit}, state}
         end

       ''',
       ~S'''
         def handle_call({:get, app_name}, _from, %{table: table} = state) do
       ''', ""},
      # P4, the writer, with the rename it is given.
      {~S'''
         defp write_atomic(%Entry{app_name: app_name} = entry, dir) do
       ''',
       ~S'''
           _ = app_name
           write_atomic(entry, dir, &File.rename/2)
         end

         defp write_atomic(%Entry{app_name: app_name} = entry, dir, rename) do
       ''',
       ~S'''
           json = entry_to_json(entry)
       ''', ""},
      {~S'''
                :ok <- :file.close(io),
       ''',
       ~S'''
                :ok <- rename.(tmp, final) do
       ''',
       ~S'''
             :ok
       ''',
       ~S'''
                :ok <- File.rename(tmp, final) do
       '''},
      # P5, the reader of the stored record.
      {~S'''
               _ = File.rm(tmp)
               {:error, error}
           end
         end

       ''',
       ~S'''
         # The record a write for `app_name` would replace, read as a start reads it.
         defp read_record(dir, app_name) do
           with {:ok, bin} <- File.read(record_path(dir, app_name)),
                {:ok, map} <- Jason.decode(bin) do
             entry_from_map(map)
           end
         end

       ''',
       ~S'''
         defp entry_to_json(%Entry{} = entry) do
       ''', ""},
      # `add-registry-complete-load`, D3, after the hunks above.
      # The answer in the spec.
      {~S'''
         @spec generation(GenServer.server(), String.t()) ::
       ''',
       ~S'''
                 {:ok, %{count: non_neg_integer(), epoch: reference()}} | {:error, :incomplete_load}
       ''',
       ~S'''
         def generation(server \\ __MODULE__, vm_id) when is_binary(vm_id) do
       ''',
       ~S'''
                 {:ok, %{count: non_neg_integer(), epoch: reference()}}
       '''},
      # The load, with the listing it is given.
      {~S'''
           :ok = ensure_dir(dir)
       ''',
       ~S'''
           load = load_from_disk(dir, table, Keyword.get(opts, :ls, &File.ls/1))
       ''',
       ~S'''

           {:ok,
       ''',
       ~S'''
           load_from_disk(dir, table)
       '''},
      # Its result in the state that P2 above left.
      {~S'''
              epoch: make_ref(),
       ''',
       ~S'''
              load: load,
       ''',
       ~S'''
              rename: Keyword.get(opts, :rename, &File.rename/2)
       ''', ""},
      # The clause for an incomplete load. It is only inserted: the lines after it stay.
      {~S'''
           {:reply, remove_record(dir, table, app_name), state}
         end

       ''',
       ~S'''
         # A record that did not load may name any VM, so this epoch vouches for none.
         def handle_call({:generation, _vm_id}, _from, %{load: {:incomplete, _skipped}} = state) do
           {:reply, {:error, :incomplete_load}, state}
         end

       ''',
       ~S'''
         def handle_call({:generation, vm_id}, _from, %{counts: counts, epoch: epoch} = state) do
           {:reply, {:ok, %{count: Map.get(counts, canonical(vm_id), 0), epoch: epoch}}, state}
         end

       ''', ""},
      # What the load reports.
      {~S'''
             _ -> {:error, :invalid_record}
           end
         end

       ''',
       ~S'''
         # `:complete`, or `{:incomplete, skipped}` when the listing failed, whatever the
         # error, or when `skipped` of the listed records gave no row.
         defp load_from_disk(dir, table, ls) do
           case ls.(dir) do
             {:ok, entries} ->
               entries
               |> Enum.filter(&String.ends_with?(&1, ".json"))
               |> Enum.count(&(not load_one(Path.join(dir, &1), table)))
               |> case do
                 0 -> :complete
                 skipped -> incomplete(skipped)
               end

             {:error, reason} ->
               Logger.error("Deploy.Registry could not list #{dir}: #{inspect(reason)}")
               incomplete(0)
           end
         end

         defp incomplete(skipped) do
           Logger.error(
             "Deploy.Registry: load incomplete (#{skipped} skipped); a routed deploy that has not " <>
               "yet read its write count keeps its previous VM, until the registry starts with a " <>
               "complete load"
           )

           {:incomplete, skipped}
         end

       ''',
       ~S'''
         defp record_problem(%Jason.DecodeError{position: pos}), do: "invalid json at #{pos}"
       ''',
       ~S'''
         defp load_from_disk(dir, table) do
           case File.ls(dir) do
             {:ok, entries} ->
               entries
               |> Enum.filter(&String.ends_with?(&1, ".json"))
               |> Enum.each(&load_one(Path.join(dir, &1), table))

             {:error, :enoent} ->
               :ok

             {:error, reason} ->
               Logger.error("Deploy.Registry could not list #{dir}: #{inspect(reason)}")
           end
         end

       '''},
      {~S'''
         defp record_problem(_reason), do: "invalid record"

       ''',
       ~S'''
         # Whether the file gave a row.
       ''',
       ~S'''
         defp load_one(path, table) do
       ''', ""},
      {~S'''
               Logger.warning("Deploy.Registry skipping #{path}: #{record_problem(reason)}")
       ''',
       ~S'''
               false
       ''',
       ~S'''
           end
         end
       end
       ''', ""}
    ]
  end

  # The lines before the place, the text there now, the lines after it, and what
  # stood there. Every line but the second text's is of 87eec25f, or is what a hunk
  # above it left.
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
      # After the hunk above, whose context has the call as it was.
      {"""
               fqdn when is_binary(fqdn) and fqdn != "" ->
       """,
       """
                   case Mjolnir.API.Domains.set_domain(app, fqdn,
                          actor: %{user_id: conn.assigns[:user_id]}
                        ) do
       """,
       """
                     {:ok, result} ->
                       json(conn, 200, Mjolnir.API.CertStore.domain(result))
       """,
       """
                   case Mjolnir.API.Domains.set_domain(app, fqdn) do
       """},
      {"""
             authorize_app(conn, app, :remove_domain, fn _entry ->
       """,
       """
               case Mjolnir.API.Domains.remove_domain(app, actor: %{user_id: conn.assigns[:user_id]}) do
       """,
       """
                 {:ok, result} ->
                   json(conn, 200, result)
       """,
       """
               case Mjolnir.API.Domains.remove_domain(app) do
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
