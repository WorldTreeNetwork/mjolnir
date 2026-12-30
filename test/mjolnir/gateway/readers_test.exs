defmodule Mjolnir.Gateway.ReadersTest do
  @moduledoc """
  TC2, taken once: the deployed reader of backend text and the typed rows judge
  the same declarations, each case loaded alone by the real binary. The record is
  `test/fixtures/gateway/readers.json`; `MJOLNIR_RECORD_READERS=1` writes it.

  The deployed predicates that are private are copied here, and each copy is
  compared with `lib/`.
  """

  use ExUnit.Case, async: true

  alias Mjolnir.Gateway.Config
  alias Mjolnir.Gateway.Hosts

  @moduletag :gateway_binary
  @record "test/fixtures/gateway/readers.json"
  @name "app.example.com"
  @hand "gateway.d/hand.toml"

  # ── The deployed predicates ────────────────────────────────────────────────

  defp rivals({fqdn, backend}, index) do
    endpoint = Config.parse_backend(backend)

    index
    |> Map.get(fqdn, [])
    |> Enum.reject(fn {found, _source} -> found == endpoint and endpoint != :error end)
  end

  defp points_at_previous?(host, prev_ip) do
    kind = Mjolnir.Gateway.Config.host_field(host, "kind")

    cond do
      kind in ["alias", :alias] ->
        false

      true ->
        case Mjolnir.Gateway.Config.parse_backend(
               Mjolnir.Gateway.Config.host_field(host, "backend")
             ) do
          {:ok, {:unix, _path}} -> false
          {:ok, {ip, _port}} when is_binary(ip) -> ip == prev_ip
          _ -> true
        end
    end
  end

  test "the copies are the text of lib/" do
    here = File.read!(__ENV__.file)

    for {file, head} <- [
          {"lib/mjolnir/gateway/publisher.ex", "  defp rivals("},
          {"lib/mjolnir/deploy/runtime.ex", "  defp points_at_previous?("}
        ] do
      [_, rest] = String.split(File.read!(file), head, parts: 2)
      [text, _] = String.split(rest, "\n  end\n", parts: 2)
      assert here =~ head <> text <> "\n  end\n"
    end
  end

  # ── The cases ──────────────────────────────────────────────────────────────

  # {row of D5, backend, the address and the port of it}
  @tcp [
    {4, "127.0.0.1:9", "127.0.0.1", 9},
    {4, "127.0.0.1:3000", "127.0.0.1", 3000},
    {4, "10.0.0.2:3000", "10.0.0.2", 3000},
    {4, "10.0.0.2:0003000", "10.0.0.2", 3000},
    {4, "127.0.0.1:" <> String.duplicate("0", 1025) <> "80", "127.0.0.1", 80},
    {4, "[::ffff:10.0.0.2]:3000", "10.0.0.2", 3000},
    {4, "[::ffff:10.1.2.3]:9", "10.1.2.3", 9},
    {4, "[::FFFF:a00:2]:3000", "10.0.0.2", 3000},
    {4, "[0:0:0:0:0:ffff:10.0.0.2]:3000", "10.0.0.2", 3000},
    {4, "[fe80::1]:9", "fe80::1", 9},
    {4, "[FE80:0::1]:9", "fe80::1", 9},
    {4, "[::1.2.3.4]:80", "::102:304", 80},
    {2, "[fe80::1%1]:9", "fe80::1", 9},
    {2, "[fe80::1%3]:80", "fe80::1", 80},
    {2, "[::ffff:10.0.0.2%3]:3000", "10.0.0.2", 3000},
    {2, "[::ffff:10.0.0.30%3]:80", "10.0.0.30", 80},
    {3, "[fe80::1%0]:80", "fe80::1", 80},
    {3, "[::ffff:10.0.0.2%0]:3000", "10.0.0.2", 3000}
  ]
  @port_zero [
    {1, "10.0.0.2:0", "10.0.0.2", 0},
    {1, "127.0.0.1:0", "127.0.0.1", 0},
    {1, "[fe80::1%0]:0", "fe80::1", 0},
    {1, "[fe80::1%3]:0", "fe80::1", 0},
    {1, "[::ffff:10.0.0.2]:0", "10.0.0.2", 0}
  ]
  @elsewhere "10.9.9.9"

  defp cases do
    for {row, backend, ip, port} <- @tcp do
      own = {@name, ip, port}
      targets = [own, {@name, @elsewhere, port}, {@name, ip, rem(port, 65_535) + 1}]

      [
        {row, "alone", [], [backend], targets, [ip, @elsewhere]},
        {row, "exact duplicate", [], [backend, backend], targets, [ip, @elsewhere]},
        {row, "second declaration", [text(own)], [backend], [own], [ip, @elsewhere]}
      ]
    end ++
      for {row, backend, ip, _} <- @port_zero do
        # No target has port 0.
        [
          {row, "alone", [], [backend], [], [ip, @elsewhere]},
          {row, "second declaration", ["10.0.0.2:3000"], [backend], [{@name, "10.0.0.2", 3000}],
           [ip, @elsewhere]}
        ]
      end ++
      [
        {5, "alone", [], ["unix:/run/mjolnir-call/ingress.sock"], [{@name, "10.0.0.2", 3000}],
         ["10.0.0.2", @elsewhere]}
      ]
  end

  # The controller writes IPv4 only. An IPv6 target gets the brackets that the
  # deployed reader needs to read it at all.
  defp text({_, ip, port}), do: if(ip =~ ":", do: "[#{ip}]:#{port}", else: "#{ip}:#{port}")

  test "both readers, one case at a time" do
    results =
      for {row, shape, ours, hand, targets, addresses} <- List.flatten(cases()) do
        assert {:ok, body} = load(ours, hand)

        %{
          "row" => row,
          "shape" => shape,
          "backend" => hd(hand),
          "hosts" => body["hosts"],
          "probes" => probes(body, targets, addresses)
        }
      end

    differences =
      for result <- results, probe <- result["probes"], probe["old"] != probe["new"] do
        assert result["row"] == 3, inspect({result, probe}, pretty: true)
        1
      end

    # A unix route admits no other declaration of its name: refusals, not rows.
    unix = "unix:/run/mjolnir-call/ingress.sock"
    assert {:error, _} = load([], [unix, "unix:/run/other.sock"])
    assert {:error, _} = load(["10.0.0.2:3000"], [unix])

    record = %{
      "cases" => length(results),
      "probes" => results |> Enum.map(&length(&1["probes"])) |> Enum.sum(),
      "differences" => length(differences),
      "loaded" => results,
      "synthetic" => synthetic()
    }

    if System.get_env("MJOLNIR_RECORD_READERS") == "1",
      do: File.write!(@record, Jason.encode!(record, pretty: true) <> "\n")

    assert record == @record |> File.read!() |> Jason.decode!()

    IO.puts(
      "TC2: #{record["cases"]} cases, #{record["probes"]} probes, " <>
        "#{record["differences"]} differences, all in row 3"
    )
  end

  # No loader gives these: a unix route beside a TCP route of its name.
  defp synthetic do
    row = &%{"fqdn" => @name, "kind" => "route", "source" => @hand, "backend" => &1}

    body = %{
      "hosts" => [
        Map.put(row.("unix:/x.sock"), "unix", "/x.sock"),
        Map.put(row.("10.0.0.2:3000"), "tcp", %{"ip" => "10.0.0.2", "port" => 3000})
      ]
    }

    [
      %{
        "hosts" => body["hosts"],
        "probes" => probes(body, [{@name, "10.0.0.2", 3000}], ["10.0.0.2", @elsewhere])
      }
    ]
  end

  defp probes(body, targets, addresses) do
    {:ok, table} = Hosts.from_check(body)
    index = Config.route_index(body)

    asked =
      for {fqdn, ip, port} = target <- targets,
          {question, old, new} <- [
            {"served_alone", Config.serves_unambiguous?(body, fqdn, ip, port),
             Hosts.served_alone?(table, target)},
            {"rival_source", Config.conflicting_source(body, fqdn, ip, port),
             Hosts.rival_source({:ok, table}, target)},
            {"rivals", for({_, source} <- rivals({fqdn, text(target)}, index), do: source),
             for(row <- Hosts.rivals(table, target), do: row.source)}
          ],
          do: %{"ask" => question, "of" => [fqdn, ip, port], "old" => old, "new" => new}

    asked ++
      for ip <- addresses do
        old = Enum.any?(body["hosts"], &points_at_previous?(&1, Config.normalize_addr(ip)))
        %{"ask" => "points_to", "of" => ip, "old" => old, "new" => Hosts.points_to?(table, ip)}
      end
  end

  defp load(ours, hand) do
    dir = Path.join(System.tmp_dir!(), "mj-readers-#{Mjolnir.VmId.generate()}")
    File.mkdir_p!(Path.join(dir, "gateway.d"))
    on_exit(fn -> File.rm_rf(dir) end)

    File.write!(Path.join(dir, "gateway.toml"), """
    listen = "127.0.0.1:0"
    [[domain]]
    suffix = "example.com"
    fallthrough = "none"
    """)

    for {file, backends} <- [{"gateway.d/apps.toml", ours}, {@hand, hand}],
        do: File.write!(Path.join(dir, file), Enum.map(backends, &route/1))

    Config.check(
      bin: Mjolnir.Test.GatewayBinary.bin(),
      config: Path.join(dir, "gateway.toml"),
      dropin_dir: Path.join(dir, "gateway.d"),
      routes_enabled: true
    )
  end

  defp route(backend) do
    tls = if String.starts_with?(backend, "unix:"), do: "require_tls = true\n", else: ""
    ~s([[route]]\napex = "example.com"\nsubdomain = "app"\nbackend = "#{backend}"\n#{tls})
  end
end
