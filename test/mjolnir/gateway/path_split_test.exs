defmodule Mjolnir.Gateway.PathSplitTest do
  @moduledoc """
  C4. Outcomes both paths share, then what belongs to one path.

  The existing cutover tests stay on the inference path: the socket is absent,
  so they still see the deployed tuple and they still read the marker. This
  file is the socket side of that split, and the reconciler's handling of the
  added term.
  """

  use ExUnit.Case, async: false

  alias Mjolnir.Deploy.Registry
  alias Mjolnir.Deploy.Runtime
  alias Mjolnir.Gateway.Publisher
  alias Mjolnir.Gateway.RouteReconciler

  @peer 4242
  @instance String.duplicate("ab", 16)
  @digest String.duplicate("cd", 32)
  @domain "app.worldtree.network"

  test "socket confirmation never reads the marker, inference still does" do
    dir = tmp()
    path = Path.join(dir, "apps.toml")
    marks = :counters.new(1, [])

    common = [
      path: path,
      running_vm_ids: [],
      registry_entries: [],
      check: fn _ -> {:ok, check_body()} end,
      reload: fn -> :ok end,
      read_applied: fn ->
        :counters.add(marks, 1, 1)
        {:ok, @digest <> "\n"}
      end,
      unit_pids: fn -> {:ok, [@peer]} end,
      budget: 400,
      confirm_timeout: 50
    ]

    assert {:ok, _, {:confirmed, _, {:socket, @instance, _, @digest}}} =
             Publisher.render(common ++ [serving: advancing()])

    assert :counters.get(marks, 1) == 0

    assert {:ok, _, {:confirmed, _}} =
             Publisher.render(
               common ++
                 [
                   serving: fn
                     :lstat -> :absent
                     _ -> flunk("inference asked past lstat")
                   end
                 ]
             )

    assert :counters.get(marks, 1) == 1
  end

  test "a displaced VM is stopped on both paths when the table agrees, and kept when it does not" do
    for evidence <- [:inference, :socket] do
      assert deploy(evidence, :clean) == :stopped
      assert deploy(evidence, :rival) == :kept
    end
  end

  test "the reconciler retries when a socket confirmation leaves a name out, and not when it does not" do
    # A name the generated file cannot carry is omitted. The first pass still
    # reloads once; the retry is an unchanged pass, so the reload count stays
    # 1 and the check count moves.
    quiet = renders_for(false)
    omitted = renders_for(true)
    assert quiet.reloads == 1
    assert omitted.reloads == 1
    assert omitted.checks > quiet.checks
  end

  test "a socket result reaches the deploy with its term" do
    reg = registry!()
    Registry.put(reg, "app", entry("vm-a"))
    stops = Agent.start_link(fn -> [] end) |> elem(1)

    ops = %{
      spawn: fn _ -> {:ok, %{id: "vm-b"}} end,
      get_ticket: fn _ -> {:ok, "ticket"} end,
      exec: fn _, _, _ -> {:ok, ""} end,
      registry_get: fn app -> Registry.get(reg, app) end,
      registry_put: fn app, attrs -> Registry.put(reg, app, attrs) end,
      guest_ip: fn
        "vm-b" -> "10.0.0.2"
        _ -> "10.0.0.1"
      end,
      generation: fn id -> Registry.generation(reg, id) end,
      vm_state: fn id ->
        ip = if id == "vm-b", do: "10.0.0.2", else: "10.0.0.1"
        {:ok, %{state: :running, net_config: %{guest_ip: ip}}}
      end,
      publish: fn ->
        {:ok, :confirmed, check_body(), [], {:socket, @instance, 3, @digest}}
      end,
      stop_if: fn id, fun ->
        state = %{state: :running, net_config: %{guest_ip: "10.0.0.1"}}

        if fun.(state) do
          Agent.update(stops, &[id | &1])
          :ok
        else
          {:error, :not_confirmed}
        end
      end,
      serving: fn
        :lstat -> :socket
        {:request, _} -> {:ok, Jason.encode!(live(3, [ours()])) <> "\n", @peer}
      end,
      unit_pids: fn -> {:ok, [@peer]} end
    }

    assert {:ok, result} = start_app(ops)
    refute Map.has_key?(result, :route)
    assert Agent.get(stops, & &1) == ["vm-a"]
  end

  defp renders_for(leave_out) do
    dir = tmp()
    path = Path.join(dir, "apps.toml")
    loads = :counters.new(1, [])
    checks = :counters.new(1, [])

    name = :"paths_#{System.unique_integer([:positive])}"

    start_supervised!(%{
      id: name,
      start:
        {RouteReconciler, :start_link,
         [
           [
             name: name,
             debounce_ms: 1,
             retry_ms: 40,
             settle_delays_ms: [],
             render_opts: [
               path: path,
               running_vm_ids: [],
               registry_entries:
                 if(leave_out,
                   do: [
                     %{
                       app_name: "old",
                       custom_domain: "old.worldtree.network",
                       port: 9,
                       service_vm_id: "gone"
                     }
                   ],
                   else: []
                 ),
               check: fn _ ->
                 :counters.add(checks, 1, 1)
                 {:ok, check_body()}
               end,
               reload: fn ->
                 :counters.add(loads, 1, 1)
                 :ok
               end,
               read_applied: fn -> flunk("marker") end,
               serving: advancing(),
               unit_pids: fn -> {:ok, [@peer]} end,
               budget: 300,
               confirm_timeout: 40
             ]
           ]
         ]}
    })

    assert {:ok, :confirmed, _, _, {:socket, _, _, _}} = RouteReconciler.publish(name, 1_000)
    Process.sleep(150)

    %{
      reloads: :counters.get(loads, 1),
      checks: :counters.get(checks, 1)
    }
  end

  defp deploy(:inference, shape) do
    finish(nil, shape, fn :lstat -> :absent end)
  end

  defp deploy(:socket, shape) do
    hosts =
      case shape do
        :clean ->
          [ours()]

        :rival ->
          [ours(), rival_host()]
      end

    finish({:socket, @instance, 2, @digest}, shape, fn
      :lstat -> :socket
      {:request, _} -> {:ok, Jason.encode!(live(2, hosts)) <> "\n", @peer}
    end)
  end

  defp finish(evidence, shape, serving) do
    reg = registry!()
    Registry.put(reg, "app", entry("vm-a"))
    stops = Agent.start_link(fn -> [] end) |> elem(1)

    body =
      case shape do
        :clean ->
          check_body()

        :rival ->
          put_in(
            check_body(),
            ["hosts"],
            check_body()["hosts"] ++
              [
                %{
                  "fqdn" => "other.worldtree.network",
                  "kind" => "route",
                  "backend" => "10.0.0.1:9",
                  "source" => "gateway.d/hand.toml",
                  "tcp" => %{"ip" => "10.0.0.1", "port" => 9}
                }
              ]
          )
      end

    published =
      if evidence do
        {:ok, :confirmed, body, [], evidence}
      else
        {:ok, :confirmed, body, []}
      end

    ops = %{
      spawn: fn _ -> {:ok, %{id: "vm-b"}} end,
      get_ticket: fn _ -> {:ok, "ticket"} end,
      exec: fn _, _, _ -> {:ok, ""} end,
      registry_get: fn app -> Registry.get(reg, app) end,
      registry_put: fn app, attrs -> Registry.put(reg, app, attrs) end,
      guest_ip: fn
        "vm-b" -> "10.0.0.2"
        _ -> "10.0.0.1"
      end,
      generation: fn id -> Registry.generation(reg, id) end,
      vm_state: fn id ->
        ip = if id == "vm-b", do: "10.0.0.2", else: "10.0.0.1"
        {:ok, %{state: :running, net_config: %{guest_ip: ip}}}
      end,
      publish: fn -> published end,
      serving: serving,
      unit_pids: fn -> {:ok, [@peer]} end,
      stop_if: fn id, fun ->
        state = %{state: :running, net_config: %{guest_ip: "10.0.0.1"}}

        if fun.(state) do
          Agent.update(stops, &[id | &1])
          :ok
        else
          {:error, :not_confirmed}
        end
      end
    }

    result = start_app(ops)

    case {result, Agent.get(stops, & &1)} do
      {{:ok, %{route: "pending"}}, []} -> :kept
      {{:ok, _}, ["vm-a"]} -> :stopped
      other -> other
    end
  end

  defp advancing do
    asks = :counters.new(1, [])

    fn
      :lstat ->
        :socket

      {:request, _} ->
        n = :counters.get(asks, 1)
        :counters.add(asks, 1, 1)
        gen = if n < 2, do: 2, else: 3
        {:ok, Jason.encode!(live(gen, [])) <> "\n", @peer}
    end
  end

  # Empty hosts suit a publication whose generated file has no routes.
  # A deploy's veto reads the table, so that answer names the domain.
  defp live(gen, hosts) do
    %{
      "v" => 1,
      "instance" => @instance,
      "reload" => %{"started" => gen, "finished" => gen, "rejected" => nil},
      "applied" => %{
        "generation" => gen,
        "digest" => @digest,
        "apexes" => [%{"suffix" => "worldtree.network", "fallthrough" => "none"}],
        "hosts" => hosts
      }
    }
  end

  defp ours do
    %{
      "fqdn" => @domain,
      "kind" => "route",
      "source" => "gateway.d/apps.toml",
      "backend" => "10.0.0.2:3000",
      "serving" => true,
      "tcp" => %{"ip" => "10.0.0.2", "port" => 3000}
    }
  end

  defp rival_host do
    %{
      "fqdn" => "other.worldtree.network",
      "kind" => "route",
      "source" => "gateway.d/hand.toml",
      "backend" => "10.0.0.1:9",
      "serving" => true,
      "tcp" => %{"ip" => "10.0.0.1", "port" => 9}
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

  defp entry(vm) do
    %{
      release_snapshot: "snap",
      service_vm_id: vm,
      port: 3000,
      custom_domain: @domain
    }
  end

  defp start_app(ops) do
    Runtime.start("app", "snap", %{start_command: "true", port: 3000},
      ops: ops,
      routes_enabled: true,
      custom_domain: nil,
      ticket_timeout: 500,
      gateway_domain: "vm.example"
    )
  end

  defp registry! do
    dir = tmp()
    name = :"reg_#{System.unique_integer([:positive])}"

    start_supervised!(%{
      id: name,
      start: {Registry, :start_link, [[name: name, dir: dir]]}
    })

    name
  end

  defp tmp do
    dir = Path.join(System.tmp_dir!(), "paths-#{System.unique_integer([:positive])}")
    File.mkdir_p!(dir)
    on_exit(fn -> File.rm_rf(dir) end)
    dir
  end
end
