defmodule Mjolnir.Gateway.CutoverTest do
  use ExUnit.Case, async: false

  alias Mjolnir.Deploy.Registry
  alias Mjolnir.Deploy.Runtime
  alias Mjolnir.Gateway.Publisher
  alias Mjolnir.Gateway.RouteReconciler

  @plan %{start_command: "true", port: 3000}
  @domain "app.example.com"
  @guest %{
    pin: %{pin: "bun-microkernel-1", cmdline: "console=ttyS0", kernel_sha256: "ab"},
    entry: "dist/server.js",
    image: %{path: "/images/d1.ext4", digest: "d1", size: 1, entry: "dist/server.js", files: []},
    app_slug: "app"
  }

  setup do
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

  test "an unparseable backend and a missing host field keep the previous VM", %{registry: name} do
    seed(name, "app", "vm-a", @domain)

    bad =
      hosts_body([
        %{"fqdn" => @domain, "backend" => "10.0.0.2:3000"},
        %{"fqdn" => "x.example.com", "backend" => "not-a-backend"}
      ])

    ops = ops(name, publish: fn -> {:ok, :confirmed, bad} end)
    assert {:ok, %{route: "pending"}} = start_linux(ops)
    assert stops(ops) == []
  end

  test "overlapping deploys name the VM the write displaced", %{registry: name} do
    seed(name, "app", "vm-a", @domain)
    {:ok, gate} = Agent.start_link(fn -> 0 end)

    spawn_fun = fn _boot ->
      n = Agent.get_and_update(gate, fn i -> {i, i + 1} end)
      id = if n == 0, do: "vm-b", else: "vm-c"
      send(self_holder!(), {:arrived, id, self()})
      assert_receive(:release, 2_000)
      {:ok, %{id: id}}
    end

    publish = fn ->
      receive do
        {:publish_as, :stop} -> {:ok, :confirmed, hosts_body([exact("10.0.0.2", 3000)])}
        {:publish_as, :keep} -> {:ok, :pending}
      after
        2_000 -> {:ok, :pending}
      end
    end

    parent = self()

    b =
      Task.async(fn ->
        Process.put(:cutover_holder, parent)
        start_linux(ops(name, spawn: spawn_fun, publish: publish))
      end)

    c =
      Task.async(fn ->
        Process.put(:cutover_holder, parent)
        start_linux(ops(name, spawn: spawn_fun, publish: publish))
      end)

    assert_receive {:arrived, "vm-b", b_pid}
    assert_receive {:arrived, "vm-c", c_pid}
    send(b_pid, :release)

    assert_eventually(fn ->
      match?({:ok, %{service_vm_id: "vm-b"}}, Registry.get(name, "app"))
    end)

    send(c_pid, :release)

    assert_eventually(fn ->
      match?({:ok, %{service_vm_id: "vm-c"}}, Registry.get(name, "app"))
    end)

    send(b_pid, {:publish_as, :stop})
    send(c_pid, {:publish_as, :keep})

    b_task = Enum.find([b, c], &(&1.pid == b_pid))
    c_task = Enum.find([b, c], &(&1.pid == c_pid))
    assert {:ok, b_result} = Task.await(b_task, 5_000)
    assert {:ok, c_result} = Task.await(c_task, 5_000)
    refute Map.has_key?(b_result, :route)
    assert c_result.route == "pending"
    assert c_result.route_detail =~ "vm-b"
    refute c_result.route_detail =~ "vm-a"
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

    put = fn app, attrs ->
      attrs = Map.delete(attrs, :custom_domain)
      Registry.put(name, app, attrs)
    end

    # Change the stored domain before the deploy's write by doing it inside get
    # after the first read: the second get is the write's existing row.
    ops =
      ops(name,
        registry_put: fn app, attrs ->
          Registry.put(name, "app", %{
            release_snapshot: "snap",
            service_vm_id: "vm-a",
            custom_domain: "new.example.com",
            port: 3000
          })

          Registry.put(name, app, Map.delete(attrs, :custom_domain))
        end,
        publish: fn ->
          {:ok, :confirmed,
           hosts_body([%{"fqdn" => "new.example.com", "backend" => "10.0.0.2:3000"}])}
        end
      )

    assert {:ok, result} = start_linux(ops)
    refute Map.has_key?(result, :route)
    assert stops(ops) == ["vm-a"]
    _ = put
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

  test "a controller restart drops the in-memory count so a late stop does not happen", %{
    dir: dir,
    registry: name
  } do
    seed(name, "app", "vm-a", @domain)

    {:ok, %{displacement: %{count: count, epoch: epoch}}} =
      Registry.put(name, "app", %{
        release_snapshot: "snap",
        service_vm_id: "vm-b",
        port: 3000
      })

    GenServer.stop(Process.whereis(name))

    name2 = :"cutover_reg_#{System.unique_integer([:positive])}"

    start_supervised!(%{
      id: name2,
      start: {Registry, :start_link, [[name: name2, dir: dir]]}
    })

    assert {:ok, %{count: 0, epoch: epoch2}} = Registry.generation(name2, "vm-a")
    assert epoch2 != epoch
    assert count >= 0
    assert {:error, :not_found} = Registry.get(name2, "gone")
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

  test "a route left out of the render is not installed and is retried", %{dir: dir} do
    path = Path.join(dir, "apps.toml")
    File.write!(path, "keep\n")

    check = fn _ ->
      {:ok, hosts_body([])}
    end

    assert {:error, :route_not_in_check} =
             Publisher.render(
               path: path,
               check: check,
               registry_entries: [
                 %{app_name: "app", service_vm_id: "vm", custom_domain: @domain, port: 3000}
               ],
               running_vm_ids: ["vm"],
               ip_resolver: fn _ -> "10.0.0.2" end,
               reload: fn -> :ok end,
               budget: 1_000
             )

    assert File.read!(path) == "keep\n"
  end

  test "output does not extend the publication deadline and the child is gone" do
    script =
      Path.join(System.tmp_dir!(), "gw-sleep-#{System.unique_integer([:positive])}.sh")

    File.write!(script, "#!/bin/sh\nwhile true; do echo tick; sleep 0.2; done\n")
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
  end

  test "triggers during a publication collapse into one later publication", %{dir: dir} do
    path = Path.join(dir, "apps.toml")
    {:ok, n} = Agent.start_link(fn -> 0 end)

    check = fn _ ->
      Agent.update(n, &(&1 + 1))
      Process.sleep(80)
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
           budget: 1_000
         ]
       ]}
    )

    RouteReconciler.trigger(name)
    task = Task.async(fn -> RouteReconciler.publish(name) end)
    RouteReconciler.trigger(name)
    RouteReconciler.trigger(name)
    assert {:ok, :confirmed, _} = Task.await(task, 5_000)
    Process.sleep(250)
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

    Map.merge(base, Map.new(extra))
  end

  defp stops(ops), do: for({:stop, id} <- events(ops), do: id)
  defp events(%{__agent: agent}), do: Agent.get(agent, & &1) |> Enum.reverse()

  defp confirm_body(ip, port) do
    fn -> {:ok, :confirmed, hosts_body([exact(ip, port)])} end
  end

  defp exact(ip, port), do: %{"fqdn" => @domain, "backend" => "#{ip}:#{port}"}

  defp hosts_body(hosts) do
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
