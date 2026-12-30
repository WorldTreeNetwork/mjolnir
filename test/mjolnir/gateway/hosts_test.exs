defmodule Mjolnir.Gateway.HostsTest do
  @moduledoc "Rows from a check body, and what is asked of them (D4)."

  use ExUnit.Case, async: true

  alias Mjolnir.Gateway.Config
  alias Mjolnir.Gateway.Hosts
  alias Mjolnir.Gateway.Serving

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

  # Once on the map, and once through the real decoding.
  defp both(hosts) do
    body = body(hosts)
    runner = fn _ -> {:ok, Jason.encode!(body), "", 0} end

    decoded =
      with {:ok, checked} <- Config.check(routes_enabled: true, runner: runner) do
        assert checked == body, "the body is handed on as it was"
        Hosts.from_check(checked)
      end

    direct = Hosts.from_check(body)
    assert decoded == direct
    direct
  end

  defp endpoints(hosts) do
    {:ok, table} = both(hosts)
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
        assert both([host]) == @bad, inspect(host)
        # A good neighbour does not save it.
        assert both([route(%{"tcp" => @tcp}), host]) == @bad, inspect(host)
      end
    end

    test "is unusable when its routes are part typed and part untyped" do
      typed = [route(%{"tcp" => @tcp}), route(%{"unix" => "/x"})]
      for host <- typed, do: assert(both([host, route(%{}), alias_row()]) == @bad)
    end

    test "is unusable without a list of hosts" do
      assert Hosts.from_check(%{"hosts" => nil}) == @bad
      assert Hosts.from_check(%{}) == @bad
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
      {:ok, table} = both([route(%{})])
      assert Hosts.served_alone?(table, @target)
      assert Hosts.declared_in?(table, "gateway.d/apps.toml", @target)
      refute Hosts.declared_in?(table, "gateway.toml", @target)
      assert Hosts.points_to?(table, "10.9.9.9")
      assert Hosts.untyped?(table)

      for backend <- ["[::ffff:10.0.0.2]:3000", "10.0.0.2:03000", " 10.0.0.2:3000"] do
        {:ok, table} = both([route(%{"backend" => backend})])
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
        {:ok, table} = both([host])
        target = {"app.example.com", "10.0.0.2", 0}
        refute Hosts.served_alone?(table, target)
        assert [_] = Hosts.rivals(table, target)
        refute Hosts.generated_equals?(table, "gateway.d/apps.toml", [target])
      end
    end
  end

  test "of an unreadable body nothing is served and every address may be routed" do
    refute Hosts.served_alone?(@bad, @target)
    assert Hosts.points_to?(@bad, "10.0.0.2")
    assert Hosts.rival_source(@bad, @target) == nil
  end

  test "an address we hold that cannot be read may be anywhere" do
    {:ok, table} = both([])
    refute Hosts.points_to?(table, "10.0.0.2")
    for ip <- [nil, "", "10.2", "fe80::1%1"], do: assert(Hosts.points_to?(table, ip))
  end
end
