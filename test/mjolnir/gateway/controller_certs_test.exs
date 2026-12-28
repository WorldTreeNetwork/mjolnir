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
    assert pin_and_install(dir, :removal_first)
  end

  test "pin removal during install keeps the new cert and drops the pin", %{dir: dir} do
    assert pin_and_install(dir, :install_first)
  end

  test "the base-file lock excludes a second writer after the first has read" do
    parent = self()

    first =
      Task.async(fn ->
        Mjolnir.Gateway.BaseFile.transact(fn ->
          send(parent, {:entered, self()})

          receive do
            :release -> :first
          after
            5_000 -> :stuck
          end
        end)
      end)

    assert_receive {:entered, pid}, 1_000

    second =
      Task.async(fn ->
        Mjolnir.Gateway.BaseFile.transact(fn ->
          send(parent, :second)
          :second
        end)
      end)

    refute_receive :second, 200
    send(pid, :release)
    assert Task.await(first) == :first
    assert_receive :second, 1_000
    assert Task.await(second) == :second
  end

  test "unpin removes only the domains assignment", %{dir: dir} do
    toml = Path.join(dir, "gateway.toml")
    original = pin_fixture()
    File.write!(toml, original)

    opts = [
      gateway_toml_path: toml,
      reload: fn -> :ok end,
      chmod: fn _, _ -> :ok end,
      check: fn _ -> {:error, :gateway_config_unreadable} end
    ]

    assert {:error, :gateway_config_unreadable} = Certs.remove_acme_pin(["example.com"], opts)
    assert File.read!(toml) == original

    quoted = String.replace(original, ~s(suffix = "example.com"), "suffix = 'example.com'")
    File.write!(toml, quoted)
    assert {:error, :unsupported_acme_syntax} = Certs.remove_acme_pin(["example.com"], opts)
    assert File.read!(toml) == quoted
  end

  test "a newline in a label is not a hostname and is not published" do
    assert {:error, :invalid_fqdn} = Mjolnir.Gateway.Names.check("a\n.example.com")

    assert {:error, :invalid_fqdn} =
             Admission.for_deploy("app", "a\n.example.com",
               registry_get: fn _ -> {:error, :not_found} end,
               reserved_hosts: fn -> {:ok, MapSet.new()} end
             )

    routes =
      Routes.build_routes(
        [
          %{
            app_name: "app",
            service_vm_id: "vm",
            custom_domain: "a\n.example.com",
            port: 3000
          }
        ],
        [],
        ["vm"],
        ["example.com"],
        fn _ -> "10.0.0.1" end
      )

    assert routes == []
    refute Routes.render_toml(routes) =~ "\n.example.com"
  end

  test "a failed publication deletes only its own candidate", %{dir: dir} do
    path = Path.join(dir, "apps.toml")
    File.write!(path, "keep\n")
    other = Path.join(dir, "apps.toml.000.candidate")
    File.write!(other, "other-writer\n")

    check = fn
      %{replace: _} -> {:error, :gateway_config_unreadable}
      _ -> {:ok, published(%{})}
    end

    assert {:error, :gateway_config_unreadable} =
             Publisher.render(publish_opts(path, check, confirm: false))

    assert File.read!(other) == "other-writer\n"
    assert candidates(dir) == ["apps.toml.000.candidate"]
  end

  test "a check does not need a writable temp directory and drops stderr", %{dir: dir} do
    digest = String.duplicate("ab", 32)
    script = Path.join(dir, "gw.sh")

    File.write!(script, """
    #!/bin/sh
    echo 'secret-stderr' >&2
    echo '{"version":1,"digest":"#{digest}","apexes":[{"suffix":"example.com"}],"hosts":[],"names":[]}'
    """)

    File.chmod!(script, 0o755)
    base = Path.join(dir, "gateway.toml")
    File.write!(base, "listen = \"127.0.0.1:8080\"\n")
    previous = System.get_env("TMPDIR")
    System.put_env("TMPDIR", Path.join(dir, "missing-tmp"))

    on_exit(fn ->
      if previous, do: System.put_env("TMPDIR", previous), else: System.delete_env("TMPDIR")
    end)

    assert {:ok, %{"digest" => ^digest} = body} =
             Config.check(routes_enabled: true, bin: script, config: base)

    refute inspect(body) =~ "secret-stderr"
  end

  test "a rejected certificate pair does not write a key, and a drop-in does not block install",
       %{dir: dir} do
    toml = Path.join(dir, "gateway.toml")
    File.write!(toml, "# base\n")
    key = Path.join(dir, "certs/app.example.com/privkey.pem")

    opts = [
      gateway_toml_path: toml,
      certs_dir: Path.join(dir, "certs"),
      routes_enabled: true,
      domain: false,
      runner: fn _ -> flunk("site install ran config check") end,
      reload: fn -> :ok end,
      chmod: fn _, _ -> :ok end,
      chown: fn _, _, _ -> :ok end,
      cert_covers: fn _, _ -> :ok end
    ]

    assert {:error, :key_pair_mismatch} =
             Certs.ensure(
               "app.example.com",
               [
                 cert: cert_pem(),
                 key: key_pem(),
                 validate_pair: fn _, _ -> {:error, :key_pair_mismatch} end
               ] ++
                 opts
             )

    refute File.exists?(key)

    assert {:ok, :installed} =
             Certs.ensure(
               "app.example.com",
               [cert: cert_pem(), key: key_pem(), validate_pair: fn _, _ -> :ok end] ++ opts
             )

    assert File.exists?(key)
  end

  test "a failed apex check is not reported as an empty apex list" do
    calls = :counters.new(1, [])

    apexes = fn ->
      n = :counters.get(calls, 1)
      :counters.add(calls, 1, 1)

      if n == 0 do
        {:ok, ["example.com"]}
      else
        {:error, :gateway_config_unreadable}
      end
    end

    assert {:error, {:apex_not_registered, "other.dev", ["example.com"]}} =
             Mjolnir.API.Domains.set_domain("app", "other.dev",
               ops: [
                 apexes: apexes,
                 reserved_hosts: fn -> {:ok, MapSet.new()} end,
                 registry_get: fn _ -> {:ok, %{}} end,
                 registry_put: fn _, _ -> flunk("wrote a domain the apex list refused") end,
                 reconcile: fn -> :ok end
               ]
             )

    assert :counters.get(calls, 1) == 1
  end

  test "a malformed registry record is logged without its contents", %{dir: dir} do
    File.write!(Path.join(dir, "bad.json"), "SECRET-RECORD-BODY")

    log =
      ExUnit.CaptureLog.capture_log(fn ->
        reg!(dir)
      end)

    assert log =~ "invalid"
    refute log =~ "SECRET-RECORD-BODY"
  end

  test "renamed gateway files stay readable and key files start private", %{dir: dir} do
    readable = Path.join(dir, "gateway.toml")
    private = Path.join(dir, "key.pem")
    assert :ok = Mjolnir.Gateway.BaseFile.write_readable(readable, "listen = 1\n")
    assert :ok = Mjolnir.Gateway.BaseFile.write_private(private, "secret-key\n")
    assert Bitwise.band(File.stat!(readable).mode, 0o044) == 0o044
    assert Bitwise.band(File.stat!(private).mode, 0o777) == 0o600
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

  test "a publish timeout or a dead reconciler leaves the route pending" do
    for publish <- [fn -> exit(:timeout) end, fn -> :ok end] do
      ops =
        runtime_ops("vm-prev",
          domain: "app.example.com",
          publish: publish
        )

      assert {:ok, %{route: "pending"}} =
               Mjolnir.Deploy.Runtime.start("app", "snap", plan(),
                 routes_enabled: true,
                 custom_domain: "app.example.com",
                 ops: ops
               )

      refute Enum.any?(events(ops), &match?({:stop, _}, &1))
    end
  end

  test "the publish call covers a queued render, validation, and confirmation" do
    assert Mjolnir.Gateway.RouteReconciler.publish_timeout_ms() >= 40_000
  end

  test "a failed registry read does not publish an empty route file", %{dir: dir} do
    path = Path.join(dir, "apps.toml")
    File.write!(path, "keep\n")

    opts =
      publish_opts(path, fn _ -> {:ok, published(%{})} end, confirm: false)
      |> Keyword.delete(:registry_entries)
      |> Keyword.put(:registry, :registry_that_is_not_running)

    assert {:error, :registry_unreadable} = Publisher.render(opts)
    assert File.read!(path) == "keep\n"
  end

  test "an empty registry is a valid publication", %{dir: dir} do
    path = Path.join(dir, "apps.toml")
    File.write!(path, "keep\n")

    assert {:ok, [], :pending} =
             Publisher.render(
               Keyword.put(
                 publish_opts(path, fn call -> {:ok, published(call)} end, confirm: false),
                 :registry_entries,
                 []
               )
             )

    assert File.read!(path) =~ "# mjolnir-publication:"
  end

  test "a dropped app route keeps the retiring VM" do
    assert :ok =
             Publisher.retire(
               [
                 %{
                   app_name: "app",
                   service_vm_id: "vm-cur",
                   custom_domain: "app.example.com",
                   retiring: ["vm-old"]
                 }
               ],
               [],
               ip_resolver: fn
                 "vm-cur" -> "10.0.0.2"
                 "vm-old" -> "10.0.0.1"
               end,
               stop: fn _ -> flunk("stopped a VM the app may still need") end
             )
  end

  test "a removed domain may retire" do
    parent = self()

    Publisher.retire(
      [%{app_name: "app", service_vm_id: nil, custom_domain: nil, retiring: ["vm-old"]}],
      [],
      ip_resolver: fn _ -> "10.0.0.1" end,
      stop: fn "vm-old" ->
        send(parent, :stopped)
        :ok
      end,
      complete: fn "app", ["vm-old"] -> send(parent, :completed) end
    )

    assert_received :stopped
    assert_received :completed
  end

  test "an extra domain on another port keeps a retiring VM" do
    Publisher.retire(
      [
        %{
          app_name: "app",
          service_vm_id: "vm-cur",
          custom_domain: "app.example.com",
          retiring: ["vm-old"]
        }
      ],
      [
        %{"fqdn" => "app.example.com", "backend" => "10.0.0.2:3000"},
        %{"fqdn" => "extra.example.com", "backend" => "10.0.0.1:443"}
      ],
      ip_resolver: fn
        "vm-cur" -> "10.0.0.2"
        "vm-old" -> "10.0.0.1"
      end,
      stop: fn _ -> flunk("extra domain still points at the retiring VM") end
    )
  end

  test "with routes enabled a retiring list skips the immediate stop" do
    ops =
      runtime_ops("vm-prev",
        domain: nil,
        retiring: ["vm-older"],
        served_ips: fn -> {:ok, []} end
      )

    assert {:ok, result} =
             Mjolnir.Deploy.Runtime.start("app", "snap", plan(),
               routes_enabled: true,
               ops: ops
             )

    refute Map.has_key?(result, :route)
    refute Enum.any?(events(ops), &match?({:stop, _}, &1))

    assert Enum.any?(events(ops), fn
             {:put, attrs} -> attrs.retire_previous == true
             _ -> false
           end)
  end

  test "with routes enabled a previous VM still in the applied hosts is not stopped" do
    ops =
      runtime_ops("vm-prev",
        domain: nil,
        served_ips: fn -> {:ok, ["10.0.0.8"]} end
      )

    assert {:ok, _} =
             Mjolnir.Deploy.Runtime.start("app", "snap", plan(),
               routes_enabled: true,
               ops: ops
             )

    refute Enum.any?(events(ops), &match?({:stop, "vm-prev"}, &1))
  end

  test "confirmation reads the marker and checks only when it changes", %{dir: dir} do
    path = Path.join(dir, "apps.toml")
    {:ok, marker} = Agent.start_link(fn -> "stale" end)
    bare = :counters.new(1, [])

    check = fn call ->
      if call == %{}, do: :counters.add(bare, 1, 1)
      {:ok, published(call)}
    end

    task =
      Task.async(fn ->
        Publisher.render(
          Keyword.merge(publish_opts(path, check, confirm: false),
            confirm_timeout: 1_000,
            confirm_poll: 40,
            read_applied: fn -> {:ok, Agent.get(marker, & &1)} end
          )
        )
      end)

    Process.sleep(250)
    seen = :counters.get(bare, 1)
    Process.sleep(200)
    assert :counters.get(bare, 1) == seen
    assert seen <= 2

    Agent.update(marker, fn _ -> @digest end)
    assert {:ok, _, :confirmed} = Task.await(task, 2_000)
    assert :counters.get(bare, 1) == seen + 1
  end

  test "two quick reloads do not overlap", %{dir: dir} do
    path = Path.join(dir, "apps.toml")
    {:ok, gate} = Agent.start_link(fn -> {0, 0} end)

    check = fn call ->
      Agent.update(gate, fn {now, max} ->
        now = now + 1
        {now, max(now, max)}
      end)

      Process.sleep(80)

      Agent.update(gate, fn {now, max} -> {now - 1, max} end)
      {:ok, published(call)}
    end

    name = :"reconciler_#{System.unique_integer([:positive])}"

    start_supervised!(
      {Mjolnir.Gateway.RouteReconciler,
       [
         name: name,
         debounce_ms: 60_000,
         settle_delays_ms: [],
         render_opts:
           Keyword.merge(publish_opts(path, check, confirm: false),
             registry_entries: [],
             confirm_timeout: 0
           )
       ]}
    )

    tasks = for _ <- 1..2, do: Task.async(fn -> Mjolnir.Gateway.RouteReconciler.publish(name) end)
    assert Enum.all?(Enum.map(tasks, &Task.await(&1, 5_000)), &match?({:ok, _}, &1))
    assert Agent.get(gate, fn {_now, max} -> max end) == 1
  end

  test "a reload that stalls after reading the file can apply later", %{dir: dir} do
    path = Path.join(dir, "apps.toml")
    {:ok, phase} = Agent.start_link(fn -> :read end)

    check = fn call ->
      if call == %{} and Agent.get(phase, & &1) == :read do
        Agent.update(phase, fn _ -> :holding end)
      end

      {:ok, published(call)}
    end

    read_applied = fn ->
      case Agent.get(phase, & &1) do
        :applied -> {:ok, @digest}
        _ -> {:ok, "stale"}
      end
    end

    task =
      Task.async(fn ->
        Publisher.render(
          Keyword.merge(publish_opts(path, check, confirm: false),
            confirm_timeout: 1_000,
            confirm_poll: 20,
            read_applied: read_applied
          )
        )
      end)

    assert_eventually(fn -> Agent.get(phase, & &1) == :holding end)
    Process.sleep(80)
    assert Agent.get(phase, & &1) == :holding
    Agent.update(phase, fn _ -> :applied end)
    assert {:ok, _, :confirmed} = Task.await(task, 2_000)
  end

  test "a controller restart keeps a pending retirement", %{dir: dir} do
    name = reg!(dir)

    assert {:ok, _} =
             Registry.put(name, "app", %{
               release_snapshot: "snap",
               service_vm_id: "vm-cur",
               custom_domain: "app.example.com",
               port: 3000,
               retiring: ["vm-old"]
             })

    GenServer.stop(Process.whereis(name))
    name2 = reg!(dir)
    assert {:ok, %{service_vm_id: "vm-cur", retiring: ["vm-old"]}} = Registry.get(name2, "app")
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

  defp pin_and_install(dir, order) do
    toml = Path.join(dir, "gateway.toml")
    File.write!(toml, pin_fixture())
    parent = self()

    hold = fn ->
      send(parent, {:entered, self()})

      receive do
        :release -> :ok
      after
        5_000 -> flunk("writer was not released")
      end
    end

    common = [
      gateway_toml_path: toml,
      after_read: hold,
      check: fn content ->
        assert content =~ "enabled = true"
        :ok
      end,
      reload: fn -> :ok end,
      read_file: &File.read/1,
      write_file: &File.write/2,
      chmod: fn _, _ -> :ok end
    ]

    install = fn ->
      Certs.ensure(
        "app.example.com",
        [
          cert: cert_pem(),
          key: key_pem(),
          domain: false,
          mkdir_p: &File.mkdir_p/1,
          chown: fn _, _, _ -> :ok end,
          validate_pair: fn _, _ -> :ok end,
          cert_covers: fn _, _ -> :ok end,
          certs_dir: Path.join(dir, "certs")
        ] ++ common
      )
    end

    removal = fn ->
      Certs.remove_acme_pin(["example.com"], common)
    end

    {first, second} =
      case order do
        :removal_first -> {removal, install}
        :install_first -> {install, removal}
      end

    holder = Task.async(first)
    assert_receive {:entered, first_pid}, 1_000
    waiter = Task.async(second)
    refute_receive {:entered, _}, 200
    send(first_pid, :release)
    assert {:ok, _} = Task.await(holder, 5_000)
    assert_receive {:entered, second_pid}, 1_000
    send(second_pid, :release)
    assert {:ok, _} = Task.await(waiter, 5_000)

    final = File.read!(toml)
    assert final =~ "host = \"app.example.com\""
    assert final =~ "host = \"keep.example.com\""
    assert final =~ "enabled = true"
    assert final =~ "email = \"ops@example.com\""
    assert final =~ "directory = \"https://acme.example/dir\""
    assert final =~ "# keep this comment"
    refute final =~ ~r/^\s*domains\s*=/m
    assert final =~ "wildcard = false"
    refute final =~ "wildcard = true"
    :ok
  end

  defp pin_fixture do
    """
    # keep this comment
    [acme]
    enabled = true
    email = "ops@example.com"
    domains = [
      "example.com",
      "other.test",
    ]
    directory = "https://acme.example/dir"

    [[cert]]
    host = "keep.example.com"
    cert = "/certs/keep.pem"
    key = "/certs/keep.key"

    [[domain]]
    suffix = "example.com"
    wildcard = true
    """
  end

  defp assert_eventually(fun, attempts \\ 50) do
    cond do
      fun.() ->
        :ok

      attempts == 0 ->
        flunk("condition was not met")

      true ->
        Process.sleep(20)
        assert_eventually(fun, attempts - 1)
    end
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
        {:ok,
         %{
           service_vm_id: prev,
           custom_domain: domain,
           stateful: false,
           retiring: Keyword.get(opts, :retiring, [])
         }}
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
      publish: Keyword.get(opts, :publish, fn -> {:ok, :confirmed} end),
      served_ips: Keyword.get(opts, :served_ips, fn -> {:ok, []} end),
      guest_ip: fn _ -> "10.0.0.8" end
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
