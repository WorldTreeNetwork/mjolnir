defmodule Mjolnir.Gateway.ControllerCertsTest do
  use ExUnit.Case, async: false

  alias Mjolnir.Gateway.{Admission, Certs, Config, Publisher, Routes}
  alias Mjolnir.Deploy.Registry

  @digest String.duplicate("ab", 32)

  setup do
    Mjolnir.Test.GatewaySim.absent!()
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
               reserved_hosts: fn -> {:ok, MapSet.new()} end,
               apexes: fn -> {:ok, ["example.com"]} end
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

    quoted_key = String.replace(original, "domains = [", ~s("domains" = [))
    File.write!(toml, quoted_key)

    assert {:error, :acme_domains_remain} =
             Certs.remove_acme_pin(["example.com"], Keyword.put(opts, :check, fn _ -> :ok end))

    assert File.read!(toml) == quoted_key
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
               actor: %{user_id: "alice"},
               ops: [
                 apexes: apexes,
                 reserved_hosts: fn -> {:ok, MapSet.new()} end,
                 registry_get: fn _ -> {:ok, %{}} end,
                 registry_set_domain: fn _, _, _, _ ->
                   flunk("wrote a domain the apex list refused")
                 end,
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

  test "reload does not hold the base-file lock", %{dir: dir} do
    toml = Path.join(dir, "gateway.toml")
    File.write!(toml, pin_fixture())
    parent = self()

    opts = [
      gateway_toml_path: toml,
      chmod: fn _, _ -> :ok end,
      chown: fn _, _, _ -> :ok end,
      check: fn _ -> :ok end,
      reload: fn ->
        task =
          Task.async(fn ->
            Mjolnir.Gateway.BaseFile.transact(fn ->
              send(parent, :locked)
              :ok
            end)
          end)

        assert_receive :locked, 1_000
        assert Task.await(task) == :ok
      end
    ]

    assert {:ok, :unpinned} = Certs.remove_acme_pin(["example.com"], opts)
  end

  test "the mode is already final when the temporary name is renamed", %{dir: dir} do
    toml = Path.join(dir, "gateway.toml")
    key = Path.join(dir, "key.pem")

    assert :ok =
             Mjolnir.Gateway.BaseFile.write_prepared(toml, "listen = 1\n", fn tmp ->
               priv = Path.dirname(tmp)
               assert Bitwise.band(File.stat!(priv).mode, 0o777) == 0o700
               refute File.exists?(toml)
               :ok = File.chmod(tmp, 0o644)
               assert Bitwise.band(File.stat!(tmp).mode, 0o777) == 0o644
               :ok
             end)

    assert :ok =
             Mjolnir.Gateway.BaseFile.write_prepared(key, "secret-key\n", fn tmp ->
               refute File.exists?(key)
               # A key is created private and is never opened to others, including
               # during the moment before its final name exists.
               assert Bitwise.band(File.stat!(tmp).mode, 0o777) == 0o600
               :ok
             end)

    assert Bitwise.band(File.stat!(toml).mode, 0o777) == 0o644
    assert Bitwise.band(File.stat!(key).mode, 0o777) == 0o600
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

    assert {:ok, _, {:confirmed, _}} =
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
    assert {:ok, _, {:confirmed, _}} = Task.await(task, 2_000)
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
    assert {:ok, _, {:confirmed, _}} = Task.await(task, 2_000)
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

  # ── C13: one automatic owner is taken out of the base file [TC61] ─────────

  @p "p.example.com"
  @apex {:apex, "example.com"}

  # Shaped as the one of production: six names, in two spellings of a line, and
  # more than one apex.
  @production String.trim_trailing("""
              # The gateway of mimir. Edited by hand, with care.
              listen = "0.0.0.0:443"

              [acme]
              enabled = true
              email = "ops@example.com" # who is told
              # Without this list the gateway orders 22 names.
              domains = [
                "vm.example.net", "*.vm.example.net",  # the gateway itself
                "sites.example.net",
                # added for the proof
                "P.example.com",   # to be removed
                'call.example.net',

                "*.example.com"
              ] # six
              directory = "https://acme.example/dir"

              [[domain]]
              suffix = "vm.example.net"
              fallthrough = "none"

              [[domain]]
              # parked names
              suffix = "example.com" # the apex
              fallthrough   = "parked"
              certificates  =  "http-01"   # one per name
              wildcard = false

              [[domain]]
              suffix = "example.org"

              [[domain]]
              suffix = "example.com"
              certificates = "http-01"

              [[cert]]
              host = "keep.example.com"
              cert = "/certs/keep.pem"
              key = "/certs/keep.key"
              # the end
              """)

  # `run.(name, owner, more)` on `content`, with the calls that reached the
  # effects. The file has a mode of its own.
  defp owner_stand(dir, content) do
    toml = Path.join(dir, "gateway.toml")
    File.write!(toml, content)
    File.chmod!(toml, 0o640)
    test = self()

    fn name, owner, more ->
      opts = [
        gateway_toml_path: toml,
        check: fn candidate ->
          send(test, {:checked, candidate})
          :ok
        end,
        reload: fn -> send(test, :reloaded) end
      ]

      Certs.remove_automatic_owner(
        name,
        owner,
        opts |> Keyword.merge(more) |> Keyword.reject(&(elem(&1, 1) == nil))
      )
    end
  end

  defp changed!(dir, content, name, owner, expected) do
    run = owner_stand(dir, content)
    toml = Path.join(dir, "gateway.toml")
    before = File.stat!(toml)
    assert run.(name, owner, []) == {:ok, :removed}
    assert File.read!(toml) == expected
    after_it = File.stat!(toml)
    assert {after_it.mode, after_it.uid, after_it.gid} == {before.mode, before.uid, before.gid}
    assert_received {:checked, ^expected}
    assert_received :reloaded
    refute_received :reloaded
    assert File.ls!(dir) == ["gateway.toml"]
  end

  defp untouched!(dir, content, name, owner, result, more \\ []) do
    run = owner_stand(dir, content)
    toml = Path.join(dir, "gateway.toml")
    before = File.stat!(toml)
    assert {name, owner, run.(name, owner, more)} == {name, owner, result}
    assert File.read!(toml) == content
    # Not even written again.
    assert File.stat!(toml).inode == before.inode
    refute_received :reloaded
    assert File.ls!(dir) == ["gateway.toml"]
  end

  test "an entry leaves the pin, and every other byte stays [TC61]", %{dir: dir} do
    expected =
      String.replace(
        @production,
        ~s("P.example.com",   # to be removed\n),
        "   # to be removed\n"
      )

    assert expected != @production

    for name <- [@p, "p.example.com.", "P.Example.COM"],
        do: changed!(dir, @production, name, :pin, expected)

    # Each place in a line, and the last entry of the list without its comma.
    for {before, left} <- [
          {~s(domains = ["p.example.com", "b.c"]), ~s(domains = ["b.c"])},
          {~s(domains = ["a.c", "p.example.com", "b.c"]), ~s(domains = ["a.c", "b.c"])},
          {~s(domains = ["a.c", "p.example.com"]), ~s(domains = ["a.c"])},
          {~s(domains = ['a.c', 'p.example.com',]), ~s(domains = ['a.c', ])},
          {~s(domains = [\n  "p.example.com",\n  "b.c",\n]), ~s(domains = [\n  "b.c",\n])},
          {~s(domains = [\r\n  "p.example.com",\r\n  "b.c",\r\n]\r),
           ~s(domains = [\r\n  "b.c",\r\n]\r)},
          {~s(domains = [\n  "a.c", # "p.example.com",\n  "p.example.com"\n]),
           ~s(domains = [\n  "a.c", # "p.example.com",\n]\n) |> String.trim_trailing("\n")}
        ] do
      around = &("[other]\ndomains = [\"p.example.com\"]\n[acme]\n" <> &1 <> "\nenabled = true\n")
      changed!(dir, around.(before), @p, :pin, around.(left))
    end
  end

  test "an apex gets no issuer, and every other byte stays [TC61]", %{dir: dir} do
    # The first block of a suffix is the one that counts.
    expected =
      String.replace(
        @production,
        ~s(=  "http-01"   # one per name),
        ~s(=  "none"   # one per name)
      )

    assert expected != @production

    for suffix <- ["example.com", "Example.com."],
        do: changed!(dir, @production, @p, {:apex, suffix}, expected)

    # A block without the key gains it.
    org =
      String.replace(
        @production,
        ~s(suffix = "example.org"\n),
        ~s(suffix = "example.org"\ncertificates = "none"\n)
      )

    changed!(dir, @production, "example.org", {:apex, "example.org"}, org)

    crlf = ~s([[domain]]\r\n  suffix = "example.com"\r\nwildcard = false\r\n)

    gains =
      ~s([[domain]]\r\n  suffix = "example.com"\r\n  certificates = "none"\r\nwildcard = false\r\n)

    changed!(dir, crlf, @p, @apex, gains)
  end

  test "nothing to remove writes nothing, and a refusal neither [TC61]", %{dir: dir} do
    none = String.replace(@production, ~s("http-01"   # one), ~s("none"   # one))
    pin = &~s([acme]\ndomains = #{&1}\n[[domain]]\nsuffix = "example.com"\n)

    for {content, name, owner, result} <- [
          # A wildcard that covers a name is not its entry.
          {@production, "q.example.com", :pin, {:ok, :absent}},
          {"[acme]\nenabled = true\n", @p, :pin, {:ok, :absent}},
          {none, @p, @apex, {:ok, :absent}},
          {pin.(~s(["p.example.com"])), @p, :pin, {:error, :last_pin_entry}},
          {pin.(~s(["p.example.com", "P.example.com", "a.c"])), @p, :pin,
           {:error, :ambiguous_duplicates}},
          {pin.(~s(["p.example.com", "p.example.com"])), @p, :pin,
           {:error, :ambiguous_duplicates}},
          {pin.(~s(["p.example.com.", "a.c"])), @p, :pin, {:error, :unsupported_syntax}},
          {pin.(~s(["p.example.com", "a.c."])), @p, :pin, {:error, :unsupported_syntax}},
          {pin.(~s(["p\\u002eexample.com", "a.c"])), @p, :pin, {:error, :unsupported_syntax}},
          {pin.(~s("p.example.com")), @p, :pin, {:error, :unsupported_syntax}},
          {~s(acme.domains = ["p.example.com", "a.c"]\n), @p, :pin,
           {:error, :unsupported_syntax}},
          {~s([acme]\n"domains" = ["p.example.com", "a.c"]\n), @p, :pin,
           {:error, :unsupported_syntax}},
          {"[acme\n", @p, :pin, {:error, :unsupported_syntax}},
          # A text that looks like the line. The edit would go into the text.
          {~s([acme]\nnote = """\ndomains = ["p.example.com", "a.c"]\n"""\n) <>
             ~s(domains = ["p.example.com", "a.c"]\n), @p, :pin, {:error, :unsupported_syntax}},
          {~s([[domain]]\nsuffix = "example.com"\nnote = """\ncertificates = "http-01"\n"""\n) <>
             ~s(certificates = "http-01"\n), @p, @apex, {:error, :unsupported_syntax}},
          {@production, "*.example.com", :pin, {:error, :not_a_hostname}},
          {@production, "p.example.com..", :pin, {:error, :not_a_hostname}},
          {@production, @p, :cert, {:error, :unknown_owner}},
          {@production, @p, {:apex, "example.org"}, {:error, :unrelated_suffix}},
          {@production, "xexample.com", @apex, {:error, :unrelated_suffix}},
          {@production, "a.p.example.com", {:apex, @p}, {:error, :no_such_apex}},
          {~s([[domain]]\nsuffix = 'example.com'\n), @p, @apex, {:error, :unsupported_syntax}},
          {~s([[domain]]\nsuffix = "example.com."\n), @p, @apex, {:error, :unsupported_syntax}},
          {~s([[domain]]\nsuffix = "example.com"\n"certificates" = "http-01"\n), @p, @apex,
           {:error, :unsupported_syntax}}
        ] do
      untouched!(dir, content, name, owner, result)
    end

    # The candidate is refused, and the file cannot be examined or written.
    for owner <- [:pin, @apex],
        {seam, reason} <- [
          {[check: fn _ -> {:error, :refused} end], :refused},
          {[stat: fn _ -> {:error, :eio} end], :eio},
          {[place: fn _, _, _, _, _ -> {:error, :enospc} end], :enospc}
        ],
        do: untouched!(dir, @production, @p, owner, {:error, reason}, seam)
  end

  test "the gateway binary checks the candidate, also with the routes disabled [TC61]",
       %{dir: dir} do
    toml = Path.join(dir, "gateway.toml")
    test = self()
    Application.put_env(:mjolnir, :gateway_toml_path, "/nowhere/gateway.toml")
    on_exit(fn -> Application.delete_env(:mjolnir, :gateway_toml_path) end)

    for owner <- [:pin, @apex], accepted? <- [true, false] do
      runner = fn ["config", "check", "--json", "--config", candidate] ->
        assert Path.dirname(candidate) == dir
        assert candidate != toml
        assert File.read!(toml) == @production
        send(test, {:candidate, File.read!(candidate)})

        if accepted?,
          do: {:ok, Jason.encode!(body(["example.com"], [])), "", 0},
          else: {:ok, "", "", 1}
      end

      seam = [check: nil, routes_enabled: false, runner: runner]

      if accepted? do
        run = owner_stand(dir, @production)
        assert run.(@p, owner, seam) == {:ok, :removed}
        assert_received {:candidate, checked}
        assert checked == File.read!(toml)
        assert checked != @production
        assert_received :reloaded
      else
        untouched!(dir, @production, @p, owner, {:error, :gateway_config_unreadable}, seam)
        assert_received {:candidate, _}
      end
    end

    # And without a binary.
    seam = [check: nil, bin: "/nowhere/mjolnir-gateway"]
    untouched!(dir, @production, @p, :pin, {:error, :gateway_config_unreadable}, seam)
  end

  test "a reload that fails leaves the owner removed [TC61]", %{dir: dir} do
    # There is no `systemctl` for it to run.
    path = System.get_env("PATH")
    on_exit(fn -> System.put_env("PATH", path) end)
    run = owner_stand(dir, @production)
    System.put_env("PATH", dir)

    log =
      ExUnit.CaptureLog.capture_log(fn ->
        assert run.(@p, :pin, reload: nil) == {:ok, :removed}
      end)

    System.put_env("PATH", path)
    assert log =~ "reload command failed"
    refute File.read!(Path.join(dir, "gateway.toml")) =~ "P.example.com"
  end

  # The second writer is stopped at the lock: it has read nothing while the first
  # one is held, and reads what that one wrote.
  test "an owner goes and an install comes, in either order [TC61]", %{dir: dir} do
    # In turn, because the lock retries after a pause that grows.
    for owner <- [:pin, @apex], order <- [:install_first, :removal_first] do
      owner_and_install(Path.join(dir, "#{order}-#{is_atom(owner)}"), owner, order)
    end
  end

  defp owner_and_install(dir, owner, order) do
    File.mkdir_p!(dir)
    toml = Path.join(dir, "gateway.toml")
    File.write!(toml, @production)
    File.chmod!(toml, 0o640)
    test = self()

    seams = fn who ->
      [
        gateway_toml_path: toml,
        read_file: fn path ->
          if path == toml, do: send(test, {:read, who})
          File.read(path)
        end,
        after_read: fn ->
          send(test, {:held, who, self()})
          receive do: (:release -> :ok)
        end,
        # The mode is that of the file that the change is made to.
        stat: fn path ->
          send(test, {:stat, who})
          File.stat(path)
        end,
        check: fn _ -> :ok end,
        chown: fn _, _, _ -> :ok end,
        reload: fn -> send(test, {:reloaded, who}) end
      ]
    end

    install = fn ->
      send(test, {:entering, :install})

      Certs.ensure(
        "u.example.org",
        [
          cert: cert_pem(),
          key: key_pem(),
          domain: false,
          validate_pair: fn _, _ -> :ok end,
          cert_covers: fn _, _ -> :ok end,
          certs_dir: Path.join(dir, "certs")
        ] ++ seams.(:install)
      )
    end

    removal = fn ->
      send(test, {:entering, :removal})
      Certs.remove_automatic_owner(@p, owner, seams.(:removal))
    end

    {[one, two], {first, second}} =
      case order do
        :install_first -> {[:install, :removal], {install, removal}}
        :removal_first -> {[:removal, :install], {removal, install}}
      end

    holder = Task.async(first)
    assert_receive {:held, ^one, first_pid}, 1_000
    assert_received {:read, ^one}
    waiter = Task.async(second)
    assert_receive {:entering, ^two}
    refute_receive {:read, ^two}, 200
    refute_received {:stat, _}
    assert File.read!(toml) == @production
    send(first_pid, :release)
    assert {:ok, _} = Task.await(holder, 5_000)
    # `:global` retries after a random pause that grows to eight seconds.
    assert_receive {:read, ^two}, 20_000
    assert_receive {:held, ^two, second_pid}
    # The owner and the mode are not read before the lock is had.
    if two == :removal, do: File.chmod!(toml, 0o604)
    send(second_pid, :release)
    assert {:ok, _} = Task.await(waiter, 5_000)

    certs = Path.join([dir, "certs", "u.example.org"])

    block =
      Certs.render_cert_block(
        "u.example.org",
        Path.join(certs, "fullchain.pem"),
        Path.join(certs, "privkey.pem")
      )

    left =
      case owner do
        :pin -> String.replace(@production, ~s("P.example.com",   # to), "   # to")
        _ -> String.replace(@production, ~s("http-01"   # one), ~s("none"   # one))
      end

    refute @production =~ "u.example.org"
    assert File.read!(toml) == left <> "\n\n" <> block <> "\n"
    if two == :removal, do: assert(Bitwise.band(File.stat!(toml).mode, 0o777) == 0o604)
    for who <- [:install, :removal], do: assert_received({:reloaded, ^who})
    assert_received {:stat, :removal}
    refute_received {:stat, _}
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
      chmod: fn _, _ -> :ok end,
      chown: fn _, _, _ -> :ok end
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
    # `:global` retries after a random pause that grows to eight seconds.
    assert_receive {:entered, second_pid}, 20_000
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
      port: 3000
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

  # The generated file already lists the route, as on a running host.
  defp published(_call) do
    body(["example.com"], [
      %{
        "fqdn" => "app.example.com",
        "kind" => "route",
        "source" => "gateway.d/apps.toml",
        "backend" => "10.1.2.3:3000",
        "tcp" => %{"ip" => "10.1.2.3", "port" => 3000}
      }
    ])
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
           stateful: false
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
      apexes: fn -> {:ok, ["example.com"]} end,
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
