defmodule Mjolnir.Gateway.UnchangedTest do
  @moduledoc """
  D10. One test per condition, plus the positive control.

  Each negative case holds every other condition. Removing that one condition
  from `try_unchanged` makes the pass skip the write, and the assertion fails.
  """

  use ExUnit.Case, async: false

  alias Mjolnir.Gateway.Publisher
  alias Mjolnir.Gateway.Routes

  @peer 4242
  @instance String.duplicate("ab", 16)
  @digest String.duplicate("cd", 32)
  @other String.duplicate("ef", 32)
  @domain "app.worldtree.network"
  @vm "vm-b"

  setup do
    dir = Path.join(System.tmp_dir!(), "unchanged-#{System.unique_integer([:positive])}")
    File.mkdir_p!(dir)
    on_exit(fn -> File.rm_rf(dir) end)
    path = Path.join(dir, "apps.toml")
    events = Agent.start_link(fn -> [] end) |> elem(1)
    %{path: path, events: events}
  end

  test "positive control: nothing is written and the body is the check after the snapshot", %{
    path: path,
    events: events
  } do
    write_r!(path)

    assert {:ok, _, {:confirmed, body, {:unchanged, @instance, 4, @digest}}} =
             publish(path, events, answer())

    assert body["mark"] == "later"
    assert body["digest"] == @digest
    assert tagged(events, :reload) == []
    assert order(events) == [:check, :ask, :file, :check]
  end

  test "condition 1: no answer is not unchanged", %{path: path, events: events} do
    write_r!(path)

    result =
      publish(path, events, fn
        :lstat -> :socket
        {:request, _} -> {:unavailable, "connect"}
      end)

    refute unchanged?(result)
    assert tagged(events, :reload) != []
  end

  test "condition 2: a reload still in flight is not unchanged", %{path: path, events: events} do
    # started 5, finished 4: valid (finished is started - 1) and not at rest.
    # rejected stays null and generation equals finished, so only condition 2 fails.
    write_r!(path)
    frame = answer(reload: %{"started" => 5, "finished" => 4, "rejected" => nil}, generation: 4)

    refute unchanged?(publish(path, events, frame))
    assert tagged(events, :file) == []
  end

  test "condition 3: a refused reload is not unchanged", %{path: path, events: events} do
    write_r!(path)

    frame =
      answer(
        reload: %{
          "started" => 5,
          "finished" => 5,
          "rejected" => %{"attempt" => 5, "kind" => "io"}
        },
        generation: 4
      )

    refute unchanged?(publish(path, events, frame))
  end

  test "condition 4: a generated file that is not R is not unchanged", %{
    path: path,
    events: events
  } do
    File.write!(path, String.replace(render_r(), "10.0.0.2:3000", "10.0.0.9:3000"))

    refute unchanged?(publish(path, events, answer()))
    # The file was read after the snapshot, and condition 7 was not paid for:
    # no bare check sits between that read and the reload.
    assert order(events) |> Enum.take(3) == [:check, :ask, :file]
    refute bare_check_before_reload?(events)
  end

  test "condition 5: generated declarations that are not R are not unchanged", %{
    path: path,
    events: events
  } do
    write_r!(path)
    extra = host("other.worldtree.network", "10.0.0.2", 3000, true)
    refute unchanged?(publish(path, events, answer(hosts: [ours(), extra])))
  end

  test "condition 6: a route that is not served alone is not unchanged", %{
    path: path,
    events: events
  } do
    write_r!(path)

    dropin =
      ours()
      |> Map.put("source", "gateway.d/hand.toml")
      |> Map.put("serving", false)
      |> put_in(["tcp", "ip"], "10.0.0.1")
      |> Map.put("backend", "10.0.0.1:3000")

    # The generated declaration still equals R. The second declaration of the
    # name, from another file, means it is not served alone.
    refute unchanged?(publish(path, events, answer(hosts: [ours(), dropin])))
  end

  test "condition 7: the later check, not the check that built R, is the body", %{
    path: path,
    events: events
  } do
    write_r!(path)

    # C0's digest equals the gateway. The check after the snapshot does not.
    # Comparing C0 would skip the write; this must not.
    refute unchanged?(
             publish(path, events, answer(), first_digest: @digest, later_digest: @other)
           )

    # And the other way round it is unchanged, whatever the first check said.
    write_r!(path)

    assert {:ok, _, {:confirmed, body, {:unchanged, _, _, _}}} =
             publish(path, events, answer(), later_digest: @digest)

    assert body["mark"] == "later"
    refute body["mark"] == "c0"
  end

  defp publish(path, events, frame_or_fun, extra \\ []) do
    serving =
      if is_function(frame_or_fun, 1) do
        fn
          :lstat ->
            :socket

          {:request, _} = call ->
            Agent.update(events, &[{:ask, call} | &1])
            frame_or_fun.(call)
        end
      else
        fn
          :lstat ->
            :socket

          {:request, _} ->
            Agent.update(events, &[{:ask, :request} | &1])
            {:ok, Jason.encode!(frame_or_fun) <> "\n", @peer}
        end
      end

    later = Keyword.get(extra, :later_digest, @digest)
    checks = :counters.new(1, [])

    Publisher.render(
      [
        path: path,
        running_vm_ids: [@vm],
        registry_entries: [entry()],
        ip_resolver: fn _ -> "10.0.0.2" end,
        unit_pids: fn -> {:ok, [@peer]} end,
        serving: serving,
        read_generated: fn file ->
          Agent.update(events, &[{:file, file} | &1])
          File.read(file)
        end,
        read_applied: fn -> flunk("marker read on a pass that was testing unchanged") end,
        reload: fn ->
          Agent.update(events, &[{:reload, :reload} | &1])
          :ok
        end,
        check: fn call ->
          Agent.update(events, &[{:check, call} | &1])
          n = :counters.get(checks, 1)
          :counters.add(checks, 1, 1)

          body =
            if n == 0 do
              check_body("c0", Keyword.get(extra, :first_digest, @other))
            else
              check_body("later", later)
            end

          {:ok, body}
        end,
        budget: 250,
        confirm_timeout: 40
      ] ++ extra
    )
  end

  defp unchanged?({:ok, _, {:confirmed, _, {:unchanged, _, _, _}}}), do: true
  defp unchanged?({:ok, _, {:confirmed, _, _, {:unchanged, _, _, _}}}), do: true
  defp unchanged?(_), do: false

  defp order(events) do
    events
    |> Agent.get(&Enum.reverse/1)
    |> Enum.map(&elem(&1, 0))
    |> Enum.reject(&(&1 == :reload))
  end

  defp bare_check_before_reload?(events) do
    events
    |> Agent.get(&Enum.reverse/1)
    |> Enum.drop_while(&(elem(&1, 0) != :file))
    |> Enum.take_while(&(elem(&1, 0) != :reload))
    |> Enum.any?(fn
      {:check, call} -> call == %{}
      _ -> false
    end)
  end

  defp tagged(events, tag) do
    events
    |> Agent.get(&Enum.reverse/1)
    |> Enum.filter(&(elem(&1, 0) == tag))
  end

  defp write_r!(path), do: File.write!(path, render_r())

  defp render_r! do
    routes =
      Routes.build_routes(
        [entry()],
        [],
        [@vm],
        ["worldtree.network"],
        fn _ -> "10.0.0.2" end
      )

    Routes.render_toml(routes, "99")
  end

  defp render_r, do: render_r!()

  defp entry do
    %{
      app_name: "app",
      custom_domain: @domain,
      port: 3000,
      service_vm_id: @vm
    }
  end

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
      "instance" => @instance,
      "reload" =>
        Keyword.get(opts, :reload, %{"started" => 4, "finished" => 4, "rejected" => nil}),
      "applied" => %{
        "generation" => Keyword.get(opts, :generation, 4),
        "digest" => @digest,
        "apexes" => [%{"suffix" => "worldtree.network", "fallthrough" => "none"}],
        "hosts" => Keyword.get(opts, :hosts, [ours()])
      }
    }
  end

  defp check_body(mark, digest) do
    %{
      "version" => 1,
      "digest" => digest,
      "mark" => mark,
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
end
