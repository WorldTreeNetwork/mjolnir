defmodule Mjolnir.Gateway.CutoverStandIn do
  @moduledoc false
  use GenServer

  def start_link(opts), do: GenServer.start_link(__MODULE__, opts)

  @impl true
  def init(opts) do
    # Like a real VM, it outlives the registry it is linked to.
    if opts[:on_state], do: Process.flag(:trap_exit, true)
    if key = opts[:register], do: {:ok, _} = Registry.register(Mjolnir.VMRegistry, key, nil)
    {:ok, Map.new(opts)}
  end

  @impl true
  def handle_call(:get_state, _from, %{swap_to: to, register: key} = state) when is_pid(to) do
    Registry.unregister(Mjolnir.VMRegistry, key)
    :ok = GenServer.call(to, {:take, key})
    {:reply, state.snap, %{state | swap_to: nil}}
  end

  # Runs between the state request and the decision to stop.
  def handle_call(:get_state, _from, %{on_state: fun} = state) do
    fun.()
    {:reply, state.snap, state}
  end

  def handle_call(:get_state, _from, state), do: {:reply, state.snap, state}

  def handle_call({:take, key}, _from, state) do
    {:ok, _} = Registry.register(Mjolnir.VMRegistry, key, nil)
    {:reply, :ok, state}
  end

  @impl true
  def handle_info(_, state), do: {:noreply, state}
end

defmodule Mjolnir.Gateway.CutoverTest do
  use ExUnit.Case, async: false

  alias Mjolnir.Deploy.Registry
  alias Mjolnir.Deploy.Runtime
  alias Mjolnir.Gateway.Publisher
  alias Mjolnir.Gateway.RouteReconciler
  alias Mjolnir.Test.GatewaySim, as: Sim

  @plan %{start_command: "true", port: 3000}
  @domain "app.example.com"
  @guest %{
    pin: %{pin: "bun-microkernel-1", cmdline: "console=ttyS0", kernel_sha256: "ab"},
    entry: "dist/server.js",
    image: %{path: "/images/d1.ext4", digest: "d1", size: 1, entry: "dist/server.js", files: []},
    app_slug: "app"
  }

  setup do
    Mjolnir.Test.GatewaySim.absent!()
    dir = Path.join(System.tmp_dir!(), "cutover-#{System.unique_integer([:positive])}")
    File.mkdir_p!(dir)
    on_exit(fn -> File.rm_rf(dir) end)
    name = :"cutover_reg_#{System.unique_integer([:positive])}"

    start_supervised!(%{
      id: name,
      start: {Registry, :start_link, [[name: name, dir: dir]]}
    })

    %{dir: dir, registry: name}
  end

  test "a confirmed route on the new address stops only the displaced VM", %{registry: name} do
    seed(name, "app", "vm-a", @domain)
    ops = ops(name, publish: confirm_body("10.0.0.2", 3000))

    assert {:ok, result} = start_linux(ops)
    refute Map.has_key?(result, :route)
    assert stops(ops) == ["vm-a"]
  end

  test "a confirmed microkernel route stops only the displaced VM", %{registry: name} do
    seed(name, "app", "vm-a", @domain)
    ops = ops(name, publish: confirm_body("10.0.0.2", 3000))

    assert {:ok, result} =
             Runtime.start("app", "snap", @plan,
               ops: ops,
               guest: @guest,
               routes_enabled: true,
               custom_domain: nil,
               gateway_domain: "vm.example"
             )

    refute Map.has_key?(result, :route)
    assert stops(ops) == ["vm-a"]
  end

  test "confirmation missed names the previous VM and a later publish does not stop it", %{
    registry: name
  } do
    seed(name, "app", "vm-a", @domain)
    ops = ops(name, publish: fn -> {:ok, :pending} end)

    assert {:ok, %{route: "pending", route_detail: detail}} = start_linux(ops)
    assert detail =~ "vm-a"
    assert detail =~ "mj kill vm-a"
    assert detail =~ "scheduled jobs"
    assert stops(ops) == []

    assert {:ok, _} =
             Registry.put(name, "app", %{
               release_snapshot: "later",
               service_vm_id: "vm-b",
               port: 3000
             })

    Publisher.render(
      path: Path.join(System.tmp_dir!(), "no-stop.toml"),
      registry_entries: [],
      check: fn _ -> {:ok, empty_body()} end,
      reload: fn -> :ok end,
      read_applied: fn -> {:ok, digest()} end,
      budget: 1_000
    )

    assert stops(ops) == []
  end

  test "a second host on the previous VM at another port and an IPv4-mapped address keeps it",
       %{registry: name} do
    seed(name, "app", "vm-a", @domain)

    body =
      hosts_body([
        %{"fqdn" => @domain, "backend" => "10.0.0.2:3000"},
        %{"fqdn" => "other.example.com", "backend" => "[::ffff:10.0.0.1]:9"}
      ])

    ops = ops(name, publish: fn -> {:ok, :confirmed, body} end)
    assert {:ok, %{route: "pending"}} = start_linux(ops)
    assert stops(ops) == []

    mapped =
      hosts_body([
        %{"fqdn" => @domain, "backend" => "[::ffff:10.0.0.2]:3000"}
      ])

    ops2 = ops(name, publish: fn -> {:ok, :confirmed, mapped} end)
    seed(name, "app", "vm-a", @domain)
    assert {:ok, result} = start_linux(ops2)
    refute Map.has_key?(result, :route)
    assert stops(ops2) == ["vm-a"]
  end

  test "a route that may be anywhere and a missing host field keep the previous VM", %{
    registry: name
  } do
    for other <- [
          Sim.host(%{"fqdn" => "x.example.com", "backend" => "10.9.9.9:0"}),
          Sim.host(%{"fqdn" => "x.example.com", "backend" => "[fe80::9%2]:80"}),
          Map.delete(
            Sim.host(%{"fqdn" => "x.example.com", "backend" => "10.9.9.9:80"}),
            "backend"
          )
        ] do
      seed(name, "app", "vm-a", @domain)
      body = hosts_body([exact("10.0.0.2", 3000)])
      body = Map.update!(body, "hosts", &(&1 ++ [other]))
      ops = ops(name, publish: fn -> {:ok, :confirmed, body} end)
      assert {:ok, %{route: "pending"}} = start_linux(ops)
      assert stops(ops) == []
    end
  end

  test "the stop uses the VM the write displaced, not the earlier read", %{registry: name} do
    seed(name, "app", "vm-a", @domain)

    ops =
      ops(name,
        registry_put: fn app, attrs ->
          {:ok, written} = Registry.put(name, app, attrs)
          {:ok, %{count: count, epoch: epoch}} = Registry.generation(name, "vm-z")

          disp = %{
            previous: %{service_vm_id: "vm-z", custom_domain: @domain},
            named: false,
            count: count,
            epoch: epoch,
            domain: @domain
          }

          {:ok, Map.put(written, :displacement, disp)}
        end,
        publish: confirm_body("10.0.0.2", 3000)
      )

    assert {:ok, _} = start_linux(ops)
    assert stops(ops) == ["vm-z"]
  end

  test "adoption on either side of the stop decides who keeps the VM", %{registry: name} do
    seed(name, "app", "vm-a", @domain)
    {:ok, phase} = Agent.start_link(fn -> :before end)

    publish = fn ->
      Agent.update(phase, fn _ -> :waiting end)
      assert_receive(:go, 2_000)
      {:ok, :confirmed, hosts_body([exact("10.0.0.2", 3000)])}
    end

    task =
      Task.async(fn ->
        start_linux(ops(name, publish: publish, live: fn id -> id == "vm-a" end))
      end)

    assert_eventually(fn -> Agent.get(phase, & &1) == :waiting end)

    assert {:error, :vm_not_found} =
             Mjolnir.API.Adopt.adopt("app", "vm-a", 3000,
               ops: [
                 registry_get: &Registry.get(name, &1),
                 registry_put: &Registry.put(name, &1, &2),
                 vm_get: fn _ -> {:error, :not_found} end,
                 snapshot: fn _, snap -> {:ok, %{name: snap}} end,
                 reconcile: fn -> :ok end
               ],
               release_snapshot: "snap"
             )

    send(task.pid, :go)
    assert {:ok, _} = Task.await(task, 5_000)

    seed(name, "app", "vm-a", @domain)
    {:ok, phase2} = Agent.start_link(fn -> :before end)

    publish2 = fn ->
      Agent.update(phase2, fn _ -> :waiting end)
      assert_receive(:go, 2_000)
      {:ok, :confirmed, hosts_body([exact("10.0.0.2", 3000)])}
    end

    task2 = Task.async(fn -> start_linux(ops(name, publish: publish2)) end)
    assert_eventually(fn -> Agent.get(phase2, & &1) == :waiting end)

    assert {:ok, _} =
             Mjolnir.API.Adopt.adopt("other", "vm-a", 3000,
               force: true,
               ops: [
                 registry_get: fn
                   "other" -> {:error, :not_found}
                   app -> Registry.get(name, app)
                 end,
                 registry_put: &Registry.put(name, &1, &2),
                 vm_get: fn _ -> {:ok, %{id: "vm-a"}} end,
                 snapshot: fn _, snap -> {:ok, %{name: snap}} end,
                 reconcile: fn -> :ok end
               ],
               release_snapshot: "snap"
             )

    send(task2.pid, :go)
    assert {:ok, %{route: "pending"}} = Task.await(task2, 5_000)
  end

  test "two adoptions in a row while waiting keep the VM", %{registry: name} do
    seed(name, "app", "vm-a", @domain)
    {:ok, phase} = Agent.start_link(fn -> :before end)

    publish = fn ->
      Agent.update(phase, fn _ -> :waiting end)
      assert_receive(:go, 2_000)
      {:ok, :confirmed, hosts_body([exact("10.0.0.2", 3000)])}
    end

    task = Task.async(fn -> start_linux(ops(name, publish: publish)) end)
    assert_eventually(fn -> Agent.get(phase, & &1) == :waiting end)
    adopt_live(name, "other", "vm-a")
    adopt_live(name, "third", "vm-a")
    send(task.pid, :go)
    assert {:ok, %{route: "pending"}} = Task.await(task, 5_000)
  end

  test "a domain edit that names the previous VM, then a move, keeps it", %{registry: name} do
    seed(name, "app", "vm-a", @domain)
    seed(name, "second", "vm-a", nil)
    {:ok, phase} = Agent.start_link(fn -> :before end)

    publish = fn ->
      Agent.update(phase, fn _ -> :waiting end)
      assert_receive(:go, 2_000)
      {:ok, :confirmed, hosts_body([exact("10.0.0.2", 3000)])}
    end

    task = Task.async(fn -> start_linux(ops(name, publish: publish)) end)
    assert_eventually(fn -> Agent.get(phase, & &1) == :waiting end)

    assert {:ok, _} =
             Registry.put(name, "second", %{
               release_snapshot: "snap",
               service_vm_id: "vm-a",
               custom_domain: "second.example.com",
               port: 3000
             })

    assert {:ok, _} =
             Registry.put(name, "second", %{
               release_snapshot: "snap",
               service_vm_id: "vm-z",
               port: 3000
             })

    send(task.pid, :go)
    assert {:ok, %{route: "pending"}} = Task.await(task, 5_000)
  end

  test "a hidden extra-domain reference keeps the VM after it leaves the registry", %{
    registry: name
  } do
    seed(name, "app", "vm-a", @domain)

    Application.put_env(:mjolnir, :gateway_extra_domains, [
      %{vm_id: "vm-a", fqdn: "hid.example.com", port: 9}
    ])

    on_exit(fn -> Application.delete_env(:mjolnir, :gateway_extra_domains) end)

    {:ok, written} =
      Registry.put(name, "app", %{
        release_snapshot: "snap",
        service_vm_id: "vm-b",
        custom_domain: @domain,
        port: 3000
      })

    assert written.displacement.named

    Application.put_env(:mjolnir, :gateway_extra_domains, [%{"app_name" => "sidecar"}])
    seed(name, "app", "vm-a", @domain)
    seed(name, "sidecar", "vm-a", "side.example.com")

    {:ok, by_name} =
      Registry.put(name, "app", %{
        release_snapshot: "snap",
        service_vm_id: "vm-b",
        custom_domain: @domain,
        port: 3000
      })

    assert by_name.displacement.named

    Application.put_env(:mjolnir, :gateway_extra_domains, [])
    seed(name, "app", "vm-a", @domain)

    # The reference is absent when the row is replaced. The publication captures
    # it, then it is gone again before the stop. The captured hosts are what
    # the stop reads.
    publish = fn ->
      Application.put_env(:mjolnir, :gateway_extra_domains, [
        %{"vm_id" => "vm-a"},
        %{"app_name" => "other"}
      ])

      body =
        hosts_body([
          exact("10.0.0.2", 3000),
          %{"fqdn" => "hid.example.com", "backend" => "10.0.0.1:9"},
          %{"fqdn" => "other.example.com", "backend" => "10.0.0.1:9"}
        ])

      Application.put_env(:mjolnir, :gateway_extra_domains, [])

      Registry.put(name, "other", %{
        release_snapshot: "snap",
        service_vm_id: "vm-z",
        custom_domain: "other.example.com",
        port: 3000
      })

      {:ok, :confirmed, body}
    end

    ops = ops(name, publish: publish)
    assert {:ok, %{route: "pending"}} = start_linux(ops)
    assert stops(ops) == []
  end

  test "another registry row on the previous VM keeps it", %{registry: name} do
    seed(name, "app", "vm-a", @domain)
    seed(name, "other", "vm-a", "other.example.com")

    ops = ops(name, publish: confirm_body("10.0.0.2", 3000))
    assert {:ok, %{route: "pending"}} = start_linux(ops)
    assert stops(ops) == []
  end

  test "an inherited domain cleared before the write uses the domainless cutover", %{
    registry: name
  } do
    seed(name, "app", "vm-a", @domain)

    put = fn app, attrs ->
      Registry.put(name, app, Map.delete(attrs, :custom_domain) |> Map.put(:custom_domain, nil))
    end

    # The deploy omits the domain. A clear lands in the same write.
    ops = ops(name, registry_put: put)
    assert {:ok, _} = start_linux(ops)
    assert stops(ops) == ["vm-a"]
  end

  test "a domain changed during the build is the one that is confirmed", %{registry: name} do
    seed(name, "app", "vm-a", "old.example.com")

    ops =
      ops(name,
        registry_put: fn app, attrs ->
          refute Map.has_key?(attrs, :custom_domain)

          Registry.put(name, "app", %{
            release_snapshot: "snap",
            service_vm_id: "vm-a",
            custom_domain: "changed.example.com",
            port: 3000
          })

          Registry.put(name, app, attrs)
        end,
        publish: fn ->
          {:ok, :confirmed,
           hosts_body([%{"fqdn" => "changed.example.com", "backend" => "10.0.0.2:3000"}])}
        end
      )

    assert {:ok, result} = start_linux(ops)
    refute Map.has_key?(result, :route)
    assert stops(ops) == ["vm-a"]
    assert {:ok, %{custom_domain: "changed.example.com"}} = Registry.get(name, "app")
  end

  test "a deploy during the boot render still waits its own publication", %{dir: dir} do
    path = Path.join(dir, "apps.toml")
    {:ok, started} = Agent.start_link(fn -> false end)

    check = fn call ->
      if Agent.get(started, & &1) == false and call == %{} do
        Agent.update(started, fn _ -> true end)
        Process.sleep(200)
      end

      {:ok, empty_body()}
    end

    name = :"boot_#{System.unique_integer([:positive])}"

    start_supervised!(
      {RouteReconciler,
       [
         name: name,
         debounce_ms: 30,
         settle_delays_ms: [],
         retry_ms: 60_000,
         render_opts: [
           path: path,
           check: check,
           reload: fn -> :ok end,
           registry_entries: [],
           read_applied: fn -> {:ok, digest()} end,
           confirm_poll: 10,
           budget: 2_000
         ]
       ]}
    )

    assert_eventually(fn -> Agent.get(started, & &1) end)
    assert {:ok, :confirmed, _body} = RouteReconciler.publish(name)
  end

  test "a write during the stop bumps the count and keeps the VM", %{registry: name} do
    seed(name, "app", "vm-a", @domain)

    ops =
      ops(name,
        publish: confirm_body("10.0.0.2", 3000),
        generation: fn id ->
          {:ok, %{count: count, epoch: epoch}} = Registry.generation(name, id)
          {:ok, %{count: count + 1, epoch: epoch}}
        end
      )

    assert {:ok, %{route: "pending"}} = start_linux(ops)
    assert stops(ops) == []
  end

  test "a controller restart drops the in-memory count so a late stop does not happen", %{
    dir: dir,
    registry: name
  } do
    seed(name, "app", "vm-a", @domain)

    {:ok, %{epoch: epoch}} = Registry.generation(name, "vm-a")

    GenServer.stop(Process.whereis(name))

    name2 = :"cutover_reg_#{System.unique_integer([:positive])}"

    start_supervised!(%{
      id: name2,
      start: {Registry, :start_link, [[name: name2, dir: dir]]}
    })

    assert {:ok, %{count: 0, epoch: epoch2}} = Registry.generation(name2, "vm-a")
    assert epoch2 != epoch
    assert {:error, :not_found} = Registry.get(name2, "gone")

    ops =
      ops(name2,
        generation: fn id ->
          {:ok, %{count: seen, epoch: _epoch}} = Registry.generation(name2, id)
          {:ok, %{count: seen, epoch: epoch}}
        end,
        publish: confirm_body("10.0.0.2", 3000)
      )

    assert {:ok, %{route: "pending"}} = start_linux(ops)
    assert stops(ops) == []
  end

  test "invalid config is retried without another render call", %{dir: dir} do
    path = Path.join(dir, "apps.toml")
    File.write!(path, "original\n")
    {:ok, n} = Agent.start_link(fn -> 0 end)

    check = fn call ->
      i = Agent.get_and_update(n, fn v -> {v, v + 1} end)
      if i == 0, do: {:error, :gateway_config_unreadable}, else: {:ok, empty_body(call)}
    end

    name = :"retry_#{System.unique_integer([:positive])}"

    start_supervised!(
      {RouteReconciler,
       [
         name: name,
         debounce_ms: 0,
         settle_delays_ms: [],
         retry_ms: 40,
         render_opts: [
           path: path,
           check: check,
           reload: fn -> :ok end,
           registry_entries: [],
           read_applied: fn -> {:ok, digest()} end,
           confirm_poll: 10,
           budget: 500
         ]
       ]}
    )

    Process.sleep(200)
    assert Agent.get(n, & &1) >= 2
    assert File.read!(path) != "original\n"
  end

  test "a left-out route does not hold the file, and only that deploy stays unconfirmed", %{
    dir: dir,
    registry: name
  } do
    path = Path.join(dir, "apps.toml")
    File.write!(path, "keep\n")

    bad = "a\n.example.com"

    assert {:ok, _routes, {:confirmed, _body, omitted}} =
             Publisher.render(
               path: path,
               check: fn _ ->
                 {:ok,
                  hosts_body([
                    %{
                      "fqdn" => "good.example.com",
                      "backend" => "10.0.0.2:3000",
                      "source" => "gateway.d/apps.toml"
                    }
                  ])}
               end,
               registry_entries: [
                 %{app_name: "bad", service_vm_id: "vm-a", custom_domain: bad, port: 3000},
                 %{
                   app_name: "good",
                   service_vm_id: "vm-b",
                   custom_domain: "good.example.com",
                   port: 3000
                 }
               ],
               running_vm_ids: ["vm-a", "vm-b"],
               ip_resolver: fn _ -> "10.0.0.2" end,
               reload: fn -> :ok end,
               read_applied: fn -> {:ok, digest()} end,
               budget: 1_000
             )

    assert bad in omitted
    body = File.read!(path)
    assert body =~ "subdomain = \"good\""
    refute body =~ "keep"

    seed(name, "app", "vm-a", @domain)

    ops =
      ops(name,
        publish: fn ->
          {:ok, :confirmed, hosts_body([exact("10.0.0.2", 3000)]), [@domain]}
        end
      )

    assert {:ok, %{route: "pending"}} = start_linux(ops)
    assert stops(ops) == []
  end

  test "output does not extend the publication deadline and the child is gone" do
    script =
      Path.join(System.tmp_dir!(), "gw-sleep-#{System.unique_integer([:positive])}.sh")

    grand = Path.join(System.tmp_dir!(), "gw-grand-#{Path.basename(script)}")

    File.write!(grand, "#!/bin/sh\ntrap '' TERM\nsleep 30\n")
    File.chmod!(grand, 0o755)
    on_exit(fn -> File.rm(grand) end)

    File.write!(
      script,
      "#!/bin/sh\ntrap '' TERM\n#{grand} &\nwhile true; do echo tick; sleep 0.2; done\n"
    )

    File.chmod!(script, 0o755)
    on_exit(fn -> File.rm(script) end)

    started = System.monotonic_time(:millisecond)

    assert {:error, :gateway_config_unreadable} =
             Mjolnir.Gateway.Config.check(
               routes_enabled: true,
               bin: script,
               timeout: 300,
               config: "/etc/mjolnir/gateway.toml"
             )

    elapsed = System.monotonic_time(:millisecond) - started
    assert elapsed < 2_000
    {out, _} = System.cmd("/bin/ps", ["-ax", "-o", "command="])
    refute out =~ Path.basename(script)
    refute out =~ "gw-grand-#{Path.basename(script)}"
  end

  test "killing the checker leaves the command gone after the limit" do
    name = "gw-die-#{System.unique_integer([:positive])}"
    script = Path.join(System.tmp_dir!(), "#{name}.sh")
    grand = Path.join(System.tmp_dir!(), "#{name}-grand.sh")

    File.write!(grand, "#!/bin/sh\ntrap '' TERM\nsleep 30\n")
    File.chmod!(grand, 0o755)

    File.write!(
      script,
      "#!/bin/sh\ntrap '' TERM\n#{grand} &\nwhile true; do echo tick; sleep 0.2; done\n"
    )

    File.chmod!(script, 0o755)
    on_exit(fn -> File.rm(script) end)
    on_exit(fn -> File.rm(grand) end)

    pid =
      spawn(fn ->
        Mjolnir.Gateway.Config.check(
          routes_enabled: true,
          bin: script,
          timeout: 800,
          config: "/etc/mjolnir/gateway.toml"
        )
      end)

    Process.sleep(50)
    Process.exit(pid, :kill)
    Process.sleep(900)
    {out, _} = System.cmd("/bin/ps", ["-ax", "-o", "command="])
    refute out =~ name
  end

  test "triggers during a publication collapse into one later publication", %{dir: dir} do
    path = Path.join(dir, "apps.toml")
    {:ok, n} = Agent.start_link(fn -> 0 end)
    parent = self()

    check = fn call ->
      if match?(%{replace: _}, call) do
        Agent.update(n, &(&1 + 1))

        if Agent.get(n, & &1) == 1 do
          send(parent, {:held, self()})
          assert_receive(:release, 2_000)
        end
      end

      {:ok, empty_body()}
    end

    name = :"coalesce_#{System.unique_integer([:positive])}"

    start_supervised!(
      {RouteReconciler,
       [
         name: name,
         debounce_ms: 60_000,
         settle_delays_ms: [],
         retry_ms: 60_000,
         render_opts: [
           path: path,
           check: check,
           reload: fn -> :ok end,
           registry_entries: [],
           read_applied: fn -> {:ok, digest()} end,
           confirm_poll: 10,
           budget: 2_000
         ]
       ]}
    )

    task = Task.async(fn -> RouteReconciler.publish(name) end)
    assert_receive {:held, worker}, 2_000
    RouteReconciler.trigger(name)
    RouteReconciler.trigger(name)
    send(worker, :release)
    assert {:ok, :confirmed, _} = Task.await(task, 5_000)
    assert_eventually(fn -> Agent.get(n, & &1) >= 2 end)
    assert Agent.get(n, & &1) <= 3
  end

  test "an undeclared inherited apex is refused before the VM is replaced" do
    assert {:error, {:apex_not_registered, "app.unknown.test", ["example.com"]}} =
             Mjolnir.Gateway.Admission.for_deploy("app", nil,
               registry_get: fn _ ->
                 {:ok, %{custom_domain: "app.unknown.test", service_vm_id: "vm-a"}}
               end,
               reserved_hosts: fn -> {:ok, MapSet.new()} end,
               apexes: fn -> {:ok, ["example.com"]} end,
               routes_enabled: true
             )
  end

  test "the wrong address or the wrong port does not stop the previous VM", %{registry: name} do
    seed(name, "app", "vm-a", @domain)

    wrong_ip =
      ops(name, publish: fn -> {:ok, :confirmed, hosts_body([exact("10.9.9.9", 3000)])} end)

    assert {:ok, %{route: "pending"}} = start_linux(wrong_ip)
    assert stops(wrong_ip) == []

    seed(name, "app", "vm-a", @domain)

    wrong_port =
      ops(name, publish: fn -> {:ok, :confirmed, hosts_body([exact("10.0.0.2", 9)])} end)

    assert {:ok, %{route: "pending"}} = start_linux(wrong_port)
    assert stops(wrong_port) == []
  end

  test "another row on the previous address keeps the VM", %{registry: name} do
    seed(name, "app", "vm-a", @domain)

    body =
      hosts_body([
        exact("10.0.0.2", 3000),
        %{"fqdn" => "other.example.com", "backend" => "10.0.0.1:9"}
      ])

    ops = ops(name, publish: fn -> {:ok, :confirmed, body} end)
    assert {:ok, %{route: "pending"}} = start_linux(ops)
    assert stops(ops) == []
  end

  test "a named extra and a stale epoch keep the VM", %{registry: name} do
    seed(name, "app", "vm-a", @domain)

    named =
      ops(name,
        registry_put: fn app, attrs ->
          {:ok, written} = Registry.put(name, app, attrs)
          disp = %{written.displacement | named: true}
          {:ok, %{written | displacement: disp}}
        end,
        publish: confirm_body("10.0.0.2", 3000)
      )

    assert {:ok, %{route: "pending"}} = start_linux(named)
    assert stops(named) == []

    seed(name, "app", "vm-a", @domain)

    stale =
      ops(name,
        generation: fn id ->
          {:ok, %{count: count, epoch: _epoch}} = Registry.generation(name, id)
          {:ok, %{count: count, epoch: :stale}}
        end,
        publish: confirm_body("10.0.0.2", 3000)
      )

    assert {:ok, %{route: "pending"}} = start_linux(stale)
    assert stops(stale) == []
  end

  test "a unix socket and an alias do not count as the previous VM", %{registry: name} do
    seed(name, "app", "vm-a", @domain)

    body =
      hosts_body([
        exact("10.0.0.2", 3000),
        %{
          "fqdn" => "call.worldtree.network",
          "kind" => "route",
          "backend" => "unix:/run/call.sock"
        },
        %{"fqdn" => "alias.example.com", "kind" => "alias", "backend" => "node-id"}
      ])

    ops = ops(name, publish: fn -> {:ok, :confirmed, body} end)
    assert {:ok, result} = start_linux(ops)
    refute Map.has_key?(result, :route)
    assert stops(ops) == ["vm-a"]
  end

  test "a hex-mapped address is the same VM, and an unknown address keeps it", %{registry: name} do
    seed(name, "app", "vm-a", @domain)

    mapped =
      hosts_body([
        %{"fqdn" => @domain, "backend" => "[::ffff:a00:2]:3000"}
      ])

    ops = ops(name, publish: fn -> {:ok, :confirmed, mapped} end)
    assert {:ok, result} = start_linux(ops)
    refute Map.has_key?(result, :route)
    assert stops(ops) == ["vm-a"]

    seed(name, "app", "vm-a", @domain)

    blind =
      ops(name,
        guest_ip: fn
          "vm-b" -> "10.0.0.2"
          _ -> nil
        end,
        publish: confirm_body("10.0.0.2", 3000)
      )

    assert {:ok, %{route: "pending"}} = start_linux(blind)
    assert stops(blind) == []
  end

  test "the stop reads the live address, including a legacy id", %{registry: name} do
    uuid = "01234567-89ab-cdef-0123-456789abcdef"
    canonical = "99dn6s7bZoVpjzYciVNgN"
    seed(name, "app", uuid, @domain)

    # The allocator's address for the canonical id is not the TAP that came
    # back with the VM. A hand-written route still uses the recovered one.
    ops =
      ops(name,
        guest_ip: fn
          ^canonical -> "10.224.22.140"
          _ -> "10.224.22.140"
        end,
        vm_state: fn
          ^uuid -> {:ok, %{net_config: %{guest_ip: "10.253.0.107"}}}
          "vm-b" -> {:ok, %{net_config: %{guest_ip: "10.0.0.2"}}}
          _ -> {:error, :not_found}
        end,
        publish: fn ->
          {:ok, :confirmed,
           hosts_body([
             exact("10.0.0.2", 3000),
             %{"fqdn" => "hand.example.com", "backend" => "10.253.0.107:9876"}
           ])}
        end
      )

    assert {:ok, %{route: "pending"}} = start_linux(ops)
    assert stops(ops) == []

    seed(name, "app", uuid, @domain)

    missing_net =
      ops(name,
        vm_state: fn
          ^uuid -> {:ok, %{net_config: nil}}
          "vm-b" -> {:ok, %{net_config: %{guest_ip: "10.0.0.2"}}}
          _ -> {:error, :not_found}
        end,
        publish: confirm_body("10.0.0.2", 3000)
      )

    assert {:ok, %{route: "pending"}} = start_linux(missing_net)
    assert stops(missing_net) == []

    seed(name, "app", uuid, @domain)

    gone =
      ops(name,
        vm_state: fn
          ^uuid -> {:error, :not_found}
          "vm-b" -> {:ok, %{net_config: %{guest_ip: "10.0.0.2"}}}
          _ -> {:error, :not_found}
        end,
        publish: confirm_body("10.0.0.2", 3000)
      )

    assert {:ok, %{route: "pending", route_detail: detail}} = start_linux(gone)
    assert detail =~ uuid
    assert stops(gone) == []
  end

  test "a replaced process at a confirmed address keeps running", %{registry: name} do
    uuid = "01234567-89ab-cdef-0123-456789abcdef"
    canonical = "99dn6s7bZoVpjzYciVNgN"
    seed(name, "app", uuid, @domain)

    {:ok, replacement} =
      Mjolnir.Gateway.CutoverStandIn.start_link(
        snap: %{state: :running, net_config: %{guest_ip: "10.224.22.140"}}
      )

    {:ok, original} =
      Mjolnir.Gateway.CutoverStandIn.start_link(
        register: canonical,
        swap_to: replacement,
        snap: %{state: :running, net_config: %{guest_ip: "10.253.0.107"}}
      )

    on_exit(fn ->
      for pid <- [original, replacement], Process.alive?(pid), do: GenServer.stop(pid)
      Elixir.Registry.unregister(Mjolnir.VMRegistry, canonical)
    end)

    ops =
      ops(name,
        stop_if: &Mjolnir.VM.stop_if/2,
        publish: fn ->
          {:ok, :confirmed,
           hosts_body([
             exact("10.0.0.2", 3000),
             %{"fqdn" => "hand.example.com", "backend" => "10.224.22.140:9876"}
           ])}
        end
      )

    assert {:ok, %{route: "pending", route_detail: detail}} = start_linux(ops)
    assert detail =~ uuid
    assert Process.alive?(replacement)
    assert Process.alive?(original)
  end

  test "a VM registry that goes down leaves the previous VM named, not a crash",
       %{registry: name} do
    id = "99dn6s7bZoVpjzYciVNgN"
    down = fn -> :ok = Supervisor.terminate_child(Mjolnir.Supervisor, Mjolnir.VMRegistry) end

    on_exit(fn -> Supervisor.restart_child(Mjolnir.Supervisor, Mjolnir.VMRegistry) end)

    # Down while the VM answers, then already down at the first lookup.
    for {app, first} <- [{"app", :up}, {"app2", :down}] do
      seed(name, app, id, @domain)
      {vm, ops} = bound_stop(name, id, if(first == :up, do: down, else: fn -> :ok end))
      if first == :down, do: down.()

      assert {:ok, %{route: "pending", route_detail: detail}} =
               Runtime.start(app, "snap", @plan,
                 ops: ops,
                 guest: @guest,
                 routes_enabled: true
               )

      assert detail =~ id
      assert Process.alive?(vm)
      Registry.delete(name, app)
      {:ok, _} = Supervisor.restart_child(Mjolnir.Supervisor, Mjolnir.VMRegistry)
    end
  end

  test "an app that takes the previous VM during the state read keeps it", %{registry: name} do
    id = "99dn6s7bZoVpjzYciVNgN"
    seed(name, "app", id, @domain)
    {vm, ops} = bound_stop(name, id, fn -> seed(name, "other", id, nil) end)

    assert {:ok, %{route: "pending", route_detail: detail}} = start_linux(ops)
    assert detail =~ id
    assert Process.alive?(vm)
  end

  defp bound_stop(name, id, on_state) do
    {:ok, vm} =
      Mjolnir.Gateway.CutoverStandIn.start_link(
        register: id,
        on_state: on_state,
        snap: %{state: :running, net_config: %{guest_ip: "10.253.0.107"}}
      )

    on_exit(fn -> if Process.alive?(vm), do: Process.exit(vm, :kill) end)

    ops =
      ops(name,
        stop_if: &Mjolnir.VM.stop_if/2,
        publish: fn -> {:ok, :confirmed, hosts_body([exact("10.0.0.2", 3000)])} end
      )

    {vm, ops}
  end

  test "a shadowed route does not stop the previous VM", %{registry: name} do
    for source <- ["gateway.toml", "gateway.d/00-early.toml"] do
      seed(name, "app", "vm-a", @domain)

      ops =
        ops(name,
          publish: fn ->
            {:ok, :confirmed,
             hosts_body([
               %{
                 "fqdn" => @domain,
                 "kind" => "route",
                 "backend" => "10.9.9.9:3000",
                 "source" => source
               },
               exact("10.0.0.2", 3000)
             ])}
          end
        )

      assert {:ok, %{route: "pending", route_detail: detail}} = start_linux(ops)
      assert detail =~ "vm-a"
      assert detail =~ source
      assert stops(ops) == []
    end
  end

  test "an exact duplicate confirms and a unix route for the name does not", %{registry: name} do
    seed(name, "app", "vm-a", @domain)

    duplicate =
      ops(name,
        publish: fn ->
          {:ok, :confirmed,
           hosts_body([
             exact("10.0.0.2", 3000),
             %{"fqdn" => @domain, "backend" => "10.0.0.2:3000", "source" => "gateway.toml"}
           ])}
        end
      )

    assert {:ok, result} = start_linux(duplicate)
    refute Map.has_key?(result, :route)
    assert stops(duplicate) == ["vm-a"]

    seed(name, "app", "vm-a", @domain)

    unix =
      ops(name,
        publish: fn ->
          {:ok, :confirmed,
           hosts_body([
             exact("10.0.0.2", 3000),
             %{
               "fqdn" => @domain,
               "kind" => "route",
               "backend" => "unix:/tmp/mj-app.sock",
               "source" => "gateway.toml"
             }
           ])}
        end
      )

    assert {:ok, %{route: "pending", route_detail: detail}} = start_linux(unix)
    assert detail =~ "vm-a"
    assert detail =~ "gateway.toml"
    assert stops(unix) == []
  end

  test "a cleared shadow confirms on the retry", %{registry: name} do
    seed(name, "app", "vm-a", @domain)
    {:ok, n} = Agent.start_link(fn -> 0 end)

    ops =
      ops(name,
        publish: fn ->
          i = Agent.get_and_update(n, fn v -> {v, v + 1} end)

          body =
            if i == 0 do
              hosts_body([
                %{
                  "fqdn" => @domain,
                  "kind" => "route",
                  "backend" => "10.9.9.9:3000",
                  "source" => "gateway.toml"
                },
                exact("10.0.0.2", 3000)
              ])
            else
              hosts_body([exact("10.0.0.2", 3000)])
            end

          {:ok, :confirmed, body}
        end
      )

    assert {:ok, %{route: "pending", route_detail: detail}} = start_linux(ops)
    assert detail =~ "vm-a"
    assert stops(ops) == []

    seed(name, "app", "vm-a", @domain)
    assert {:ok, result} = start_linux(ops)
    refute Map.has_key?(result, :route)
    assert stops(ops) == ["vm-a"]
  end

  test "one shadowed name is left out and another still publishes", %{dir: dir} do
    path = Path.join(dir, "apps.toml")
    {:ok, replaces} = Agent.start_link(fn -> 0 end)

    check = fn call ->
      text =
        case call do
          %{replace: {_name, candidate}} ->
            Agent.update(replaces, &(&1 + 1))
            File.read!(candidate)

          _ ->
            if File.exists?(path), do: File.read!(path), else: ""
        end

      n = Agent.get(replaces, & &1)

      app =
        cond do
          text =~ "subdomain = \"app\"" and n <= 2 ->
            [
              %{
                "fqdn" => "app.example.com",
                "kind" => "route",
                "backend" => "10.9.9.9:3000",
                "source" => "gateway.toml"
              },
              %{
                "fqdn" => "app.example.com",
                "kind" => "route",
                "backend" => "10.0.0.2:3000",
                "source" => "gateway.d/apps.toml"
              }
            ]

          text =~ "subdomain = \"app\"" ->
            [
              %{
                "fqdn" => "app.example.com",
                "kind" => "route",
                "backend" => "10.0.0.2:3000",
                "source" => "gateway.d/apps.toml"
              }
            ]

          true ->
            []
        end

      other =
        if text =~ "subdomain = \"other\"" do
          [
            %{
              "fqdn" => "other.example.com",
              "kind" => "route",
              "backend" => "10.0.0.3:3000",
              "source" => "gateway.d/apps.toml"
            }
          ]
        else
          []
        end

      hosts = app ++ other

      {:ok, hosts_body(hosts)}
    end

    entries = [
      %{app_name: "app", service_vm_id: "vm-b", custom_domain: "app.example.com", port: 3000},
      %{app_name: "other", service_vm_id: "vm-c", custom_domain: "other.example.com", port: 3000}
    ]

    assert {:ok, _routes, {:confirmed, _body, omitted}} =
             Publisher.render(
               path: path,
               check: check,
               registry_entries: entries,
               running_vm_ids: ["vm-b", "vm-c"],
               ip_resolver: fn
                 "vm-c" -> "10.0.0.3"
                 _ -> "10.0.0.2"
               end,
               reload: fn -> :ok end,
               read_applied: fn -> {:ok, digest()} end,
               budget: 2_000
             )

    assert "app.example.com" in omitted
    written = File.read!(path)
    assert written =~ "subdomain = \"other\""
    refute written =~ "subdomain = \"app\""

    assert {:ok, _routes, {:confirmed, _body}} =
             Publisher.render(
               path: path,
               check: check,
               registry_entries: entries,
               running_vm_ids: ["vm-b", "vm-c"],
               ip_resolver: fn
                 "vm-c" -> "10.0.0.3"
                 _ -> "10.0.0.2"
               end,
               reload: fn -> :ok end,
               read_applied: fn -> {:ok, digest()} end,
               budget: 2_000
             )

    retried = File.read!(path)
    assert retried =~ "subdomain = \"app\""
    assert retried =~ "subdomain = \"other\""
  end

  test "a conflicting route that cannot be rewritten out refuses the publication", %{dir: dir} do
    path = Path.join(dir, "apps.toml")
    File.write!(path, "before\n")
    {:ok, checks} = Agent.start_link(fn -> 0 end)

    hosts = [elsewhere("app.example.com"), exact("10.0.0.2", 3000)]

    check = fn call ->
      if call[:replace] do
        Agent.update(checks, &(&1 + 1))
        # The rewrite after the first check of the candidate cannot replace this.
        {_, candidate} = call[:replace]
        File.rm!(candidate)
        File.mkdir!(candidate)
        {:ok, hosts_body(hosts)}
      else
        {:ok, hosts_body([])}
      end
    end

    assert {:error, :eisdir} =
             Publisher.render(
               path: path,
               check: check,
               registry_entries: [
                 %{
                   app_name: "app",
                   service_vm_id: "vm-b",
                   custom_domain: "app.example.com",
                   port: 3000
                 }
               ],
               running_vm_ids: ["vm-b"],
               ip_resolver: fn _ -> "10.0.0.2" end,
               reload: fn -> flunk("reloaded after a failed rewrite") end,
               read_applied: fn -> {:ok, digest()} end,
               budget: 2_000
             )

    assert Agent.get(checks, & &1) == 1
    assert File.read!(path) == "before\n"
  end

  test "the microkernel URL is the domain the write stored", %{registry: name} do
    seed(name, "app", "vm-a", "old.example.com")

    ops =
      ops(name,
        registry_put: fn app, attrs ->
          Registry.put(name, app, %{
            release_snapshot: "snap",
            service_vm_id: "vm-a",
            custom_domain: "changed.example.com",
            port: 3000
          })

          Registry.put(name, app, attrs)
        end,
        publish: fn ->
          {:ok, :confirmed,
           hosts_body([%{"fqdn" => "changed.example.com", "backend" => "10.0.0.2:3000"}])}
        end
      )

    assert {:ok, %{url: "https://changed.example.com"}} =
             Runtime.start("app", "snap", @plan,
               ops: ops,
               guest: @guest,
               routes_enabled: true,
               custom_domain: nil,
               gateway_domain: "vm.example"
             )

    assert {:ok, %{url: "https://changed.example.com", custom_domain: "changed.example.com"}} =
             Registry.get(name, "app")

    assert stops(ops) == ["vm-a"]
  end

  test "adoption checks before the snapshot and again under the lock", %{registry: name} do
    parent = self()

    assert {:error, :vm_not_found} =
             Mjolnir.API.Adopt.adopt("missing", "vm-gone", 3000,
               ops: [
                 registry_get: fn _ -> {:error, :not_found} end,
                 registry_put: fn _, _ -> flunk("put") end,
                 vm_get: fn _ -> {:error, :not_found} end,
                 snapshot: fn _, _ -> send(parent, :snap) end,
                 reconcile: fn -> :ok end
               ]
             )

    refute_received :snap

    assert {:error, :app_exists} =
             Mjolnir.API.Adopt.adopt("app", "vm-a", 3000,
               ops: [
                 registry_get: fn _ -> {:ok, %{stateful: false, service_vm_id: "vm-z"}} end,
                 registry_put: fn _, _ -> flunk("put") end,
                 vm_get: fn _ -> {:ok, %{id: "vm-a"}} end,
                 snapshot: fn _, _ -> send(parent, :snap) end,
                 reconcile: fn -> :ok end
               ]
             )

    refute_received :snap

    assert {:error, :vm_not_found} =
             Mjolnir.API.Adopt.adopt("app", "vm-a", 3000,
               ops: [
                 registry_get: fn _ -> {:error, :not_found} end,
                 registry_put: fn _, _ -> flunk("put") end,
                 vm_get: fn _ -> {:ok, %{id: "vm-a"}} end,
                 snapshot: fn _, _ ->
                   exit({:noproc, {GenServer, :call, [self(), :snapshot, 5_000]}})
                 end,
                 reconcile: fn -> :ok end
               ]
             )

    seed(name, "app", "vm-a", @domain)

    ops =
      ops(name,
        publish: confirm_body("10.0.0.2", 3000),
        generation: fn id ->
          send(parent, {:holding, self()})
          assert_receive(:release, 2_000)
          Registry.generation(name, id)
        end
      )

    deploy = Task.async(fn -> start_linux(ops) end)
    assert_receive {:holding, holder}, 2_000

    adopt =
      Task.async(fn ->
        Mjolnir.API.Adopt.adopt("side", "vm-a", 3000,
          ops: [
            registry_get: fn _ -> {:error, :not_found} end,
            registry_put: fn app, attrs ->
              send(parent, :adopt_put)
              Registry.put(name, app, attrs)
            end,
            vm_get: fn id ->
              if {:stop, id} in events(ops), do: {:error, :not_found}, else: {:ok, %{id: id}}
            end,
            snapshot: fn _, snap ->
              send(parent, :snap)
              {:ok, %{name: snap}}
            end,
            reconcile: fn -> :ok end
          ]
        )
      end)

    assert_receive :snap, 2_000
    refute_received :adopt_put
    send(holder, :release)
    assert {:ok, _} = Task.await(deploy, 5_000)
    assert stops(ops) == ["vm-a"]
    assert {:error, :vm_not_found} = Task.await(adopt, 5_000)
  end

  test "a render that survives the reconciler does not publish", %{dir: dir} do
    path = Path.join(dir, "apps.toml")
    File.write!(path, "keep\n")
    parent = self()

    hold = fn call ->
      if match?(%{replace: _}, call) do
        send(parent, {:held, self()})
        assert_receive(:release, 2_000)
      end

      {:ok,
       hosts_body([
         %{
           "fqdn" => "a.example.com",
           "kind" => "route",
           "source" => "gateway.d/apps.toml",
           "backend" => "10.0.0.1:3000"
         }
       ])}
    end

    opts = [
      path: path,
      reload: fn -> :ok end,
      read_applied: fn -> {:ok, digest()} end,
      confirm_poll: 10,
      budget: 2_000,
      running_vm_ids: ["vm"],
      ip_resolver: fn _ -> "10.0.0.1" end
    ]

    first = :"hold_#{System.unique_integer([:positive])}"

    start_supervised!(%{
      id: first,
      restart: :temporary,
      start:
        {RouteReconciler, :start_link,
         [
           [
             name: first,
             debounce_ms: 60_000,
             settle_delays_ms: [],
             retry_ms: 60_000,
             render_opts:
               opts ++
                 [
                   check: hold,
                   registry_entries: [
                     %{
                       app_name: "a",
                       service_vm_id: "vm",
                       custom_domain: "a.example.com",
                       port: 3000
                     }
                   ]
                 ]
           ]
         ]}
    })

    task = Task.async(fn -> RouteReconciler.publish(first) end)
    assert_receive {:held, worker}, 2_000
    reconciler = Process.whereis(first)
    ref = Process.monitor(worker)
    Process.exit(reconciler, :kill)
    assert_receive {:DOWN, ^ref, :process, ^worker, _reason}, 1_000

    second = :"next_#{System.unique_integer([:positive])}"

    start_supervised!(
      {RouteReconciler,
       [
         name: second,
         debounce_ms: 60_000,
         settle_delays_ms: [],
         retry_ms: 60_000,
         render_opts:
           opts ++
             [
               check: fn _ ->
                 {:ok,
                  hosts_body([
                    %{
                      "fqdn" => "b.example.com",
                      "kind" => "route",
                      "source" => "gateway.d/apps.toml",
                      "backend" => "10.0.0.1:3000"
                    }
                  ])}
               end,
               registry_entries: [
                 %{app_name: "b", service_vm_id: "vm", custom_domain: "b.example.com", port: 3000}
               ]
             ]
       ]}
    )

    assert {:ok, :confirmed, _} = RouteReconciler.publish(second)
    send(worker, :release)
    _ = Task.yield(task, 200)
    body = File.read!(path)
    assert body =~ "subdomain = \"b\""
    refute body =~ "subdomain = \"a\""
  end

  test "a normal reconciler stop kills the render it was waiting on", %{dir: dir} do
    path = Path.join(dir, "apps.toml")
    File.write!(path, "keep\n")
    parent = self()
    {:ok, reloads} = Agent.start_link(fn -> 0 end)

    hold = fn call ->
      if match?(%{replace: _}, call) do
        send(parent, {:held, self()})
        assert_receive(:release, 2_000)
      end

      {:ok,
       hosts_body([
         %{
           "fqdn" => "a.example.com",
           "kind" => "route",
           "source" => "gateway.d/apps.toml",
           "backend" => "10.0.0.1:3000"
         }
       ])}
    end

    reload = fn -> Agent.update(reloads, &(&1 + 1)) end

    opts = [
      path: path,
      reload: reload,
      read_applied: fn -> {:ok, digest()} end,
      confirm_poll: 10,
      budget: 2_000,
      running_vm_ids: ["vm"],
      ip_resolver: fn _ -> "10.0.0.1" end
    ]

    first = :"normal_#{System.unique_integer([:positive])}"

    start_supervised!(%{
      id: first,
      restart: :temporary,
      start:
        {RouteReconciler, :start_link,
         [
           [
             name: first,
             debounce_ms: 60_000,
             settle_delays_ms: [],
             retry_ms: 60_000,
             render_opts:
               opts ++
                 [
                   check: hold,
                   registry_entries: [
                     %{
                       app_name: "a",
                       service_vm_id: "vm",
                       custom_domain: "a.example.com",
                       port: 3000
                     }
                   ]
                 ]
           ]
         ]}
    })

    task = Task.async(fn -> RouteReconciler.publish(first) end)
    assert_receive {:held, worker}, 2_000
    assert :ok = GenServer.stop(Process.whereis(first))
    refute Process.alive?(worker)

    second = :"after_#{System.unique_integer([:positive])}"

    start_supervised!(%{
      id: second,
      start:
        {RouteReconciler, :start_link,
         [
           [
             name: second,
             debounce_ms: 60_000,
             settle_delays_ms: [],
             retry_ms: 60_000,
             render_opts:
               opts ++
                 [
                   check: fn _ ->
                     {:ok,
                      hosts_body([
                        %{
                          "fqdn" => "b.example.com",
                          "kind" => "route",
                          "source" => "gateway.d/apps.toml",
                          "backend" => "10.0.0.1:3000"
                        }
                      ])}
                   end,
                   registry_entries: [
                     %{
                       app_name: "b",
                       service_vm_id: "vm",
                       custom_domain: "b.example.com",
                       port: 3000
                     }
                   ]
                 ]
           ]
         ]}
    })

    assert {:ok, :confirmed, _} = RouteReconciler.publish(second)
    send(worker, :release)
    _ = Task.yield(task, 200)
    body = File.read!(path)
    assert body =~ "subdomain = \"b\""
    refute body =~ "subdomain = \"a\""
    assert Agent.get(reloads, & &1) == 1
  end

  test "the deadline covers enumeration and a late confirmation does not stop", %{
    dir: dir,
    registry: name
  } do
    path = Path.join(dir, "apps.toml")
    File.write!(path, "keep\n")

    assert {:error, :deadline} =
             Mjolnir.Gateway.Routes.render_and_reload(
               path: path,
               check: fn _ -> {:ok, empty_body()} end,
               running_vm_ids: fn ->
                 Process.sleep(400)
                 []
               end,
               registry_entries: [],
               reload: fn -> :ok end,
               budget: 150
             )

    assert File.read!(path) == "keep\n"

    late = fn call ->
      if call == %{} and File.exists?(path) and File.read!(path) != "keep\n" do
        Process.sleep(400)
      end

      {:ok, empty_body()}
    end

    assert {:ok, _, :pending} =
             Publisher.render(
               path: path,
               check: late,
               registry_entries: [],
               running_vm_ids: [],
               reload: fn -> :ok end,
               read_applied: fn -> {:ok, digest()} end,
               budget: 200
             )

    seed(name, "app", "vm-a", @domain)
    ops = ops(name, publish: fn -> {:ok, :pending} end)
    assert {:ok, %{route: "pending"}} = start_linux(ops)
    assert stops(ops) == []
  end

  test "a pending publication is retried and a queued caller sees the next body", %{dir: dir} do
    path = Path.join(dir, "apps.toml")
    {:ok, n} = Agent.start_link(fn -> 0 end)
    name = :"pending_#{System.unique_integer([:positive])}"

    start_supervised!(
      {RouteReconciler,
       [
         name: name,
         debounce_ms: 60_000,
         settle_delays_ms: [],
         retry_ms: 30,
         render_opts: [
           path: path,
           check: fn call ->
             if match?(%{replace: _}, call), do: Agent.update(n, &(&1 + 1))
             {:ok, empty_body()}
           end,
           reload: fn -> :ok end,
           registry_entries: [],
           read_applied: fn -> {:error, :enoent} end,
           confirm_poll: 5,
           confirm_timeout: 0,
           budget: 500
         ]
       ]}
    )

    assert {:ok, :pending} = RouteReconciler.publish(name)
    assert_eventually(fn -> Agent.get(n, & &1) >= 2 end)

    parent = self()
    {:ok, calls} = Agent.start_link(fn -> 0 end)
    queued = :"queued_#{System.unique_integer([:positive])}"

    start_supervised!(%{
      id: queued,
      start:
        {RouteReconciler, :start_link,
         [
           [
             name: queued,
             debounce_ms: 60_000,
             settle_delays_ms: [],
             retry_ms: 60_000,
             render_opts: [
               path: Path.join(dir, "queued.toml"),
               check: fn _ ->
                 i = Agent.get_and_update(calls, fn v -> {v, v + 1} end)

                 if i == 0 do
                   send(parent, {:held, self()})
                   assert_receive(:go, 2_000)
                 end

                 ip = if i < 3, do: "10.0.0.1", else: "10.0.0.2"
                 {:ok, hosts_body([exact(ip, 3000)])}
               end,
               reload: fn -> :ok end,
               registry_entries: [],
               read_applied: fn -> {:ok, digest()} end,
               confirm_poll: 5,
               budget: 2_000
             ]
           ]
         ]}
    })

    first = Task.async(fn -> RouteReconciler.publish(queued) end)
    assert_receive {:held, worker}, 2_000
    second = Task.async(fn -> RouteReconciler.publish(queued) end)
    send(worker, :go)
    assert {:ok, :confirmed, first_body} = Task.await(first, 5_000)
    assert {:ok, :confirmed, second_body} = Task.await(second, 5_000)
    assert hd(first_body["hosts"])["backend"] == "10.0.0.1:3000"
    assert hd(second_body["hosts"])["backend"] == "10.0.0.2:3000"
  end

  test "a short deadline is not replaced by a fresh ten seconds" do
    script = Path.join(System.tmp_dir!(), "gw-chunk-#{System.unique_integer([:positive])}.sh")
    File.write!(script, "#!/bin/sh\nwhile true; do echo tick; sleep 0.05; done\n")
    File.chmod!(script, 0o755)
    on_exit(fn -> File.rm(script) end)
    started = System.monotonic_time(:millisecond)

    assert {:error, :gateway_config_unreadable} =
             Mjolnir.Gateway.Config.check(
               routes_enabled: true,
               bin: script,
               deadline: started + 300,
               config: "/etc/mjolnir/gateway.toml"
             )

    assert System.monotonic_time(:millisecond) - started < 800
  end

  test "publish advertises its timeout and honors a shorter one", %{dir: dir} do
    assert RouteReconciler.publish_timeout_ms() >= 40_000
    name = :"bound_#{System.unique_integer([:positive])}"

    start_supervised!(
      {RouteReconciler,
       [
         name: name,
         debounce_ms: 60_000,
         settle_delays_ms: [],
         retry_ms: 60_000,
         render_opts: [
           path: Path.join(dir, "apps.toml"),
           check: fn _ ->
             assert_receive(:never, 5_000)
             {:ok, empty_body()}
           end,
           reload: fn -> :ok end,
           registry_entries: []
         ]
       ]}
    )

    started = System.monotonic_time(:millisecond)
    assert {:ok, :pending} = RouteReconciler.publish(name, 200)
    assert System.monotonic_time(:millisecond) - started < 1_000
  end

  test "the unconfirmed warning is one progress line", %{registry: name} do
    seed(name, "app", "vm-a", @domain)
    parent = self()

    ops =
      ops(name,
        publish: fn -> {:ok, :pending} end,
        progress: fn _, _ -> send(parent, :progress) end
      )

    assert {:ok, %{route_detail: detail}} = start_linux(ops)
    assert detail =~ "vm-a"
    refute_received :progress
  end

  test "admission reads reserved hosts and apexes from one check" do
    {:ok, n} = Agent.start_link(fn -> 0 end)

    runner = fn _args ->
      Agent.update(n, &(&1 + 1))
      {:ok, Jason.encode!(empty_body()), "", 0}
    end

    assert :ok =
             Mjolnir.Gateway.Admission.for_deploy("app", "app.example.com",
               routes_enabled: true,
               registry_get: fn _ -> {:error, :not_found} end,
               check_opts: [runner: runner, routes_enabled: true]
             )

    assert Agent.get(n, & &1) == 1

    {:ok, quiet} = Agent.start_link(fn -> 0 end)

    quiet_runner = fn _args ->
      Agent.update(quiet, &(&1 + 1))
      {:ok, Jason.encode!(empty_body()), "", 0}
    end

    assert :ok =
             Mjolnir.Gateway.Admission.for_deploy("app", nil,
               routes_enabled: true,
               registry_get: fn _ -> {:error, :not_found} end,
               check_opts: [runner: quiet_runner, routes_enabled: true]
             )

    assert Agent.get(quiet, & &1) == 0

    {:ok, domain_checks} = Agent.start_link(fn -> 0 end)

    domain_runner = fn _args ->
      Agent.update(domain_checks, &(&1 + 1))
      {:ok, Jason.encode!(empty_body()), "", 0}
    end

    assert {:error, :not_found} =
             Mjolnir.API.Domains.set_domain("missing", "app.example.com",
               ops: [check_opts: [runner: domain_runner, routes_enabled: true]]
             )

    assert Agent.get(domain_checks, & &1) == 1

    assert {:error, :invalid_fqdn} =
             Mjolnir.API.Domains.set_domain("missing", "NOT A HOST",
               ops: [check_opts: [runner: domain_runner, routes_enabled: true]]
             )

    assert Agent.get(domain_checks, & &1) == 1
  end

  test "a token in a malformed config does not reach stderr or the log" do
    token = "super-secret-token-#{System.unique_integer([:positive])}"
    script = Path.join(System.tmp_dir!(), "gw-err-#{System.unique_integer([:positive])}.sh")

    File.write!(script, """
    #!/bin/sh
    echo #{token} >&2
    if stat -f %d:%i /dev/null >/dev/null 2>&1; then
      a=$(stat -f %d:%i /dev/fd/2)
      b=$(stat -f %d:%i /dev/null)
    else
      a=$(stat -Lc %d:%i /dev/fd/2)
      b=$(stat -c %d:%i /dev/null)
    fi
    if [ "$a" = "$b" ]; then echo stderr-is-null; fi
    exit 1
    """)

    File.chmod!(script, 0o755)
    on_exit(fn -> File.rm(script) end)

    log =
      ExUnit.CaptureLog.capture_log(fn ->
        err =
          ExUnit.CaptureIO.capture_io(:stderr, fn ->
            assert {:ok, out, "", _code} =
                     Mjolnir.Gateway.Config.exec_group([script], timeout: 2_000)

            send(self(), {:checked, out})
          end)

        send(self(), {:err, err})
      end)

    assert_receive {:checked, out}
    assert_receive {:err, err}
    assert out =~ "stderr-is-null"
    refute out =~ token
    refute err =~ token
    refute log =~ token
  end

  test "a host without kind or backend is not a checked config", %{dir: dir} do
    assert {:error, :gateway_config_unreadable} =
             Publisher.render(
               path: Path.join(dir, "apps.toml"),
               check: fn _ ->
                 {:ok,
                  %{
                    "version" => 1,
                    "digest" => digest(),
                    "apexes" => [%{"suffix" => "example.com"}],
                    "hosts" => [%{"fqdn" => "a.com", "backend" => "10.0.0.1:3000"}]
                  }}
               end,
               reload: fn -> :ok end,
               registry_entries: [],
               running_vm_ids: [],
               budget: 500
             )
  end

  # Renders against a check whose hosts are the routes in the file it is asked
  # about plus whatever `extra.(n)` declares elsewhere at the n-th call.
  defp file_check(path, extra) do
    {:ok, calls} = Agent.start_link(fn -> {0, []} end)

    check = fn call ->
      text =
        case call[:replace] do
          {_, candidate} -> File.read!(candidate)
          nil -> if File.exists?(path), do: File.read!(path), else: ""
        end

      n = Agent.get_and_update(calls, fn {n, seen} -> {n, {n + 1, [{call, text} | seen]}} end)

      own =
        for [_, apex, sub, backend] <-
              Regex.scan(
                ~r/apex\s*= "([^"]+)"\nsubdomain\s*= "([^"]+)"\nbackend\s*= "([^"]+)"/,
                text
              ),
            # The gateway skips a backend it cannot parse.
            Mjolnir.Gateway.Config.parse_backend(backend) != :error,
            do: %{
              "fqdn" => sub <> "." <> apex,
              "backend" => backend,
              "source" => "gateway.d/apps.toml"
            }

      {:ok, hosts_body(extra.(n) ++ own)}
    end

    {check, fn -> calls |> Agent.get(&elem(&1, 1)) |> Enum.reverse() end}
  end

  defp elsewhere(fqdn),
    do: %{"fqdn" => fqdn, "backend" => "10.9.9.9:3000", "source" => "gateway.d/00-early.toml"}

  defp row(app, vm),
    do: %{app_name: app, service_vm_id: vm, custom_domain: app <> ".example.com", port: 3000}

  defp file_opts(path, check, entries, more \\ []) do
    Keyword.merge(
      [
        path: path,
        check: check,
        registry_entries: entries,
        running_vm_ids: ["vm-b", "vm-c", "vm-d"],
        extra_domains: [],
        ip_resolver: fn
          "vm-b" -> "10.0.0.2"
          "vm-c" -> "10.0.0.3"
          "vm-d" -> "10.0.0.4"
        end,
        reload: fn -> :ok end,
        read_applied: fn -> {:ok, digest()} end,
        confirm_poll: 5,
        budget: 2_000
      ],
      more
    )
  end

  test "every file that goes live passed a check with no conflict in it", %{dir: dir} do
    path = Path.join(dir, "apps.toml")

    # Call 0 is the base read. A new conflict appears at each of the next two.
    {check, calls} =
      file_check(path, fn
        1 -> [elsewhere("app.example.com")]
        n when n > 1 -> [elsewhere("app.example.com"), elsewhere("other.example.com")]
        _ -> []
      end)

    entries = [row("app", "vm-b"), row("other", "vm-c"), row("stable", "vm-d")]

    assert {:ok, [_], {:confirmed, _, omitted}} =
             Publisher.render(file_opts(path, check, entries))

    assert Enum.sort(omitted) == ["app.example.com", "other.example.com"]

    checked = for {%{replace: _}, text} <- calls.(), do: text
    assert length(checked) == 3
    assert File.read!(path) == List.last(checked)
    assert File.read!(path) =~ "stable"
  end

  test "a check that lists none of our routes leaves the file alone", %{dir: dir} do
    path = Path.join(dir, "apps.toml")
    File.write!(path, "before\n")

    assert {:error, :route_not_in_check} =
             Publisher.render(
               file_opts(path, fn _ -> {:ok, hosts_body([])} end, [row("app", "vm-b")],
                 reload: fn -> flunk("reloaded") end
               )
             )

    assert File.read!(path) == "before\n"
  end

  test "a passing conflict is retried without another event", %{dir: dir} do
    # Calls of one render: 0 base, 1 candidate, 2 recheck or confirmation. A
    # range that ends at 4 also covers the base read of the retry.
    for {conflict_at, expected} <- [{1..1, 2}, {2..2, 2}, {1..4, 3}, {2..3, 3}],
        kind <- [:registry, :extra] do
      # Another file name would make the publisher reserve its own routes.
      path = Path.join([dir, "#{inspect(conflict_at)}-#{kind}", "apps.toml"])
      File.mkdir_p!(Path.dirname(path))

      {check, _calls} =
        file_check(path, fn n ->
          if n in conflict_at, do: [elsewhere("app.example.com")], else: []
        end)

      {:ok, reloads} = Agent.start_link(fn -> 0 end)

      {entries, extra} =
        case kind do
          :registry -> {[row("app", "vm-b")], []}
          :extra -> {[], [%{fqdn: "app.example.com", vm_id: "vm-b", port: 3000}]}
        end

      server = :"conflict_retry_#{inspect(conflict_at)}_#{kind}"

      start_supervised!(%{
        id: server,
        start:
          {RouteReconciler, :start_link,
           [
             [
               name: server,
               debounce_ms: 5,
               retry_ms: 30,
               settle_delays_ms: [],
               render_opts:
                 file_opts(path, check, entries,
                   extra_domains: extra,
                   reload: fn -> Agent.update(reloads, &(&1 + 1)) end
                 )
             ]
           ]}
      })

      assert_eventually(fn -> Agent.get(reloads, & &1) == expected end)
      assert File.read!(path) =~ "subdomain = \"app\""

      # Recovered, so it stops retrying.
      Process.sleep(120)
      assert Agent.get(reloads, & &1) == expected
      stop_supervised!(server)
    end
  end

  test "a route missing from the confirmed inventory is retried", %{dir: dir} do
    path = Path.join(dir, "apps.toml")
    {check, _} = file_check(path, fn _ -> [] end)
    {:ok, n} = Agent.start_link(fn -> 0 end)

    lost = fn call ->
      # 0 base, 1 candidate, 2 confirmation without the route.
      if Agent.get_and_update(n, &{&1, &1 + 1}) == 2,
        do: {:ok, hosts_body([])},
        else: check.(call)
    end

    assert {:ok, [_], {:confirmed, _, ["app.example.com"]}} =
             Publisher.render(file_opts(path, lost, [row("app", "vm-b")]))
  end

  test "a check that lists only another file's route leaves the file alone", %{dir: dir} do
    path = Path.join(dir, "apps.toml")
    File.write!(path, "before\n")
    {:ok, n} = Agent.start_link(fn -> 0 end)

    check = fn _ ->
      case Agent.get_and_update(n, &{&1, &1 + 1}) do
        0 -> {:ok, hosts_body([])}
        _ -> {:ok, hosts_body([elsewhere("app.example.com")])}
      end
    end

    assert {:error, :route_not_in_check} =
             Publisher.render(
               file_opts(path, check, [row("app", "vm-b")], reload: fn -> flunk("reloaded") end)
             )

    assert File.read!(path) == "before\n"
  end

  test "an extra whose apex is missing for one read comes back", %{dir: dir} do
    # 0: the first render's base read. 3: the retry's, after a missing
    # confirmation. Between them the name has a declared apex again.
    for {gone, expected} <- [{[0], 2}, {[2, 3], 3}] do
      path = Path.join([dir, "apex-#{length(gone)}", "apps.toml"])
      File.mkdir_p!(Path.dirname(path))
      {check, _} = file_check(path, fn _ -> [] end)
      {:ok, n} = Agent.start_link(fn -> 0 end)
      {:ok, reloads} = Agent.start_link(fn -> 0 end)

      flapping = fn call ->
        {:ok, body} = check.(call)

        if Agent.get_and_update(n, &{&1, &1 + 1}) in gone do
          {:ok, %{body | "apexes" => [%{"suffix" => "other.org"}], "hosts" => []}}
        else
          {:ok, body}
        end
      end

      server = :"apex_retry_#{length(gone)}"

      start_supervised!(%{
        id: server,
        start:
          {RouteReconciler, :start_link,
           [
             [
               name: server,
               debounce_ms: 5,
               retry_ms: 30,
               settle_delays_ms: [],
               render_opts:
                 file_opts(path, flapping, [],
                   extra_domains: [%{fqdn: "app.example.com", vm_id: "vm-b", port: 3000}],
                   reload: fn -> Agent.update(reloads, &(&1 + 1)) end
                 )
             ]
           ]}
      })

      assert_eventually(fn -> Agent.get(reloads, & &1) == expected end)
      assert File.read!(path) =~ "subdomain = \"app\""
      Process.sleep(120)
      assert Agent.get(reloads, & &1) == expected
      stop_supervised!(server)
    end
  end

  test "an extra with an invalid port does not hold back the others", %{dir: dir} do
    path = Path.join(dir, "apps.toml")
    {check, _} = file_check(path, fn _ -> [] end)

    for port <- [70_000, 0, -1] do
      assert {:ok, [_], {:confirmed, _, ["app.example.com"]}} =
               Publisher.render(
                 file_opts(path, check, [row("stable", "vm-d")],
                   extra_domains: [%{fqdn: "app.example.com", vm_id: "vm-b", port: port}]
                 )
               )

      assert File.read!(path) =~ "stable"
    end
  end

  test "another file's copy of our route does not prove that ours was read", %{dir: dir} do
    path = Path.join(dir, "apps.toml")
    File.write!(path, "before\n")
    {:ok, n} = Agent.start_link(fn -> 0 end)

    check = fn _ ->
      case Agent.get_and_update(n, &{&1, &1 + 1}) do
        0 ->
          {:ok, hosts_body([])}

        _ ->
          copy = %{elsewhere("app.example.com") | "backend" => "10.0.0.2:3000"}
          {:ok, hosts_body([elsewhere("app.example.com"), copy])}
      end
    end

    assert {:error, :route_not_in_check} =
             Publisher.render(
               file_opts(path, check, [row("app", "vm-b")], reload: fn -> flunk("reloaded") end)
             )

    assert File.read!(path) == "before\n"
  end

  @b58 "99dn6s7bZoVpjzYciVNgN"
  @uuid "01234567-89ab-cdef-0123-456789abcdef"

  test "a VM id spelled as a UUID is the same VM", %{dir: dir} do
    path = Path.join(dir, "apps.toml")
    {check, _} = file_check(path, fn _ -> [] end)
    domain = "app.example.com"

    for {entries, extra} <- [
          {[%{row("app", @uuid) | custom_domain: domain}], []},
          {[], [%{fqdn: domain, vm_id: @uuid, port: 3000}]},
          {[%{row("app", @uuid) | custom_domain: nil}], [%{fqdn: domain, app_name: "app"}]}
        ],
        running <- [@b58, @uuid] do
      File.rm(path)

      assert {:ok, [%{address: "10.0.0.2", port: 3000}], {:confirmed, _}} =
               Publisher.render(
                 file_opts(path, check, entries,
                   extra_domains: extra,
                   running_vm_ids: [running],
                   ip_resolver: fn @b58 -> "10.0.0.2" end
                 )
               )
    end
  end

  test "a route uses the address the live VM has, not the one it would be given", %{dir: dir} do
    path = Path.join(dir, "apps.toml")
    {check, _} = file_check(path, fn _ -> [] end)
    real = "10.251.207.127"
    refute Mjolnir.Network.allocate_ip(@b58) == real

    opts =
      file_opts(path, check, [row("app", @uuid), row("booting", "vm-new")],
        vm_list: fn ->
          [
            %{id: @b58, state: :running, net_config: %{guest_ip: real}},
            %{id: "vm-new", state: :booting, net_config: nil}
          ]
        end
      )
      |> Keyword.drop([:running_vm_ids, :ip_resolver])

    assert {:ok, routes, {:confirmed, _}} = Mjolnir.Gateway.Routes.render_and_reload(opts)
    booting = Mjolnir.Network.allocate_ip("vm-new")
    assert Enum.map(routes, &{&1.address, &1.port}) == [{real, 3000}, {booting, 3000}]
  end

  test "many blocked VMs do not use up the publication", %{dir: dir} do
    path = Path.join(dir, "apps.toml")
    {check, _} = file_check(path, fn _ -> [] end)
    parent = self()

    # Registered under a VM id, and silent when asked for their state.
    blocked =
      for i <- 1..40 do
        spawn_link(fn ->
          {:ok, _} = Elixir.Registry.register(Mjolnir.VMRegistry, "blocked-#{i}", nil)
          send(parent, :registered)
          Process.sleep(:infinity)
        end)
      end

    for _ <- blocked, do: assert_receive(:registered, 1_000)
    entry = {:ok, %{id: @b58, state: :running, net_config: %{guest_ip: "10.0.0.2"}}}
    start_supervised!({Mjolnir.Gateway.CutoverStandIn, register: @b58, snap: elem(entry, 1)})
    started = System.monotonic_time(:millisecond)

    opts =
      file_opts(path, check, [row("app", @b58), row("busy", "blocked-1")], budget: 10_000)
      |> Keyword.drop([:running_vm_ids, :ip_resolver])

    assert {:ok, routes, {:confirmed, _, ["busy.example.com"]}} =
             Mjolnir.Gateway.Routes.render_and_reload(opts)

    # The silent one has no record of intent, so it may be exiting: no route.
    assert Enum.map(routes, & &1.subdomain) == ["app"]
    assert System.monotonic_time(:millisecond) - started < 5_000

    for pid <- blocked do
      Process.unlink(pid)
      Process.exit(pid, :kill)
    end
  end

  test "a malformed label or port of one extra does not stop the others", %{dir: dir} do
    path = Path.join(dir, "apps.toml")
    {check, _} = file_check(path, fn _ -> [] end)

    for {fqdn, port} <- [
          {"app.example.com", 70_000},
          {"app.nowhere.org", 3000},
          {"app.example.com", false},
          {"Bad Name", 3000}
        ],
        label <- [%{name: "zine"}, {:a}, 7] do
      extra = [%{fqdn: fqdn, vm_id: "vm-b", port: port, app_name: label}]

      assert {:ok, [%{subdomain: "stable"}], {:confirmed, _, _}} =
               with(
                 {:ok, routes, {:confirmed, body}} <-
                   Publisher.render(
                     file_opts(path, check, [row("stable", "vm-d")], extra_domains: extra)
                   ),
                 do: {:ok, routes, {:confirmed, body, []}}
               )
    end
  end

  test "thousands of routes confirm well inside the deadline", %{dir: dir} do
    path = Path.join(dir, "apps.toml")
    {check, _} = file_check(path, fn _ -> [] end)
    entries = for i <- 1..2_100, do: row("app#{i}", "vm-b")
    started = System.monotonic_time(:millisecond)

    assert {:ok, routes, {:confirmed, _}} =
             Publisher.render(file_opts(path, check, entries, budget: 10_000))

    assert length(routes) == 2_100
    assert System.monotonic_time(:millisecond) - started < 5_000
  end

  test "an answer that arrives after the deadline is pending", %{dir: dir} do
    path = Path.join(dir, "apps.toml")
    {check, _} = file_check(path, fn _ -> [] end)
    {:ok, n} = Agent.start_link(fn -> 0 end)

    slow = fn call ->
      if Agent.get_and_update(n, &{&1, &1 + 1}) == 2, do: Process.sleep(700)
      check.(call)
    end

    assert {:ok, _, :pending} =
             Publisher.render(file_opts(path, slow, [row("app", "vm-b")], budget: 600))
  end

  test "no previous VM does not make a wrong endpoint a success", %{registry: name} do
    for {hosts, i} <-
          Enum.with_index([
            [],
            [exact("10.9.9.9", 3000)],
            [exact("10.0.0.2", 3001)],
            [exact("10.0.0.2", 3000), elsewhere(@domain)]
          ]),
        previous <- [nil, "vm-b"] do
      app = "neg#{i}#{previous && "b"}"
      if previous, do: seed(name, app, previous, @domain)
      ops = ops(name, publish: fn -> {:ok, :confirmed, hosts_body(hosts)} end)

      assert {:ok, %{route: "pending"}} =
               Runtime.start(app, "snap", @plan,
                 ops: ops,
                 routes_enabled: true,
                 custom_domain: @domain,
                 ticket_timeout: 1_000,
                 gateway_domain: "vm.example"
               )

      assert stops(ops) == []
    end
  end

  test "a first deploy and a redeploy of the same VM confirm on their own route", %{
    registry: name
  } do
    first = ops(name, publish: confirm_body("10.0.0.2", 3000))

    assert {:ok, result} =
             Runtime.start("app", "snap", @plan,
               ops: first,
               routes_enabled: true,
               custom_domain: @domain,
               ticket_timeout: 1_000,
               gateway_domain: "vm.example"
             )

    refute Map.has_key?(result, :route)

    again = ops(name, publish: confirm_body("10.0.0.2", 3000))
    assert {:ok, result} = start_linux(again)
    refute Map.has_key?(result, :route)
    assert stops(first) ++ stops(again) == []
  end

  test "an unknown address for the new VM is not reported as a conflict", %{registry: name} do
    seed(name, "app", "vm-a", @domain)

    ops =
      ops(name,
        publish: fn ->
          {:ok, :confirmed,
           hosts_body([Map.put(exact("10.0.0.2", 3000), "source", "gateway.d/apps.toml")])}
        end,
        vm_state: fn _ -> {:error, :not_found} end
      )

    assert {:ok, %{route: "pending", route_detail: detail}} = start_linux(ops)
    assert detail =~ "vm-a"
    refute detail =~ "conflicting"
    assert stops(ops) == []
  end

  test "an omitted name still reports the file that declares it", %{registry: name} do
    seed(name, "app", "vm-a", @domain)

    ops =
      ops(name,
        publish: fn -> {:ok, :confirmed, hosts_body([elsewhere(@domain)]), [@domain]} end
      )

    assert {:ok, %{route: "pending", route_detail: detail}} = start_linux(ops)
    assert detail =~ "gateway.d/00-early.toml"
    assert stops(ops) == []
  end

  test "a scoped IPv6 backend is not an address we compare" do
    assert Mjolnir.Gateway.Config.parse_backend("[fe80::1%2]:3000") == :error
  end

  defp start_linux(ops) do
    Runtime.start("app", "snap", @plan,
      ops: ops,
      routes_enabled: true,
      custom_domain: nil,
      ticket_timeout: 1_000,
      gateway_domain: "vm.example"
    )
  end

  defp seed(name, app, vm, domain) do
    attrs = %{release_snapshot: "snap", service_vm_id: vm, port: 3000}
    attrs = if is_binary(domain), do: Map.put(attrs, :custom_domain, domain), else: attrs
    assert {:ok, _} = Registry.put(name, app, attrs)
  end

  defp ops(name, extra) do
    {:ok, agent} = Agent.start_link(fn -> [] end)

    base = %{
      spawn: fn boot ->
        Agent.update(agent, &[{:spawn, boot} | &1])
        {:ok, %{id: "vm-b"}}
      end,
      get_ticket: fn _ -> {:ok, "ticket"} end,
      exec: fn _, _, _ -> {:ok, ""} end,
      registry_get: fn app -> Registry.get(name, app) end,
      registry_put: fn app, attrs -> Registry.put(name, app, attrs) end,
      stop: fn id ->
        Agent.update(agent, &[{:stop, id} | &1])
        :ok
      end,
      guest_ip: fn
        "vm-b" -> "10.0.0.2"
        "vm-c" -> "10.0.0.3"
        _ -> "10.0.0.1"
      end,
      reserved_hosts: fn -> {:ok, MapSet.new()} end,
      apexes: fn -> {:ok, ["example.com"]} end,
      generation: fn id -> Registry.generation(name, id) end,
      __agent: agent
    }

    merged = Map.merge(base, Map.new(extra))

    merged =
      Map.put_new_lazy(merged, :vm_state, fn ->
        ip = merged.guest_ip

        fn id ->
          case ip.(id) do
            addr when is_binary(addr) -> {:ok, %{net_config: %{guest_ip: addr}}}
            _ -> {:ok, %{net_config: nil}}
          end
        end
      end)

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

  defp stops(ops), do: for({:stop, id} <- events(ops), do: id)
  defp events(%{__agent: agent}), do: Agent.get(agent, & &1) |> Enum.reverse()

  defp confirm_body(ip, port) do
    fn -> {:ok, :confirmed, hosts_body([exact(ip, port)])} end
  end

  defp exact(ip, port), do: %{"fqdn" => @domain, "kind" => "route", "backend" => "#{ip}:#{port}"}

  defp hosts_body(hosts) do
    hosts = Enum.map(hosts, &Sim.host/1)

    %{
      "version" => 1,
      "digest" => digest(),
      "apexes" => [%{"suffix" => "example.com"}],
      "hosts" => hosts,
      "names" => []
    }
  end

  defp empty_body(call \\ %{}) do
    _ = call
    hosts_body([])
  end

  defp digest, do: String.duplicate("ab", 32)

  defp self_holder! do
    Process.get(:cutover_holder) || self()
  end

  defp adopt_live(name, app, vm) do
    assert {:ok, _} =
             Mjolnir.API.Adopt.adopt(app, vm, 3000,
               force: true,
               ops: [
                 registry_get: fn
                   ^app -> {:error, :not_found}
                   other -> Registry.get(name, other)
                 end,
                 registry_put: &Registry.put(name, &1, &2),
                 vm_get: fn _ -> {:ok, %{id: vm}} end,
                 snapshot: fn _, snap -> {:ok, %{name: snap}} end,
                 reconcile: fn -> :ok end
               ],
               release_snapshot: "snap"
             )
  end

  defp assert_eventually(fun, attempts \\ 50)
  defp assert_eventually(fun, 0), do: assert(fun.())

  defp assert_eventually(fun, attempts) do
    if fun.() do
      :ok
    else
      Process.sleep(20)
      assert_eventually(fun, attempts - 1)
    end
  end
end
