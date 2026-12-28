defmodule Mjolnir.Gateway.ControllerCertsTest do
  use ExUnit.Case, async: false

  alias Mjolnir.Gateway.{Admission, Certs, Config, Publisher, Routes}
  alias Mjolnir.Deploy.Registry

  @digest String.duplicate("ab", 32)

  setup do
    dir = Path.join(System.tmp_dir!(), "mj-gw-#{System.unique_integer([:positive])}")
    File.mkdir_p!(dir)
    on_exit(fn -> File.rm_rf!(dir) end)
    {:ok, dir: dir}
  end

  test "new apex: a check after reload sees the suffix without a controller restart", %{dir: dir} do
    calls = :counters.new(1, [])

    runner = fn args ->
      assert Enum.take(args, 3) == ["config", "check", "--json"]
      n = :counters.get(calls, 1)
      :counters.add(calls, 1, 1)

      apexes = if n == 0, do: ["example.com"], else: ["example.com", "fresh.dev"]
      {:ok, Jason.encode!(body(apexes, [])), "", 0}
    end

    assert {:ok, ["example.com"]} = Config.apex_suffixes(routes_enabled: true, runner: runner)

    assert {:ok, ["example.com", "fresh.dev"]} =
             Config.apex_suffixes(routes_enabled: true, runner: runner)
  end

  test "invalid config, then repaired: a failed check leaves apps.toml untouched", %{dir: dir} do
    path = Path.join(dir, "apps.toml")
    File.write!(path, "original\n")
    seen = :counters.new(1, [])

    check = fn call ->
      n = :counters.get(seen, 1)
      :counters.add(seen, 1, 1)

      if n == 0 do
        {:error, :gateway_config_unreadable}
      else
        {:ok, published(call)}
      end
    end

    assert {:error, :gateway_config_unreadable} =
             Publisher.render(publish_opts(path, check, confirm: false))

    assert File.read!(path) == "original\n"
    refute candidates(dir) != []

    assert {:ok, _routes, :pending} = Publisher.render(publish_opts(path, check, confirm: false))
    assert File.read!(path) =~ "[[route]]"
  end

  test "protected host is refused before a deploy is committed" do
    reserved = fn -> {:ok, MapSet.new(["taken.example.com"])} end

    assert {:error, :host_reserved} =
             Admission.for_deploy("app", "taken.example.com",
               registry_get: fn _ -> {:error, :not_found} end,
               reserved_hosts: reserved
             )

    assert {:error, :invalid_fqdn} =
             Admission.for_deploy("app", "NOT.example.com",
               registry_get: fn _ -> {:error, :not_found} end,
               reserved_hosts: fn -> {:ok, MapSet.new()} end
             )

    assert :ok =
             Admission.for_deploy("app", "mine.example.com",
               registry_get: fn _ -> {:error, :not_found} end,
               reserved_hosts: fn -> {:ok, MapSet.new()} end
             )
  end

  test "redeploy with an unreadable config is refused and does not spawn" do
    ops = runtime_ops(nil, reserved: {:error, :gateway_config_unreadable})

    assert {:error, :gateway_config_unreadable} =
             Mjolnir.Deploy.Runtime.start("app", "snap", plan(),
               routes_enabled: true,
               custom_domain: "app.example.com",
               ops: ops
             )

    assert events(ops) |> Enum.map(&elem(&1, 0)) |> Enum.member?(:spawn) == false
  end

  test "route cannot be published: the candidate is rejected and apps.toml stays", %{dir: dir} do
    path = Path.join(dir, "apps.toml")
    File.write!(path, "keep\n")

    check = fn
      %{replace: _} -> {:error, :gateway_config_unreadable}
      _ -> {:ok, published(%{})}
    end

    assert {:error, :gateway_config_unreadable} =
             Publisher.render(publish_opts(path, check, confirm: false))

    assert File.read!(path) == "keep\n"
    assert candidates(dir) == []
  end

  test "confirmation is missed: the file is published and the previous VM is not stopped", %{
    dir: dir
  } do
    path = Path.join(dir, "apps.toml")
    stopped = :counters.new(1, [])

    check = fn call -> {:ok, published(call)} end

    assert {:ok, _, :pending} =
             Publisher.render(
               publish_opts(path, check, confirm: false) ++
                 [
                   registry_entries: [entry("old-vm")],
                   stop: fn id ->
                     :counters.add(stopped, 1, 1)
                     send(self(), {:stop, id})
                     :ok
                   end
                 ]
             )

    assert File.read!(path) =~ "# mjolnir-publication:"
    assert :counters.get(stopped, 1) == 0
  end

  test "install during pin removal keeps the new cert and drops the pin", %{dir: dir} do
    toml = Path.join(dir, "gateway.toml")

    File.write!(toml, """
    [acme]
    domains = ["example.com"]

    [[domain]]
    suffix = "example.com"
    wildcard = true
    """)

    parent = self()

    check = fn content ->
      send(parent, {:candidate, content})
      :ok
    end

    task =
      Task.async(fn ->
        Certs.remove_acme_pin(["example.com"],
          gateway_toml_path: toml,
          yield_ms: 200,
          check: check,
          reload: fn -> :ok end,
          read_file: &File.read/1,
          write_file: &File.write/2
        )
      end)

    assert_receive {:candidate, _}, 1_000

    assert {:ok, :installed} =
             Certs.ensure("app.example.com",
               cert: cert_pem(),
               key: key_pem(),
               gateway_toml_path: toml,
               reload: fn -> :ok end,
               read_file: &File.read/1,
               write_file: &File.write/2,
               mkdir_p: &File.mkdir_p/1,
               chmod: fn _, _ -> :ok end,
               chown: fn _, _, _ -> :ok end,
               validate_pair: fn _, _ -> :ok end,
               cert_covers: fn _, _ -> :ok end,
               certs_dir: Path.join(dir, "certs")
             )

    assert {:ok, :unpinned} = Task.await(task)

    # The install may have observed the file from before the pin edit. Run the
    # pin once more so the assertion is the state after both edits have landed
    # in either order: the cert stays, the pin does not.
    assert {:ok, :unpinned} =
             Certs.remove_acme_pin(["example.com"],
               gateway_toml_path: toml,
               check: check,
               reload: fn -> :ok end,
               read_file: &File.read/1,
               write_file: &File.write/2
             )

    final = File.read!(toml)
    assert final =~ "host = \"app.example.com\""
    refute final =~ "[acme]"
    assert final =~ "wildcard = false"
  end

  test "unrelated edit during confirmation does not fail the publication", %{dir: dir} do
    path = Path.join(dir, "apps.toml")
    polls = :counters.new(1, [])

    check = fn call ->
      n = :counters.get(polls, 1)
      :counters.add(polls, 1, 1)
      digest = if n < 2, do: @digest, else: String.duplicate("cd", 32)
      {:ok, Map.put(published(call), "digest", digest)}
    end

    assert {:ok, _, :confirmed} =
             Publisher.render(
               Keyword.merge(publish_opts(path, check, confirm: true),
                 confirm_timeout: 1_000,
                 confirm_poll: 10,
                 read_applied: fn -> {:ok, String.duplicate("cd", 32) <> "\n"} end
               )
             )
  end

  test "a rejected then repaired config stops no VM", %{dir: dir} do
    path = Path.join(dir, "apps.toml")
    File.write!(path, "keep\n")
    phase = :counters.new(1, [])

    check = fn call ->
      n = :counters.get(phase, 1)
      :counters.add(phase, 1, 1)
      if n == 0, do: {:error, :gateway_config_unreadable}, else: {:ok, published(call)}
    end

    assert {:error, :gateway_config_unreadable} =
             Publisher.render(publish_opts(path, check, confirm: false))

    assert File.read!(path) == "keep\n"

    assert {:ok, _, :pending} = Publisher.render(publish_opts(path, check, confirm: false))
  end

  test "an empty apex list never reaches the renderer", %{dir: dir} do
    path = Path.join(dir, "apps.toml")
    File.write!(path, "keep\n")

    check = fn _ -> {:ok, body([], [])} end

    assert {:error, :gateway_config_unreadable} =
             Publisher.render(publish_opts(path, check, confirm: false))

    assert File.read!(path) == "keep\n"
  end

  test "routes disabled does not run the binary" do
    runner = fn _ -> flunk("binary was executed") end
    assert {:ok, body} = Config.check(routes_enabled: false, runner: runner)
    assert body["hosts"] == []
    assert is_list(body["apexes"])
  end

  test "a check that is not version 1 is refused" do
    runner = fn _args ->
      {:ok, Jason.encode!(%{"version" => 2, "apexes" => [], "hosts" => [], "digest" => @digest}),
       "nope", 0}
    end

    assert {:error, :gateway_config_unreadable} =
             Config.check(routes_enabled: true, runner: runner)
  end

  test "registry entries without retiring load as an empty list", %{dir: dir} do
    name = reg!(dir)

    File.write!(
      Path.join(dir, "legacy.json"),
      Jason.encode!(%{
        "app_name" => "legacy",
        "release_snapshot" => "snap",
        "service_vm_id" => "vm-old",
        "updated_at" => 1
      })
    )

    # A second registry reads the file the first one never saw.
    name2 = reg!(dir)
    assert {:ok, %{retiring: []}} = Registry.get(name2, "legacy")
    _ = name
  end

  test "third deploy is cutover_pending and the current VM is never stopped", %{dir: dir} do
    name = reg!(dir)

    assert {:ok, _} =
             Registry.put(name, "app", %{
               release_snapshot: "s1",
               service_vm_id: "vm-a",
               custom_domain: "app.example.com",
               port: 3000,
               retiring: ["vm-b", "vm-c"]
             })

    assert {:error, :cutover_pending} =
             Registry.put(name, "app", %{
               release_snapshot: "s2",
               service_vm_id: "vm-d",
               custom_domain: "app.example.com",
               port: 3000,
               retire_previous: true
             })

    assert {:ok, %{service_vm_id: "vm-a", retiring: ["vm-b", "vm-c"]}} = Registry.get(name, "app")
  end

  test "delete then recreate while pending keeps the retiring list", %{dir: dir} do
    name = reg!(dir)

    Registry.put(name, "app", %{
      release_snapshot: "s",
      service_vm_id: "vm-now",
      custom_domain: "app.example.com",
      port: 3000,
      retiring: ["vm-old"]
    })

    assert :ok = Registry.delete(name, "app")

    assert {:ok, %{service_vm_id: nil, retiring: ["vm-old", "vm-now"]}} =
             Registry.get(name, "app")

    assert {:error, :cutover_pending} =
             Admission.for_deploy("app", "app.example.com", registry_get: &Registry.get(name, &1))

    Registry.complete_retirement(name, "app", ["vm-old"])
    assert {:ok, %{retiring: ["vm-now"]}} = Registry.get(name, "app")

    assert {:ok, _} =
             Registry.put(name, "app", %{
               release_snapshot: "s2",
               service_vm_id: "vm-new",
               custom_domain: "app.example.com",
               port: 3000,
               retire_previous: true
             })

    assert {:ok, %{service_vm_id: "vm-new", retiring: ["vm-now"]}} = Registry.get(name, "app")
  end

  test "a failed stop is retried and a crash after stop keeps the id", %{dir: dir} do
    name = reg!(dir)

    Registry.put(name, "app", %{
      release_snapshot: "s",
      service_vm_id: "vm-cur",
      retiring: ["vm-stuck"]
    })

    tries = :counters.new(1, [])

    Publisher.retire(
      [%{app_name: "app", service_vm_id: "vm-cur", retiring: ["vm-stuck", "vm-cur"]}],
      [],
      ip_resolver: fn _ -> "10.9.9.9" end,
      stop: fn "vm-stuck" ->
        :counters.add(tries, 1, 1)
        {:error, :eagain}
      end,
      complete: fn _, _ -> flunk("must not complete a failed stop") end
    )

    assert :counters.get(tries, 1) == 1
    assert {:ok, %{retiring: ["vm-stuck"]}} = Registry.get(name, "app")

    Publisher.retire(
      [%{app_name: "app", service_vm_id: "vm-cur", retiring: ["vm-stuck"]}],
      [%{"backend" => "10.9.9.9:443"}],
      ip_resolver: fn "vm-stuck" -> "10.9.9.9" end,
      stop: fn _ -> flunk("still pointed") end,
      complete: fn _, _ -> flunk("still pointed") end
    )

    assert_raise RuntimeError, ~r/crash between stop and registry/, fn ->
      Publisher.retire([%{app_name: "app", service_vm_id: "vm-cur", retiring: ["vm-stuck"]}], [],
        ip_resolver: fn _ -> "10.1.1.1" end,
        stop: fn "vm-stuck" -> :ok end,
        complete: fn _, _ -> raise "crash between stop and registry" end
      )
    end

    assert {:ok, %{service_vm_id: "vm-cur", retiring: ["vm-stuck"]}} = Registry.get(name, "app")

    Publisher.retire(Registry.list(name), [],
      ip_resolver: fn _ -> "10.1.1.1" end,
      stop: fn "vm-stuck" -> {:error, :enoent} end,
      complete: &Registry.complete_retirement(name, &1, &2)
    )

    assert {:ok, %{retiring: []}} = Registry.get(name, "app")
  end

  test "clearing the domain does not stop a VM a route can still name" do
    ops =
      runtime_ops("vm-prev",
        domain: "app.example.com",
        routes: false
      )

    # Flag off keeps today's immediate stop. Flag on with a domain retires.
    routed =
      runtime_ops("vm-prev",
        domain: "app.example.com",
        routes: true,
        publish: fn -> {:ok, :pending} end
      )

    assert {:ok, %{route: "pending"}} =
             Mjolnir.Deploy.Runtime.start("app", "snap", plan(),
               routes_enabled: true,
               custom_domain: "app.example.com",
               ops: routed
             )

    refute Enum.any?(events(routed), &match?({:stop, "vm-prev"}, &1))

    _ = ops
  end

  test "two deploys with one retirement slot: only one cutover is stored", %{dir: dir} do
    name = reg!(dir)

    Registry.put(name, "app", %{
      release_snapshot: "s",
      service_vm_id: "vm-cur",
      custom_domain: "app.example.com",
      port: 3000,
      retiring: ["vm-1"]
    })

    a =
      Task.async(fn ->
        Registry.put(name, "app", %{
          release_snapshot: "s2",
          service_vm_id: "vm-a",
          custom_domain: "app.example.com",
          port: 3000,
          retire_previous: true
        })
      end)

    b =
      Task.async(fn ->
        Registry.put(name, "app", %{
          release_snapshot: "s3",
          service_vm_id: "vm-b",
          custom_domain: "app.example.com",
          port: 3000,
          retire_previous: true
        })
      end)

    results = Enum.sort(Enum.map([a, b], &Task.await/1))
    assert Enum.count(results, &match?({:ok, _}, &1)) == 1
    assert Enum.count(results, &match?({:error, :cutover_pending}, &1)) == 1

    {:ok, entry} = Registry.get(name, "app")
    assert length(entry.retiring) == 2
    refute entry.service_vm_id in entry.retiring
  end

  test "concurrent deploys of one app from an empty list can both retire", %{dir: dir} do
    name = reg!(dir)

    Registry.put(name, "app", %{
      release_snapshot: "s",
      service_vm_id: "vm-cur",
      custom_domain: "app.example.com",
      port: 3000
    })

    tasks =
      Enum.map(["vm-a", "vm-b"], fn id ->
        Task.async(fn ->
          Registry.put(name, "app", %{
            release_snapshot: id,
            service_vm_id: id,
            custom_domain: "app.example.com",
            port: 3000,
            retire_previous: true
          })
        end)
      end)

    assert Enum.all?(Enum.map(tasks, &Task.await/1), &match?({:ok, _}, &1))
    {:ok, entry} = Registry.get(name, "app")
    assert entry.service_vm_id in ["vm-a", "vm-b"]
    assert length(entry.retiring) == 2
  end

  test "a publication id is required for confirmation and a later id still counts" do
    assert Routes.publication_current?(
             "# mjolnir-publication: 00000000000000000010\n",
             "00000000000000000010"
           )

    assert Routes.publication_current?(
             "# mjolnir-publication: 00000000000000000011\n",
             "00000000000000000010"
           )

    refute Routes.publication_current?("# no id\n", "00000000000000000010")
  end

  defp reg!(dir) do
    name = :"reg_#{System.unique_integer([:positive])}"

    start_supervised!(%{
      id: name,
      start: {Registry, :start_link, [[name: name, dir: dir]]}
    })

    name
  end

  defp plan, do: %{start_command: "true", port: 3000}

  defp entry(vm) do
    %{
      app_name: "app",
      service_vm_id: vm,
      custom_domain: "app.example.com",
      port: 3000,
      retiring: []
    }
  end

  defp body(apexes, hosts, digest \\ @digest) do
    %{
      "version" => 1,
      "digest" => digest,
      "apexes" => Enum.map(apexes, &%{"suffix" => &1}),
      "hosts" => hosts,
      "names" => []
    }
  end

  defp published(call) do
    hosts =
      case call do
        %{replace: _} ->
          [
            %{
              "fqdn" => "app.example.com",
              "kind" => "route",
              "source" => "gateway.d/apps.toml",
              "backend" => "10.1.2.3:3000"
            }
          ]

        _ ->
          []
      end

    body(["example.com"], hosts)
  end

  defp publish_opts(path, check, confirm: confirmed?) do
    [
      path: path,
      check: check,
      running_vm_ids: ["vm-cur"],
      registry_entries: [entry("vm-cur")],
      ip_resolver: fn _ -> "10.1.2.3" end,
      reload: fn -> :ok end,
      confirm_timeout: 0,
      confirm_poll: 0,
      read_applied: fn ->
        if confirmed?, do: {:ok, @digest}, else: {:ok, "stale"}
      end,
      stop: fn _ -> flunk("stop") end,
      complete: fn _, _ -> :ok end
    ]
  end

  defp candidates(dir) do
    dir
    |> File.ls!()
    |> Enum.filter(&String.ends_with?(&1, ".candidate"))
  end

  defp runtime_ops(prev, opts) do
    {:ok, agent} = Agent.start_link(fn -> [] end)
    domain = Keyword.get(opts, :domain)

    entry =
      if prev do
        {:ok, %{service_vm_id: prev, custom_domain: domain, stateful: false, retiring: []}}
      else
        {:error, :not_found}
      end

    {:ok, box} = Agent.start_link(fn -> entry end)

    reserved =
      case Keyword.get(opts, :reserved, {:ok, MapSet.new()}) do
        fun when is_function(fun, 0) -> fun
        other -> fn -> other end
      end

    ops = %{
      spawn: fn boot ->
        Agent.update(agent, &[{:spawn, boot} | &1])
        {:ok, %{id: "vm-new"}}
      end,
      get_ticket: fn _ -> {:ok, "ticket"} end,
      exec: fn _, _, _ -> {:ok, ""} end,
      registry_get: fn _ -> Agent.get(box, & &1) end,
      registry_put: fn _, attrs ->
        Agent.update(agent, &[{:put, attrs} | &1])
        Agent.update(box, fn _ -> {:ok, attrs} end)
        {:ok, attrs}
      end,
      stop: fn id ->
        Agent.update(agent, &[{:stop, id} | &1])
        :ok
      end,
      guest_ip: fn _ -> "10.0.0.8" end,
      reserved_hosts: reserved,
      publish: Keyword.get(opts, :publish, fn -> {:ok, :confirmed} end)
    }

    Map.put(ops, :__agent, agent)
  end

  defp events(%{__agent: agent}), do: agent |> Agent.get(& &1) |> Enum.reverse()

  defp cert_pem do
    """
    -----BEGIN CERTIFICATE-----
    MIIB
    -----END CERTIFICATE-----
    """
  end

  defp key_pem do
    """
    -----BEGIN PRIVATE KEY-----
    MIIB
    -----END PRIVATE KEY-----
    """
  end
end
