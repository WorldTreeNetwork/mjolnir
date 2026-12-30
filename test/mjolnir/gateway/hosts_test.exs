defmodule Mjolnir.Gateway.HostsTest do
  @moduledoc "Rows from a check body, and what is asked of them (D4)."

  use ExUnit.Case, async: true

  alias Mjolnir.Gateway.Config
  alias Mjolnir.Gateway.Hosts
  alias Mjolnir.Gateway.Serving
  alias Mjolnir.Test.GatewaySim, as: Sim

  @bad {:error, :gateway_config_unreadable}
  @tcp %{"ip" => "10.0.0.2", "port" => 3000}
  @target {"app.example.com", "10.0.0.2", 3000}

  defp route(fields) do
    Map.merge(
      %{
        "fqdn" => "app.example.com",
        "kind" => "route",
        "source" => "gateway.d/apps.toml",
        "backend" => "10.0.0.2:3000"
      },
      fields
    )
  end

  defp alias_row(fields \\ %{}),
    do:
      route(Map.merge(%{"fqdn" => "a.example.com", "kind" => "alias", "backend" => "n"}, fields))

  defp body(hosts) do
    %{
      "version" => 1,
      "digest" => String.duplicate("ab", 32),
      "apexes" => [%{"suffix" => "example.com"}],
      "hosts" => hosts
    }
  end

  # What `Config.check/1` makes of the bytes the binary would print.
  defp decoded(body) do
    runner = fn _ -> {:ok, Jason.encode!(body), "", 0} end
    Config.check(routes_enabled: true, runner: runner)
  end

  # The decoder and the rows are two judges, and each is asked by itself.
  defp refused!(body) do
    assert decoded(body) == @bad, "decoder: " <> inspect(body)
    assert Hosts.from_check(body) == @bad, "rows: " <> inspect(body)
  end

  # The table of a body that both take, which the decoder hands on as it was.
  defp taken!(hosts) do
    body = body(hosts)
    assert decoded(body) == {:ok, body}
    assert {:ok, _} = taken = Hosts.from_check(body)
    taken
  end

  defp endpoints(hosts) do
    {:ok, table} = taken!(hosts)
    Enum.map(table.list, & &1.endpoint)
  end

  describe "a check body" do
    test "typed, untyped and an alias in each" do
      assert endpoints([
               route(%{"tcp" => @tcp}),
               route(%{"tcp" => %{"ip" => "::ffff:10.0.0.2", "port" => 0}}),
               route(%{"tcp" => %{"ip" => "fe80::1", "port" => 80, "scope" => 0xFFFFFFFF}}),
               route(%{"unix" => "/run/x.sock"}),
               alias_row()
             ]) == [
               {:tcp, {10, 0, 0, 2}, 3000, :none},
               {:tcp, {10, 0, 0, 2}, 0, :none},
               {:tcp, {0xFE80, 0, 0, 0, 0, 0, 0, 1}, 80, 0xFFFFFFFF},
               :unix,
               :alias
             ]

      assert endpoints([route(%{}), alias_row()]) == [{:untyped, "10.0.0.2:3000"}, :alias]
      assert endpoints([alias_row()]) == [:alias]
      assert endpoints([]) == []
    end

    test "is unusable when a host is not what D3 allows" do
      tcp = fn fields -> route(%{"tcp" => Map.merge(@tcp, fields)}) end

      unusable = [
        route(%{"tcp" => @tcp, "unix" => "/x"}),
        alias_row(%{"tcp" => @tcp}),
        alias_row(%{"unix" => "/x"}),
        alias_row(%{"tcp" => nil}),
        tcp.(%{"port" => -1}),
        tcp.(%{"port" => 65_536}),
        tcp.(%{"port" => "80"}),
        tcp.(%{"port" => 80.0}),
        tcp.(%{"scope" => 0}),
        tcp.(%{"scope" => 0x100000000}),
        tcp.(%{"scope" => nil}),
        tcp.(%{"ip" => "10.2"}),
        tcp.(%{"ip" => "fe80::1%1"}),
        tcp.(%{"ip" => "host"}),
        tcp.(%{"ip" => nil}),
        route(%{"tcp" => %{"ip" => "10.0.0.2"}}),
        route(%{"tcp" => %{"port" => 80}}),
        route(%{"tcp" => nil}),
        route(%{"tcp" => "10.0.0.2:3000"}),
        route(%{"unix" => nil}),
        route(%{"unix" => "run/x.sock"}),
        route(%{"unix" => ""}),
        route(%{"unix" => 7}),
        Map.delete(route(%{"tcp" => @tcp}), "source"),
        "not an object"
        | for(
            key <- ~w(fqdn kind source backend),
            bad <- ["", nil, 1],
            do: route(%{"tcp" => @tcp, key => bad})
          )
      ]

      for host <- unusable do
        refused!(body([host]))
        # A good neighbour does not save it.
        refused!(body([route(%{"tcp" => @tcp}), host]))
      end
    end

    test "is unusable when its routes are part typed and part untyped" do
      typed = [route(%{"tcp" => @tcp}), route(%{"unix" => "/x"})]

      for host <- typed do
        refused!(body([host, route(%{})]))
        refused!(body([route(%{}), host, alias_row()]))
      end
    end

    test "is unusable without a list of hosts" do
      refused!(Map.delete(body([]), "hosts"))
      for hosts <- [nil, %{}, "", 0, false], do: refused!(body(hosts))
      for other <- [[], nil, "body", 7, [body([])]], do: refused!(other)
    end
  end

  test "an answer of the socket with a route that has no endpoint is unusable" do
    line = fn host ->
      Jason.encode!(%{
        "v" => 1,
        "instance" => String.duplicate("ab", 16),
        "reload" => %{"started" => 1, "finished" => 1, "rejected" => nil},
        "applied" => %{
          "generation" => 1,
          "digest" => String.duplicate("cd", 32),
          "apexes" => [%{"suffix" => "example.com", "fallthrough" => "none"}],
          "hosts" => [Map.put(host, "serving", true)]
        }
      }) <> "\n"
    end

    ask = fn host ->
      Serving.ask([served_alone: @target],
        serving: fn
          :lstat -> :socket
          {:request, _} -> {:ok, line.(host), 7}
        end,
        unit_pids: fn -> {:ok, [7]} end
      )
    end

    assert {:ok, %{answers: %{served_alone: true}}} = ask.(route(%{"tcp" => @tcp}))
    assert ask.(route(%{})) == {:unavailable, "endpoint"}
  end

  describe "the untyped rule" do
    test "byte equality and nothing else, and it may be anywhere" do
      {:ok, table} = taken!([route(%{})])
      assert Hosts.served_alone?(table, @target)
      assert Hosts.declared_in?(table, "gateway.d/apps.toml", @target)
      refute Hosts.declared_in?(table, "gateway.toml", @target)
      assert Hosts.points_to?(table, "10.9.9.9")
      assert Hosts.untyped?(table)

      for backend <- ["[::ffff:10.0.0.2]:3000", "10.0.0.2:03000", " 10.0.0.2:3000"] do
        {:ok, table} = taken!([route(%{"backend" => backend})])
        refute Hosts.served_alone?(table, @target)
        assert [_] = Hosts.rivals(table, @target)
      end
    end

    test "a wanted port outside 1 to 65535 equals nothing, typed or not" do
      zero = [
        route(%{"backend" => "10.0.0.2:0"}),
        route(%{"backend" => "10.0.0.2:0", "tcp" => %{"ip" => "10.0.0.2", "port" => 0}})
      ]

      for host <- zero do
        {:ok, table} = taken!([host])
        target = {"app.example.com", "10.0.0.2", 0}
        refute Hosts.served_alone?(table, target)
        assert [_] = Hosts.rivals(table, target)
        refute Hosts.generated_equals?(table, "gateway.d/apps.toml", [target])
      end
    end
  end

  # `readers.json` was taken once with the real binary, one case loaded at a
  # time, while the deployed readers of backend text still existed. `old` is what
  # those answered. Only a scope id written as zero (row 3 of D5) may differ.
  describe "the recorded outcomes" do
    @record "test/fixtures/gateway/readers.json" |> File.read!() |> Jason.decode!()

    test "each question answers as recorded" do
      assert @record["probes"] == 526

      for %{"hosts" => hosts, "probes" => probes} <- @record["loaded"] ++ @record["synthetic"] do
        {:ok, table} = taken!(hosts)
        for probe <- probes, do: assert(ask(table, probe) == probe["new"], inspect(probe))
      end

      changed =
        for %{"row" => row, "probes" => probes} <- @record["loaded"],
            probe <- probes,
            probe["old"] != probe["new"],
            do: row

      assert length(changed) == @record["differences"]
      assert Enum.uniq(changed) == [3]
    end

    test "the simulated gateway gives the endpoints of the real one" do
      for %{"hosts" => hosts} <- @record["loaded"], host <- hosts do
        assert endpoints([Sim.host(Map.take(host, ~w(fqdn kind source backend)))]) ==
                 endpoints([host])
      end
    end

    defp ask(table, %{"ask" => "points_to", "of" => ip}), do: Hosts.points_to?(table, ip)

    defp ask(table, %{"ask" => question, "of" => [fqdn, ip, port]}) do
      target = {fqdn, ip, port}

      case question do
        "served_alone" -> Hosts.served_alone?(table, target)
        "rival_source" -> Hosts.rival_source({:ok, table}, target)
        "rivals" -> Enum.map(Hosts.rivals(table, target), & &1.source)
      end
    end
  end

  # By hand, from D4 and D5: a second declaration of the wanted name with this
  # endpoint, beside our own route at 10.0.0.2:3000.
  test "D5, row by row" do
    for {row, label, fields, rival?, at_ours?, elsewhere?} <- [
          {1, "port 0", %{"tcp" => %{"ip" => "10.0.0.2", "port" => 0}}, true, true, true},
          {1, "port 0 of another address", %{"tcp" => %{"ip" => "fe80::1", "port" => 0}}, true,
           true, true},
          {2, "a scope", %{"tcp" => %{"ip" => "fe80::1", "port" => 80, "scope" => 3}}, true, true,
           true},
          {2, "a scope on our own address",
           %{"tcp" => %{"ip" => "10.0.0.2", "port" => 3000, "scope" => 3}}, true, true, true},
          {3, "scope zero on our own address, mapped",
           %{
             "backend" => "[::ffff:10.0.0.2%0]:3000",
             "tcp" => %{"ip" => "10.0.0.2", "port" => 3000}
           }, false, true, false},
          {3, "scope zero of another address",
           %{"backend" => "[fe80::1%0]:80", "tcp" => %{"ip" => "fe80::1", "port" => 80}}, true,
           false, false},
          {4, "another port of our address", %{"tcp" => %{"ip" => "10.0.0.2", "port" => 9}}, true,
           true, false},
          {4, "another address", %{"tcp" => %{"ip" => "10.0.0.3", "port" => 3000}}, true, false,
           false},
          {5, "a unix route", %{"unix" => "/run/a.sock"}, true, false, false}
        ] do
      second = route(Map.put(fields, "source", "gateway.d/hand.toml"))
      {:ok, alone} = taken!([second])
      {:ok, beside} = taken!([second, route(%{"tcp" => @tcp})])
      source = if rival?, do: "gateway.d/hand.toml"

      assert {Hosts.served_alone?(alone, @target), Hosts.points_to?(alone, "10.0.0.2"),
              Hosts.points_to?(alone, "10.9.9.9"), Hosts.served_alone?(beside, @target),
              Hosts.rival_source({:ok, beside}, @target)} ==
               {not rival?, at_ours?, elsewhere?, not rival?, source},
             "row #{row}: #{label}"
    end
  end

  test "of an unreadable body nothing is served and every address may be routed" do
    refute Hosts.served_alone?(@bad, @target)
    assert Hosts.points_to?(@bad, "10.0.0.2")
    assert Hosts.rival_source(@bad, @target) == nil
  end

  test "an address we hold that cannot be read may be anywhere" do
    {:ok, table} = taken!([])
    refute Hosts.points_to?(table, "10.0.0.2")
    for ip <- [nil, "", "10.2", "fe80::1%1"], do: assert(Hosts.points_to?(table, ip))
  end
end
