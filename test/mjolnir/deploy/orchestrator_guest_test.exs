defmodule Mjolnir.Deploy.OrchestratorGuestTest do
  use ExUnit.Case, async: true

  alias Mjolnir.Deploy.{Guest, Orchestrator}
  alias Mjolnir.Test.DeployGuestFixture, as: Fixture

  @plan %{
    runtime: "bun@1.4.5",
    package_manager: nil,
    steps: ["mise install", "bun install --frozen-lockfile", "bun build src/server.ts"],
    start_command: "bun dist/server.js",
    port: 3000,
    base_image: nil,
    build: nil,
    guest: %{base: "bun-microkernel", files: ["public/**"]},
    memory_mb: nil
  }

  @image %{
    path: "/images/d1.ext4",
    digest: "d1",
    size: 113_246_208,
    entry: "dist/server.js",
    files: ["dist/server.js", "public/hello.txt", "public/index.html"],
    reused: false
  }

  setup do
    root = Fixture.build!()
    Fixture.use_root(root)
    {:ok, agent} = start_supervised({Agent, fn -> [] end})
    dir = Path.join(System.tmp_dir!(), "mj-orch-guest-#{System.unique_integer([:positive])}")
    File.mkdir_p!(dir)

    on_exit(fn ->
      File.rm_rf!(root)
      File.rm_rf!(dir)
    end)

    {:ok, agent: agent, dir: dir}
  end

  defp ops(agent, opts) do
    plan = Keyword.get(opts, :plan, @plan)
    build_result = Keyword.get(opts, :build_result)
    run_result = Keyword.get(opts, :run_result)
    record = fn ev -> Agent.update(agent, &[ev | &1]) end

    %{
      detect: fn _ -> {:ok, plan} end,
      hash_file: fn _ -> {:ok, "lock"} end,
      hash_tree: fn _, _ -> {:ok, "tree"} end,
      build: fn base, steps, o ->
        record.({:build, base, steps, o})

        build_result ||
          {:ok,
           %{
             release_snapshot: "deploy-rel",
             release_layer_id: "rel",
             cache_hits: 0,
             cache_misses: 3,
             built: [],
             image: @image
           }}
      end,
      run: fn app, snap, plan, o ->
        record.({:run, app, snap, plan, o})

        run_result ||
          {:ok,
           %{
             service_vm_id: "svc",
             url: "http://10.1.2.3:3000",
             app_name: app,
             ready_ms: 187
           }}
      end,
      read_secrets: fn app ->
        record.({:read_secrets, app})
        {:ok, %{"APP_SECRET" => "s3cret"}}
      end,
      resolve_guest: fn plan -> Guest.resolve(plan, catalog: Fixture.Catalog) end
    }
  end

  defp deploy(agent, dir, opts \\ []) do
    {:ok, lines} = Agent.start_link(fn -> [] end)
    progress = fn stage, line -> Agent.update(lines, &[{stage, line} | &1]) end
    {ops_opts, deploy_opts} = Keyword.split(opts, [:plan, :build_result, :run_result])

    result =
      Orchestrator.deploy(
        "Deploy-Hello",
        dir,
        [ops: ops(agent, ops_opts), on_progress: progress, deployer: "owner-1"] ++ deploy_opts
      )

    {result, lines |> Agent.get(& &1) |> Enum.reverse()}
  end

  defp events(agent), do: agent |> Agent.get(& &1) |> Enum.reverse()
  defp built?(agent), do: Enum.any?(events(agent), &match?({:build, _, _, _}, &1))
  defp ran?(agent), do: Enum.any?(events(agent), &match?({:run, _, _, _, _}, &1))

  test "prints the guest, image and readiness lines in order", %{agent: agent, dir: dir} do
    assert {{:ok, result}, lines} = deploy(agent, dir)

    texts = Enum.map(lines, &elem(&1, 1))

    guest_at =
      Enum.find_index(texts, &(&1 == "guest: bun-microkernel → bun-microkernel-1.4.5-20261207"))

    image_at =
      Enum.find_index(texts, &(&1 == "image: 108.0 MB (entry dist/server.js, 2 extra files)"))

    ready_at = Enum.find_index(texts, &(&1 == "service VM ready in 187 ms"))
    build_at = Enum.find_index(texts, &String.ends_with?(&1, "building"))

    assert guest_at < build_at
    assert build_at < image_at
    assert image_at < ready_at
    assert List.last(lines) == {"done", "http://10.1.2.3:3000"}

    assert result.guest_kind == "bun-microkernel"
    assert result.guest_pin == "bun-microkernel-1.4.5-20261207"
  end

  test "the builder gets the pin, entry and files", %{agent: agent, dir: dir} do
    assert {{:ok, _}, _} = deploy(agent, dir)

    [{:build, "deploy-node-bun", _steps, o}] =
      Enum.filter(events(agent), &match?({:build, _, _, _}, &1))

    assert %{
             pin: %{pin: "bun-microkernel-1.4.5-20261207"},
             entry: "dist/server.js",
             files: ["public/**"]
           } =
             o[:guest]
  end

  test "the run gets the image, the pin, 128 MB and no LUKS secrets", %{agent: agent, dir: dir} do
    assert {{:ok, _}, _} = deploy(agent, dir)

    [{:run, "Deploy-Hello", "deploy-rel", _plan, o}] =
      Enum.filter(events(agent), &match?({:run, _, _, _, _}, &1))

    assert o[:guest].image == @image
    assert o[:guest].pin.pin == "bun-microkernel-1.4.5-20261207"
    assert o[:guest].entry == "dist/server.js"
    assert o[:guest].app_slug == "deploy-hello"
    assert o[:spawn_opts] == %{memory_mb: 128, owner_id: "owner-1"}
    refute Enum.any?(events(agent), &match?({:read_secrets, _}, &1))
  end

  test "memory: the request wins, then the manifest, floor 64", %{agent: agent, dir: dir} do
    assert {{:ok, _}, _} = deploy(agent, dir, memory_mb: 512)
    assert run_memory(agent) == 512

    {:ok, agent2} = Agent.start_link(fn -> [] end)
    assert {{:ok, _}, _} = deploy(agent2, dir, plan: %{@plan | memory_mb: 96})
    assert run_memory(agent2) == 96

    {:ok, agent3} = Agent.start_link(fn -> [] end)

    assert {{:error, %{stage: "guest", reason: {:memory_below_floor, 32}}}, _} =
             deploy(agent3, dir, plan: %{@plan | memory_mb: 32})

    refute built?(agent3)
  end

  defp run_memory(agent) do
    [{:run, _, _, _, o}] = Enum.filter(events(agent), &match?({:run, _, _, _, _}, &1))
    o[:spawn_opts].memory_mb
  end

  describe "refusals happen before any build VM starts" do
    for {name, overrides, fragment} <- [
          {"base not in catalog", [guest: %{base: "bun-microkernel-x", files: []}],
           ~s(base "bun-microkernel-x" is not in this host's catalog)},
          {"command not bun", [start_command: "node dist/server.js"], "node dist/server.js"},
          {"version unavailable", [runtime: "bun@1.3.0"], "1.4.5, 1.5.0"},
          {"pin mismatch",
           [runtime: "bun@1.5.0", guest: %{base: "bun-microkernel-1.4.5-20261205", files: []}],
           "Bun 1.5.0 but the named pin runs Bun 1.4.5"},
          {"bun@latest", [runtime: "bun@latest"], "bun@latest"},
          {"absolute file", [guest: %{base: "bun-microkernel", files: ["/etc/*"]}], "/etc/*"}
        ] do
      test name, %{agent: agent, dir: dir} do
        plan = Map.merge(@plan, Map.new(unquote(Macro.escape(overrides))))
        assert {{:error, %{stage: "guest"}}, lines} = deploy(agent, dir, plan: plan)

        assert Enum.any?(lines, fn
                 {"guest", l} -> l =~ unquote(fragment)
                 _ -> false
               end)

        refute built?(agent)
        refute ran?(agent)
      end
    end
  end

  test "an entry the build did not create fails naming it; nothing runs", %{
    agent: agent,
    dir: dir
  } do
    assert {{:error,
             %{stage: "build", reason: {:pack_failed, {:entry_missing, "dist/server.js"}}}},
            lines} =
             deploy(agent, dir,
               build_result: {:error, {:pack_failed, {:entry_missing, "dist/server.js"}}}
             )

    assert Enum.any?(
             lines,
             &match?({"build", "error: entry dist/server.js was not built" <> _}, &1)
           )

    refute ran?(agent)
  end

  test "a guest that is not ready fails with its serial tail and no cutover", %{
    agent: agent,
    dir: dir
  } do
    reason =
      {:spawn_failed,
       {:not_ready, :guest_exit,
        %{
          vm_id: "v",
          exit_code: 1,
          serial_tail: "booting\nerror: boom\nbun-microkernel: exit 1\n"
        }}}

    assert {{:error, %{stage: "run"}}, lines} = deploy(agent, dir, run_result: {:error, reason})

    run_lines = for {"run", l} <- lines, do: l
    assert "serial: bun-microkernel: exit 1" in run_lines
    assert "cause: bun-microkernel: exit 1" in run_lines
    assert Enum.any?(run_lines, &(&1 =~ "previous release keeps serving"))
    refute Enum.any?(lines, &match?({"done", _}, &1))
  end

  test "a manifest without [guest] deploys as today", %{agent: agent, dir: dir} do
    plan = %{@plan | guest: nil, start_command: "node build/index.js"}
    assert {{:ok, _}, lines} = deploy(agent, dir, plan: plan)
    refute Enum.any?(lines, &match?({"guest", _}, &1))

    [{:build, _, _, bo}] = Enum.filter(events(agent), &match?({:build, _, _, _}, &1))
    refute Keyword.has_key?(bo, :guest)

    [{:run, _, _, _, o}] = Enum.filter(events(agent), &match?({:run, _, _, _, _}, &1))
    refute Keyword.has_key?(o, :guest)
    assert o[:spawn_opts].memory_mb == 256
    assert o[:spawn_opts].secrets_mode == :managed
  end

  test "format_size" do
    assert Orchestrator.format_size(512) == "512 B"
    assert Orchestrator.format_size(2048) == "2.0 KB"
    assert Orchestrator.format_size(113_246_208) == "108.0 MB"
  end
end
