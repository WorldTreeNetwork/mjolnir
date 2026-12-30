defmodule Mjolnir.Gateway.NoAnswerTest do
  @moduledoc """
  What each caller does when the gateway binary gives no answer (D6 of
  `remove-elixir-gateway-parser`): there is none, it does not end in time, it
  exits non-zero, or what it prints cannot be used. The letters are the callers
  of D2.

  The binary is a script that every caller finds by the settings, so each call
  goes through the real runner. A script that fails prints what would be a good
  answer first, so a caller that does not look at the exit code gets a class and
  a check. The time limit is that of GNU `timeout`, put at a second.
  """

  use ExUnit.Case, async: false

  import ExUnit.CaptureLog
  import Plug.Conn
  import Plug.Test

  alias Mjolnir.API.{CertStore, Router}
  alias Mjolnir.Deploy.Builder.Plan
  alias Mjolnir.Deploy.{Orchestrator, Registry, Runtime}
  alias Mjolnir.Gateway.{CertRequests, Certs, Classify, Config, Publisher, Serving}
  alias Mjolnir.Test.CertSim
  alias Mjolnir.Test.GatewayCutover, as: Cutover
  alias Mjolnir.Test.GatewaySim, as: Sim
  alias Mjolnir.Test.OldCertPath

  @ways [:no_binary, :timeout, :exit_code, :unusable]
  @unreadable {:error, :gateway_config_unreadable}
  @domain "app.example.com"
  @app "oldpath-app"
  @owner Mjolnir.Deploy.Owner.encode(:binary.copy(<<5>>, 32))

  @good Jason.encode!(%{
          version: 1,
          digest: String.duplicate("ab", 32),
          apexes: [%{suffix: "example.com", fallthrough: "parked", wildcard: false}],
          names: [],
          hosts: []
        })
  # Valid but for the endpoint of its one route.
  @unusable Jason.encode!(%{
              version: 1,
              digest: String.duplicate("ab", 32),
              apexes: [%{suffix: "example.com", fallthrough: "parked", wildcard: false}],
              names: [],
              hosts: [
                %{
                  fqdn: "x.example.com",
                  kind: "route",
                  backend: "10.0.0.9:3000",
                  source: "gateway.d/x.toml",
                  tcp: nil
                }
              ]
            })

  setup do
    dir = Path.join(System.tmp_dir!(), "mj-no-answer-#{Mjolnir.VmId.generate()}")
    File.mkdir_p!(dir)
    on_exit(fn -> File.rm_rf!(dir) end)

    env!(
      gateway_routes_enabled: true,
      gateway_bin: Path.join(dir, "gateway"),
      deploy_src_dir: Path.join(dir, "deploy-src")
    )

    # The runner's own `timeout`, with a shorter time.
    File.mkdir_p!(Path.join(dir, "bin"))
    real = System.find_executable("timeout")

    script!(Path.join(dir, "bin/timeout"), """
    flag=$1 signal=$2; shift 3
    exec "#{real}" "$flag" "$signal" 1 "$@"
    """)

    path = System.fetch_env!("PATH")
    System.put_env("PATH", Path.join(dir, "bin") <> ":" <> path)
    on_exit(fn -> System.put_env("PATH", path) end)
    {:ok, dir: dir}
  end

  defp env!(settings) do
    before = for {key, _} <- settings, do: {key, Application.fetch_env(:mjolnir, key)}
    for {key, value} <- settings, do: Application.put_env(:mjolnir, key, value)

    on_exit(fn ->
      for {key, was} <- before do
        case was do
          {:ok, value} -> Application.put_env(:mjolnir, key, value)
          :error -> Application.delete_env(:mjolnir, key)
        end
      end
    end)
  end

  defp script!(path, body) do
    File.write!(path, "#!/bin/sh\n" <> body)
    File.chmod!(path, 0o755)
  end

  # The binary gives `good` answers, and from then on none.
  defp binary!(dir, way, good \\ 0) do
    File.rm(calls(dir))
    bin = Path.join(dir, "gateway")
    if way == :no_binary and good == 0, do: File.rm(bin), else: script!(bin, text(dir, way, good))
  end

  defp text(dir, way, good) do
    """
    echo "$*" >> "#{calls(dir)}"
    n=$(($(wc -l < "#{calls(dir)}")))
    #{if way == :no_binary, do: ~s([ $n -ge #{good} ] && rm "$0")}
    answer() {
      case "$2 $3" in
        "check "*) echo '#{@good}';;
        "classify --json") echo '{"version":1,"host":"'"$4"'","class":"parked","http01":true,"declared":null}';;
        *) echo local;;
      esac
    }
    if [ $n -le #{good} ]; then answer "$@"; exit 0; fi
    case #{way} in
      timeout) answer "$@"; exec sleep 60;;
      exit_code) answer "$@"; exit 1;;
      unusable) case "$2" in check) echo '#{@unusable}';; *) echo localhost;; esac;;
    esac
    """
  end

  defp calls(dir), do: Path.join(dir, "calls")

  defp asked(dir) do
    case File.read(calls(dir)) do
      {:ok, text} -> length(String.split(text, "\n", trim: true))
      _ -> 0
    end
  end

  # Nobody could be asked where there is no binary.
  defp asked!(dir, way, n),
    do: assert({way, asked(dir)} == {way, if(way == :no_binary, do: 0, else: n)})

  test "the stand: a good binary is an answer, and each way is none", %{dir: dir} do
    binary!(dir, :exit_code, 3)
    assert Classify.for_host(@domain) == {:ok, :local}
    assert {:ok, %{class: "parked"}} = Config.classify_declared(@domain)
    assert Config.apex_suffixes() == {:ok, ["example.com"]}

    for way <- @ways do
      binary!(dir, way)
      started = System.monotonic_time(:millisecond)
      assert {way, Config.check()} == {way, @unreadable}
      took = System.monotonic_time(:millisecond) - started
      if way == :timeout, do: assert(took in 900..5_000)
    end
  end

  test "a: a site alias on the old path is a 503, and nothing is ordered", %{dir: dir} do
    CertSim.take_over!()

    for way <- @ways do
      OldCertPath.isolated(fn files ->
        Process.delete(:mjolnir_gateway_classify)
        binary!(dir, way)
        before = File.read!(Path.join(files, "gateway.toml"))
        conn = OldCertPath.request(:post, "/api/certs/issue", %{fqdn: "blog.example.com"})

        assert {way, conn.status, Jason.decode!(conn.resp_body)} ==
                 {way, 503, %{"error" => "gateway_config_unreadable"}}

        assert Process.get(:old_path_calls) == []
        assert File.read!(Path.join(files, "gateway.toml")) == before
        asked!(dir, way, 1)
      end)
    end
  end

  test "b: a name for the store is a 503, and no request is written", %{dir: dir} do
    CertSim.take_over!()
    sim = CertSim.start!()
    CertSim.start_requests!(sim, [@domain])
    CertRequests.observe()

    Process.put(:mjolnir_cert_store_ops, %{
      ask: &Serving.ask(&1, &2 ++ CertSim.serving(sim)),
      sleep: fn _ -> flunk("it waited for a certificate") end
    })

    for way <- @ways do
      binary!(dir, way)

      capture_log(fn ->
        assert {^way, {:error, {:refused, 503, %{error: "gateway_config_unreadable"}}}} =
                 {way, CertStore.issue(@domain, {:site, "blog"}, "localhost")}
      end)

      assert CertRequests.list() == []
      refute File.exists?(sim.path)
      asked!(dir, way, 1)
    end
  end

  describe "c:" do
    test "setting a domain is a 503, and the registry keeps its row", %{dir: dir} do
      for way <- @ways do
        OldCertPath.isolated(fn _ ->
          binary!(dir, way)
          before = Registry.get(@app)
          conn = OldCertPath.request(:put, "/api/apps/#{@app}/domain", %{fqdn: @domain})

          assert {way, conn.status, Jason.decode!(conn.resp_body)} ==
                   {way, 503, %{"error" => "gateway_config_unreadable"}}

          assert Registry.get(@app) == before
          asked!(dir, way, 1)
        end)
      end
    end

    test "a deploy is refused at its first admission with a 503", %{dir: dir} do
      {tar, _} = source!(dir)

      for way <- @ways do
        binary!(dir, way)
        conn = deploy(tar)

        assert {way, conn.status, Jason.decode!(conn.resp_body)} ==
                 {way, 503, %{"error" => "gateway_config_unreadable"}}

        assert Registry.get("noanswer") == {:error, :not_found}
        asked!(dir, way, 1)
      end
    end

    test "a deploy that passed it is refused before the spawn", %{dir: dir} do
      # As the router does, and then the runtime with its own reads.
      for way <- @ways do
        binary!(dir, way, 1)

        assert Mjolnir.Gateway.Admission.for_deploy("noanswer", @domain, routes_enabled: true) ==
                 :ok

        result =
          Runtime.start("noanswer", "snap", %{start_command: "true", port: 3000},
            custom_domain: @domain,
            ops: %{spawn: fn _ -> flunk("a VM was spawned") end}
          )

        assert {way, result} == {way, @unreadable}
        assert Registry.get("noanswer") == {:error, :not_found}
        asked_again!(dir, way, 1)
      end
    end

    # Every layer of the build is in the cache, so the whole deploy runs here up
    # to the admission of the runtime.
    test "a stream that is open ends with ok: false at stage run", %{dir: dir} do
      {tar, src} = source!(dir)
      cached!(dir, src)

      for way <- @ways do
        binary!(dir, way, 1)
        vms = Mjolnir.VM.list()
        log = capture_log(fn -> send(self(), {:conn, deploy(tar)}) end)
        assert_received {:conn, conn}
        assert conn.status == 200
        lines = conn.resp_body |> String.split("\n", trim: true) |> Enum.map(&Jason.decode!/1)
        assert Enum.any?(lines, &(&1["line"] == "booting service VM"))

        assert {way, List.last(lines)} ==
                 {way,
                  %{"ok" => false, "stage" => "run", "error" => ":gateway_config_unreadable"}}

        assert log =~ "failed at run"
        assert Mjolnir.VM.list() == vms
        assert Registry.get("noanswer") == {:error, :not_found}
        asked_again!(dir, way, 1)
      end
    end
  end

  # After the good answers one more question, which a missing binary cannot take.
  defp asked_again!(dir, way, good),
    do: assert({way, asked(dir)} == {way, if(way == :no_binary, do: good, else: good + 1)})

  defp source!(dir) do
    src = Path.join(dir, "src/noanswer")
    File.mkdir_p!(src)

    File.write!(
      Path.join(src, "package.json"),
      ~s({"name":"noanswer","scripts":{"start":"node server.js"}})
    )

    File.write!(Path.join(src, "package-lock.json"), "{}")
    File.write!(Path.join(src, "svelte.config.js"), "")
    tar = Path.join(dir, "src.tgz")
    :ok = :erl_tar.create(to_charlist(tar), [{~c"noanswer", to_charlist(src)}], [:compressed])
    {File.read!(tar), src}
  end

  defp deploy(tar) do
    conn(:post, "/api/deploy", tar)
    |> Map.put(:remote_ip, {127, 0, 0, 1})
    |> put_req_header("x-app-name", "noanswer")
    |> put_req_header("x-owner-id", @owner)
    |> put_req_header("x-domain", @domain)
    |> Router.call(Router.init([]))
  end

  defp cached!(dir, src) do
    env!(btrfs_root: Path.join(dir, "btrfs"))
    snapshots = Path.join(dir, "btrfs/@snapshots")
    File.mkdir_p!(snapshots)
    test = self()

    build = fn base, steps, _ ->
      send(test, {:steps, base, steps})
      {:error, :only_the_steps}
    end

    capture_log(fn -> Orchestrator.deploy("noanswer", src, ops: %{build: build}) end)
    assert_received {:steps, base, steps}

    for step <- Plan.compute(base, steps, %{}).steps_to_run do
      name = "deploy-" <> step.cache_key
      File.mkdir_p!(Path.join(snapshots, name))
      File.write!(Path.join(snapshots, name <> ".json"), Jason.encode!(%{name: name}))
    end
  end

  # ── The publication ────────────────────────────────────────────────────────

  # The binary is asked in place of the `n`th checks that `fails?` names.
  defp failing(sim, fails?, more \\ fn -> :ok end) do
    Sim.hook(sim, :check, fn {call, n, result} ->
      if fails?.(n) do
        more.()
        Config.check(Map.to_list(call))
      else
        result
      end
    end)
  end

  defp publish(ctx, more \\ []) do
    log =
      capture_log(fn ->
        result =
          Publisher.render(
            Keyword.merge(
              Sim.opts(ctx.sim) ++
                [
                  registry: ctx.registry,
                  running_vm_ids: [ctx.a, ctx.b],
                  extra_domains: [],
                  ip_resolver: &if(&1 == ctx.b, do: "10.0.0.2", else: "10.0.0.1")
                ],
              more
            )
          )

        send(self(), {:published, result})
      end)

    assert_received {:published, result}
    {result, log}
  end

  for {caller, nth} <- [{"d: the check before the routes are built", 1}, {"e: the candidate", 2}] do
    test "#{caller} refuses the publication before the file is replaced", %{dir: dir} do
      ctx = Cutover.start!() |> Cutover.on_a!()
      Cutover.seed!(ctx, "app", ctx.b, @domain)
      before = File.read!(ctx.sim.path)

      for way <- @ways do
        Sim.clear(ctx.sim)
        binary!(dir, way)
        failing(ctx.sim, &(&1 == unquote(nth)))
        assert {^way, {@unreadable, log}} = {way, publish(ctx)}
        assert log =~ "publication refused"
        assert File.read!(ctx.sim.path) == before
        assert File.ls!(Path.dirname(ctx.sim.path)) == ["apps.toml"]
        assert Sim.count(ctx.sim, :reload) == 0
        asked!(dir, way, 1)
      end
    end
  end

  # Another load of other files: the generation of the same instance goes up, and
  # the marker changes.
  defp another_load(ctx) do
    n = System.unique_integer([:positive])
    Sim.save!(ctx.sim, "gateway.d/hand.toml", Sim.route("h#{n}.example.com", "10.0.0.9:80"))
    Sim.signal(ctx.sim)
  end

  # Time for a round that ends by the time limit, and for a few of the others.
  defp budget(:timeout), do: 2_500
  defp budget(_), do: 800

  # On either path a round that sees the same again asks for no new check.
  for path <- [:socket, :inference] do
    describe "f, by #{path}:" do
      setup do
        ctx = Cutover.start!()
        Cutover.seed!(ctx, "app", ctx.b, @domain)
        if unquote(path) == :inference, do: Sim.set(ctx.sim, socket: :absent)
        %{ctx: ctx}
      end

      test "no fresh check until the deadline is unconfirmed", %{ctx: ctx, dir: dir} do
        for way <- @ways do
          File.rm(ctx.sim.path)
          Sim.clear(ctx.sim)
          binary!(dir, way)
          failing(ctx.sim, &(&1 > 2), fn -> another_load(ctx) end)
          {result, _log} = publish(ctx, budget: budget(way))
          assert {^way, {:ok, [_], :pending}} = {way, result}
          # The file is the new one, and it stays.
          assert File.read!(ctx.sim.path) =~ "10.0.0.2:3000"
          assert Sim.count(ctx.sim, :reload) == 1
          assert Sim.count(ctx.sim, :check) > 3
        end
      end

      test "one round without an answer, and the next confirms", %{ctx: ctx, dir: dir} do
        for way <- @ways do
          File.rm(ctx.sim.path)
          Sim.clear(ctx.sim)
          binary!(dir, way)
          before = Sim.head(ctx.sim)
          failing(ctx.sim, &(&1 == 3), fn -> another_load(ctx) end)
          {result, _log} = publish(ctx, budget: 10_000)
          assert Sim.count(ctx.sim, :check) == 4
          asked!(dir, way, 1)

          case unquote(path) do
            :socket ->
              assert {^way, {:ok, [_], {:confirmed, _, {:socket, instance, generation, _}}}} =
                       {way, result}

              assert instance == before.instance
              # Its own reload, and the other load.
              assert generation == before.generation + 2

            :inference ->
              assert {^way, {:ok, [_], {:confirmed, _}}} = {way, result}
          end
        end
      end
    end
  end

  test "f: an unchanged pass without an answer goes on to the write", %{dir: dir} do
    ctx = Cutover.start!()
    Cutover.seed!(ctx, "app", ctx.b, @domain)
    assert {{:ok, _, {:confirmed, _, {:socket, _, _, _}}}, _} = publish(ctx)
    Sim.clear(ctx.sim)
    assert {{:ok, _, {:confirmed, _, {:unchanged, _, _, _}}}, _} = publish(ctx)

    for way <- @ways do
      Sim.clear(ctx.sim)
      binary!(dir, way)
      failing(ctx.sim, &(&1 == 2))

      assert {^way, {{:ok, _, {:confirmed, _, {:socket, _, _, _}}}, _}} =
               {way, publish(ctx, budget: 10_000)}

      assert Sim.count(ctx.sim, :reload) == 1
      asked!(dir, way, 1)
    end
  end

  # One deploy for each way, because a deploy may stop the VM.
  for way <- @ways, path <- [:socket, :inference] do
    test "g: the previous VM is kept, #{way}, by #{path}", %{dir: dir} do
      ctx = Cutover.start!() |> Cutover.on_a!()
      if unquote(path) == :inference, do: Sim.set(ctx.sim, socket: :absent)
      binary!(dir, unquote(way))
      failing(ctx.sim, &(&1 > 2))

      capture_log(fn ->
        send(self(), {:run, Cutover.redeploy(ctx, render: [budget: budget(unquote(way))])})
      end)

      assert_received {:run, run}
      assert run.a == :kept
      assert {:ok, %{route: "pending"}} = run.result
      assert Sim.count(ctx.sim, :check) == 3
    end
  end

  test "i: the base file is not replaced", %{dir: dir} do
    base = Path.join(dir, "gateway.toml")

    text = """
    [acme]
    domains = ["#{@domain}", "b.example.com"]

    [[domain]]
    suffix = "example.com"
    wildcard = true
    """

    File.write!(base, text)
    Process.put(:mjolnir_gateway_toml_path, base)

    opts = [
      gateway_toml_path: base,
      reload: fn -> flunk("the gateway was reloaded") end,
      chmod: fn _, _ -> :ok end
    ]

    for way <- @ways,
        edit <- [
          &Certs.remove_acme_pin(["example.com"], &1),
          &Certs.remove_automatic_owner(@domain, :pin, &1)
        ] do
      binary!(dir, way)
      assert {way, edit.(opts)} == {way, @unreadable}
      assert File.read!(base) == text
      assert Enum.filter(File.ls!(dir), &(&1 =~ "gateway.toml")) == ["gateway.toml"]
      asked!(dir, way, 1)
    end
  end
end
