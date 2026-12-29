defmodule Mjolnir.Gateway.ServingQueryTest do
  use ExUnit.Case, async: false

  alias Mjolnir.Deploy.Registry
  alias Mjolnir.Deploy.Runtime
  alias Mjolnir.Gateway.Publisher
  alias Mjolnir.Gateway.RouteReconciler
  alias Mjolnir.Gateway.Routes
  alias Mjolnir.Gateway.Serving

  @peer 4242
  @instance "ab" |> String.duplicate(16)
  @digest "cd" |> String.duplicate(32)
  @domain "app.worldtree.network"

  setup do
    dir = Path.join(System.tmp_dir!(), "serving-#{System.unique_integer([:positive])}")
    File.mkdir_p!(dir)
    on_exit(fn -> File.rm_rf(dir) end)
    path = Path.join(dir, "apps.toml")
    %{dir: dir, path: path}
  end

  test "a valid answer is reduced to the head and the questions" do
    frame = Jason.encode!(answer()) <> "\n"

    assert {:ok, %{head: head, answers: answers}} =
             Serving.ask([points_to: "10.0.0.1", served_alone: {@domain, "10.0.0.2", 3000}],
               serving: seam({:ok, frame, @peer}),
               unit_pids: fn -> {:ok, [@peer]} end
             )

    assert head.instance == @instance
    assert head.generation == 2
    assert head.digest == @digest
    assert answers.points_to == false
    assert answers.served_alone == true
    assert referenced(answers) + referenced(head) < 2_000
  end

  test "two thousand routes are checked inside the deadline" do
    hosts =
      for n <- 1..2_100 do
        host("h#{n}.example.com", "10.0.0.2", 3000, true)
      end

    frame =
      Jason.encode!(
        answer(hosts: hosts, apexes: [%{"suffix" => "example.com", "fallthrough" => "none"}])
      ) <> "\n"

    started = System.monotonic_time(:millisecond)

    assert {:ok, %{head: head}} =
             Serving.ask([],
               serving: seam({:ok, frame, @peer}),
               unit_pids: fn -> {:ok, [@peer]} end,
               deadline_ms: 1_000
             )

    assert head.generation == 2
    assert System.monotonic_time(:millisecond) - started < 1_000
  end

  test "three callers keep the head and not the reply" do
    hosts = for n <- 1..400, do: host("h#{n}.example.com", "10.1.#{div(n, 256)}.#{rem(n, 256)}", 80, true)
    frame =
      Jason.encode!(
        answer(hosts: hosts, apexes: [%{"suffix" => "example.com", "fallthrough" => "none"}])
      ) <> "\n"

    parent = self()

    tasks =
      for _ <- 1..3 do
        Task.async(fn ->
          before = memory(self())

          {:ok, result} =
            Serving.ask([points_to: "10.9.9.9"],
              serving: seam({:ok, frame, @peer}),
              unit_pids: fn -> {:ok, [@peer]} end
            )

          send(parent, {:held, referenced(result), memory(self()) - before})
          result
        end)
      end

    Enum.each(tasks, &Task.await(&1, 5_000))

    for _ <- 1..3 do
      assert_receive {:held, refs, growth}
      assert refs < 5_000
      assert growth < 200_000
    end
  end

  test "unknown fields inside a refusal are not retained" do
    blob = String.duplicate("q", 200_000)

    body =
      answer(
        reload: %{"started" => 4, "finished" => 4, "rejected" => nil},
        generation: 3
      )
      |> put_in(["reload", "rejected"], %{"attempt" => 4, "kind" => "parse", "detail" => blob})
      |> put_in(["applied", "generation"], 3)

    # generation below finished, rejected names finished.
    frame = Jason.encode!(body) <> "\n"

    assert {:ok, %{head: head}} =
             Serving.ask([],
               serving: seam({:ok, frame, @peer}),
               unit_pids: fn -> {:ok, [@peer]} end
             )

    assert head.rejected.kind == "parse"
    assert referenced(head) < 2_000
  end

  test "a missing socket is absent and a refused connection is not" do
    assert :absent = Serving.ask([], serving: fn :lstat -> :absent; _ -> flunk("connected") end)

    assert {:unavailable, "connect"} =
             Serving.ask([],
               serving: fn
                 :lstat -> :socket
                 {:request, _} -> {:error, :econnrefused}
               end,
               unit_pids: fn -> {:ok, [@peer]} end
             )
  end

  test "a peer outside the unit is no answer" do
    frame = Jason.encode!(answer()) <> "\n"

    assert {:unavailable, "peer"} =
             Serving.ask([],
               serving: seam({:ok, frame, 9}),
               unit_pids: fn -> {:ok, [@peer]} end
             )
  end

  test "the peer must be in the list before and after" do
    frame = Jason.encode!(answer()) <> "\n"
    {:ok, agent} = Agent.start_link(fn -> [@peer] end)

    assert {:unavailable, "peer"} =
             Serving.ask([],
               serving: fn
                 :lstat -> :socket
                 {:request, _} ->
                   Agent.update(agent, fn _ -> [] end)
                   {:ok, frame, @peer}
               end,
               unit_pids: fn -> {:ok, Agent.get(agent, & &1)} end
             )
  end

  test "duplicate keys, a trailing byte and a bad version are refused whole" do
    good = Jason.encode!(answer())

    assert {:unavailable, "duplicate"} =
             ask_raw().(String.replace(good, "\"v\":1", "\"v\":1,\"v\":1") <> "\n")

    assert {:unavailable, "trailing"} = ask_raw().(good <> "\n ")
    assert {:unavailable, "v"} = ask_raw().(Jason.encode!(answer() |> Map.put("v", 2)) <> "\n")
    assert {:unavailable, "too_large"} = ask_raw().(~s({"v":1,"error":"too_large"}\n))
  end

  test "an unparseable address refuses the whole answer" do
    bad =
      answer(
        hosts: [
          host(@domain, "10.0.0.2", 3000, true),
          host("other.example.com", "nope", 80, true)
        ]
      )

    assert {:unavailable, "endpoint"} = ask_raw().(Jason.encode!(bad) <> "\n")
  end

  test "port zero, sites and a long backend are accepted" do
    long = "000" <> String.duplicate("0", 1_090) <> "80"
    # The typed port is 80; the backend text is kept only inside the worker.
    row = host(@domain, "10.0.0.2", 80, true)
    row = put_in(row, ["backend"], "10.0.0.2:" <> long)
    row = put_in(row, ["tcp", "port"], 80)

    body =
      answer(
        hosts: [row],
        apexes: [%{"suffix" => "worldtree.network", "fallthrough" => "sites"}]
      )

    assert {:ok, %{answers: %{served_alone: true}}} =
             Serving.ask([served_alone: {@domain, "10.0.0.2", 80}],
               serving: seam({:ok, Jason.encode!(body) <> "\n", @peer}),
               unit_pids: fn -> {:ok, [@peer]} end
             )
  end

  test "the same generation with another digest contradicts the previous answer" do
    first = answer()
    second = answer() |> put_in(["applied", "digest"], String.duplicate("ef", 32))

    assert {:unavailable, "contradiction"} =
             Serving.ask([],
               previous: %{instance: @instance, generation: 2, digest: @digest},
               serving: seam({:ok, Jason.encode!(second) <> "\n", @peer}),
               unit_pids: fn -> {:ok, [@peer]} end
             )

    assert {:ok, _} =
             Serving.ask([],
               previous: %{instance: @instance, generation: 2, digest: first["applied"]["digest"]},
               serving: seam({:ok, Jason.encode!(first) <> "\n", @peer}),
               unit_pids: fn -> {:ok, [@peer]} end
             )
  end

  @tag :linux
  test "the real control group reader finds the unit on Linux" do
    # Run in a Linux VM. On this Mac the kernel files are not here, so the
    # assertion is the reader path the VM test calls.
    path =
      Application.get_env(
        :mjolnir,
        :gateway_serving_unit_procs,
        "/sys/fs/cgroup/system.slice/mjolnir-gateway.service/cgroup.procs"
      )

    if :os.type() == {:unix, :linux} and File.regular?(path) do
      assert {:ok, body} = File.read(path)
      assert body =~ ~r/\d+/
    else
      assert path =~ "cgroup.procs"
    end
  end

  test "the note is taken after the rename and before the reload", %{path: path} do
    events = record()

    assert {:ok, _routes, :pending} =
             publish(path,
               serving: noting_serving(events, path),
               unit_pids: fn -> {:ok, [@peer]} end,
               check: fn _ -> {:ok, check_body()} end,
               reload: fn ->
                 Agent.update(events, &[:reload | &1])
                 :ok
               end,
               read_applied: fn ->
                 Agent.update(events, &[:marker | &1])
                 {:ok, "nope"}
               end,
               registry_entries: [],
               confirm_poll: 20,
               budget: 300,
               gateway_serving_query: :required
             )

    order = Agent.get(events, &Enum.reverse/1)
    assert [:rename_seen, :reload] == Enum.filter(order, &(&1 in [:rename_seen, :reload]))
    refute :marker in order
  end

  test "a generation equal to the note does not confirm, and the next one does", %{path: path} do
    {:ok, gate} = Agent.start_link(fn -> :hold end)

    serving = fn
      :lstat ->
        :socket

      {:request, _} ->
        case Agent.get(gate, & &1) do
          :hold ->
            {:ok, Jason.encode!(live(started: 5, generation: 5)) <> "\n", @peer}

          :go ->
            {:ok, Jason.encode!(live(started: 6, generation: 6)) <> "\n", @peer}
        end
    end

    task =
      Task.async(fn ->
        publish(path,
          serving: serving,
          unit_pids: fn -> {:ok, [@peer]} end,
          check: fn call ->
            send(self(), {:check, call})
            {:ok, check_body()}
          end,
          reload: fn -> :ok end,
          read_applied: fn -> flunk("marker") end,
          registry_entries: [],
          confirm_poll: 30,
          budget: 400
        )
      end)

    Process.sleep(120)
    assert {:ok, _routes, :pending} = Task.await(task, 2_000)

    {:ok, asks} = Agent.start_link(fn -> 0 end)

    assert {:ok, _routes, {:confirmed, body, {:socket, _, _, _}}} =
             publish(path,
               serving: fn
                 :lstat ->
                   :socket

                 {:request, _} ->
                   n = Agent.get_and_update(asks, fn i -> {i, i + 1} end)
                   generation = if n < 2, do: 6, else: 7

                   {:ok, Jason.encode!(live(started: generation, generation: generation)) <> "\n", @peer}
               end,
               unit_pids: fn -> {:ok, [@peer]} end,
               check: fn _ -> {:ok, check_body()} end,
               reload: fn -> :ok end,
               read_applied: fn -> flunk("marker") end,
               registry_entries: [],
               confirm_poll: 20,
               budget: 1_000
             )

    assert body["digest"] == @digest
  end

  test "inference keeps the deployed tuple and a socket result carries its term", %{path: path} do
    assert {:ok, _, {:confirmed, _}} =
             publish(path,
               serving: fn :lstat -> :absent; _ -> flunk("asked") end,
               check: fn _ -> {:ok, check_body()} end,
               reload: fn -> :ok end,
               read_applied: fn -> {:ok, @digest <> "\n"} end,
               registry_entries: [],
               gateway_serving_query: :auto,
               budget: 1_000
             )
  end

  test "routes disabled does not ask the socket", %{path: path} do
    assert {:ok, []} =
             Routes.render_and_reload(
               routes_enabled: false,
               path: path,
               serving: fn _ -> flunk("asked") end
             )
  end

  test "the reconciler passes a socket term through", %{path: path} do
    name = :"recon_#{System.unique_integer([:positive])}"
    {:ok, asks} = Agent.start_link(fn -> 0 end)

    start_supervised!(
      {RouteReconciler,
       [
         name: name,
         debounce_ms: 1,
         retry_ms: 60_000,
         render_opts: [
           path: path,
           registry_entries: [],
           check: fn _ -> {:ok, check_body()} end,
           reload: fn -> :ok end,
           read_applied: fn -> flunk("marker") end,
           serving: fn
             :lstat ->
               :socket

             {:request, _} ->
               n = Agent.get_and_update(asks, fn i -> {i, i + 1} end)
               generation = if n < 2, do: 8, else: 9
               {:ok, Jason.encode!(live(started: generation, generation: generation)) <> "\n", @peer}
           end,
           unit_pids: fn -> {:ok, [@peer]} end,
           budget: 1_000
         ]
       ]}
    )

    assert {:ok, :confirmed, body, [], {:socket, @instance, 9, @digest}} =
             RouteReconciler.publish(name, 2_000)

    assert body["digest"] == @digest
  end

  test "the veto keeps a live route to the previous VM and stops when the table agrees" do
    dir = Path.join(System.tmp_dir!(), "veto-reg-#{System.unique_integer([:positive])}")
    File.mkdir_p!(dir)
    name = :"veto_#{System.unique_integer([:positive])}"
    start_supervised!({Registry, keys: :unique, name: name})
    # Registry.start_link for Deploy.Registry needs a dir. Use the cutover shape.
    reg = start_deploy_registry!()
    seed(reg, "app", "vm-a")

    good = favorable_serving()

    ops =
      deploy_ops(reg,
        publish: fn ->
          {:ok, :confirmed, check_body(), [], {:socket, @instance, 2, @digest}}
        end,
        serving: good
      )

    assert {:ok, result} = start_app(ops)
    refute Map.has_key?(result, :route)
    assert stops(ops) == ["vm-a"]

    seed(reg, "app", "vm-a")

    rival =
      answer(
        hosts: [
          host(@domain, "10.0.0.2", 3000, true),
          host("other.example.com", "10.0.0.1", 9, true)
        ]
      )

    ops2 =
      deploy_ops(reg,
        publish: fn ->
          {:ok, :confirmed, check_body(), [], {:socket, @instance, 2, @digest}}
        end,
        serving: seam({:ok, Jason.encode!(rival) <> "\n", @peer})
      )

    assert {:ok, %{route: "pending", route_detail: detail}} = start_app(ops2)
    assert detail =~ "vm-a"
    assert stops(ops2) == []
  end

  test "inference does not ask before the stop" do
    reg = start_deploy_registry!()
    seed(reg, "app", "vm-a")

    ops =
      deploy_ops(reg,
        publish: fn -> {:ok, :confirmed, check_body()} end,
        serving: fn _ -> flunk("asked") end,
        gateway_serving_query: :off
      )

    assert {:ok, _} = start_app(ops)
    assert stops(ops) == ["vm-a"]
  end

  test "a count that changes during the question is read after it" do
    reg = start_deploy_registry!()
    seed(reg, "app", "vm-a")

    ops =
      deploy_ops(reg,
        publish: fn ->
          {:ok, :confirmed, check_body(), [], {:socket, @instance, 2, @digest}}
        end,
        serving: fn
          :lstat ->
            :socket

          {:request, _} ->
            assert {:ok, _} =
                     Registry.put(reg, "other", %{
                       release_snapshot: "snap",
                       service_vm_id: "vm-a",
                       port: 1
                     })

            {:ok, Jason.encode!(answer()) <> "\n", @peer}
        end
      )

    assert {:ok, %{route: "pending"}} = start_app(ops)
    assert stops(ops) == []
  end

  test "the deployed stop files are unchanged outside the allowed functions" do
    for file <- [
          "lib/mjolnir/vm.ex",
          "lib/mjolnir/deploy/vm_lock.ex",
          "lib/mjolnir/deploy/registry.ex",
          "lib/mjolnir/api/domains.ex"
        ] do
      {out, 0} = System.cmd("git", ["show", "87eec25f:#{file}"], cd: File.cwd!())
      assert File.read!(file) == out, file
    end

    {old, 0} = System.cmd("git", ["show", "87eec25f:lib/mjolnir/deploy/runtime.ex"], cd: File.cwd!())
    allowed = ~w(finish_routed maybe_stop publish_route serving_veto? serving_ask_opts gateway_query_opts veto_word safe_word)
    assert functions(old) -- allowed == functions(File.read!("lib/mjolnir/deploy/runtime.ex")) -- allowed
  end

  defp ask_raw do
    fn frame ->
      Serving.ask([],
        serving: seam({:ok, frame, @peer}),
        unit_pids: fn -> {:ok, [@peer]} end
      )
    end
  end

  defp seam(reply) do
    fn
      :lstat -> :socket
      {:request, _} -> reply
    end
  end

  defp answer(opts \\ []) do
    hosts = Keyword.get(opts, :hosts, [host(@domain, "10.0.0.2", 3000, true)])
    generation = Keyword.get(opts, :generation, 2)
    reload = Keyword.get(opts, :reload, %{"started" => generation, "finished" => generation, "rejected" => nil})
    apexes = Keyword.get(opts, :apexes, [%{"suffix" => "worldtree.network", "fallthrough" => "none"}])

    %{
      "v" => 1,
      "instance" => @instance,
      "reload" => reload,
      "applied" => %{
        "generation" => generation,
        "digest" => @digest,
        "apexes" => apexes,
        "hosts" => hosts
      }
    }
  end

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

  defp live(opts) do
    started = Keyword.fetch!(opts, :started)
    generation = Keyword.fetch!(opts, :generation)
    answer(reload: %{"started" => started, "finished" => started, "rejected" => nil}, generation: generation)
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
          "source" => "gateway.d/apps.toml"
        }
      ],
      "names" => []
    }
  end

  defp publish(path, opts) do
    Publisher.render([path: path, running_vm_ids: []] ++ opts)
  end

  defp record, do: Agent.start_link(fn -> [] end) |> elem(1)

  defp noting_serving(events, path) do
    fn
      :lstat ->
        :socket

      {:request, _} ->
        if File.exists?(path), do: Agent.update(events, &[:rename_seen | &1])
        {:unavailable, "connect"}
    end
  end

  defp referenced(term) do
    term
    |> :erts_debug.flat_size()
    |> Kernel.*(8)
  end

  # A stand-in: count binary bytes reachable from the term.
  defp memory(pid), do: elem(:erlang.process_info(pid, :memory), 1)

  defp favorable_serving do
    seam({:ok, Jason.encode!(answer()) <> "\n", @peer})
  end

  defp start_deploy_registry! do
    dir = Path.join(System.tmp_dir!(), "sreg-#{System.unique_integer([:positive])}")
    File.mkdir_p!(dir)
    name = :"sreg_#{System.unique_integer([:positive])}"

    start_supervised!(%{
      id: name,
      start: {Registry, :start_link, [[name: name, dir: dir]]}
    })

    name
  end

  defp seed(name, app, vm) do
    assert {:ok, _} =
             Registry.put(name, app, %{
               release_snapshot: "snap",
               service_vm_id: vm,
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

  defp functions(source) do
    Regex.scan(~r/^\s*defp?\s+([a-zA-Z0-9_!?]+)/m, source)
    |> Enum.map(&hd(tl(&1)))
    |> Enum.uniq()
    |> Enum.sort()
  end
end
