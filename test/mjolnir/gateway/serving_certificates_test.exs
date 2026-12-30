defmodule Mjolnir.Gateway.ServingCertificatesTest do
  @moduledoc """
  The `certificates` operation of `Mjolnir.Gateway.Serving.ask/2`: the request
  line, the checks on a reply and the questions (`add-one-certificate-store`, D7,
  TC29), and task C5g of `add-gateway-serving-query`.
  """

  use ExUnit.Case, async: false

  import ExUnit.CaptureLog

  alias Mjolnir.Gateway.Serving
  alias Mjolnir.Test.CertSim, as: Sim
  alias Mjolnir.Test.GatewaySim

  @a "a.example.com"
  @b "b.example.com"

  setup do
    sim = Sim.start!()
    File.write!(sim.path, Jason.encode!(%{"version" => 1, "names" => [%{"name" => @a}]}))
    Sim.load(sim)
    Sim.store(sim, @a)
    {:ok, sim: sim}
  end

  @everything [requests: true, names: [@a, @b], outranked: [@a, @b]]

  defp ask(sim, questions, opts \\ []),
    do: Serving.ask(questions, [op: :certificates] ++ opts ++ Sim.serving(sim))

  defp ask_with(sim, change, host \\ @a) do
    Sim.set(sim, answer: change)
    ask(sim, [host: host] ++ @everything, host: host)
  end

  # ── The checks ─────────────────────────────────────────────────────────────

  @long String.duplicate("a.", 126) <> "aa"

  # What is changed in a good reply, and the word for it.
  defp refused do
    cert = ["certificates", 0]
    wanted = ["wanted", 0]
    attempt = wanted ++ ["last_attempt"]

    [
      {["v"], 2, "v"},
      {["instance"], "AB", "type"},
      {["listeners", "tls"], "yes", "type"},
      {["listeners", "quic"], nil, "type"},
      {["requests", "in_force", "source"], "elsewhere", "word"},
      {["requests", "in_force", "sha256"], nil, "digest"},
      {["requests", "in_force", "sha256"], String.duplicate("G", 64), "digest"},
      {["requests", "in_force", "count"], -1, "counters"},
      {["requests", "in_force", "skipped"], "0", "type"},
      {["requests", "last_read", "result"], "maybe", "word"},
      {["requests", "last_read", "kind"], "io", "word"},
      {["requests", "last_read", "sha256"], String.duplicate("a", 64), "digest"},
      {["issuer", "attempt_seq"], 0x8000000000000000, "counters"},
      {["issuer", "attempt_seq"], 1.5, "type"},
      {["issuer", "account", "state"], "sleeping", "word"},
      {["issuer", "account", "kind"], "timeout", "word"},
      {["issuer", "first_issue", "limit"], nil, "type"},
      {["certificates"], %{}, "type"},
      {cert ++ ["host"], "a/b.example.com", "name"},
      {cert ++ ["host"], nil, "name"},
      {cert ++ ["host"], @long, "name"},
      {cert ++ ["names"], ["A.example.com"], "name"},
      {cert ++ ["names"], ["a.*.example.com"], "name"},
      {cert ++ ["names"], List.duplicate(@a, 101), "count"},
      {cert ++ ["more_names"], 1, "type"},
      {cert ++ ["source"], "cloud", "word"},
      {cert ++ ["selected"], nil, "type"},
      {cert ++ ["authority"], "someone", "word"},
      {cert ++ ["produced_by"], "someone", "word"},
      {cert ++ ["not_before"], nil, "type"},
      {cert ++ ["not_after"], 253_402_300_800, "date"},
      {cert ++ ["sha256"], "ab", "digest"},
      {cert ++ ["issuer_dn"], String.duplicate("x", 256), "name"},
      {cert ++ ["issuer_dn"], "CN=\n", "name"},
      {wanted ++ ["name"], "a b", "name"},
      {wanted ++ ["issuer"], "acme", "word"},
      {wanted ++ ["declared_by"], nil, "word"},
      {wanted ++ ["authority"], "adopted", "word"},
      {wanted ++ ["state"], "fine", "word"},
      {wanted ++ ["next_permitted_unix"], "soon", "type"},
      {attempt, [], "type"},
      {attempt ++ ["state"], "lost", "word"},
      {attempt ++ ["kind"], "timeout", "word"},
      {attempt ++ ["seq"], nil, "count"},
      {["host", "name"], @b, "host"},
      {["host", "directory"], nil, "type"},
      {["host", "declared", "issuer"], "x", "word"},
      {["host", "covered"], nil, "type"},
      {["host", "served"], nil, "contradiction"},
      {["host", "served", "not_after"], "2027", "type"},
      {["host", "served", "sha256"], "zz", "digest"},
      {["host", "served", "source"], "zz", "word"},
      {["listeners", "tls"], false, "contradiction"}
    ]
  end

  defp put(reply, path, value), do: put_in(reply, Enum.map(path, &access/1), value)
  defp access(i) when is_integer(i), do: Access.at!(i)
  defp access(key), do: key

  defp drop(reply, path) do
    {_, reply} = pop_in(reply, Enum.map(path, &access/1))
    reply
  end

  test "one wrong field makes the reply no answer [TC29]", %{sim: sim} do
    assert {:ok, _} = ask_with(sim, & &1)

    for {path, value, word} <- refused() do
      assert ask_with(sim, &put(&1, path, value)) == {:unavailable, word},
             "#{Enum.join(path, ".")} = #{inspect(value)}"
    end
  end

  test "each field has to be there [TC29]", %{sim: sim} do
    reply = Sim.reply(sim, @a)

    for path <- paths(reply, []) do
      assert {:unavailable, _} = ask_with(sim, &drop(&1, path)), Enum.join(path, ".")
    end
  end

  defp paths(map, at) when is_map(map),
    do: Enum.flat_map(map, fn {key, value} -> [at ++ [key] | paths(value, at ++ [key])] end)

  defp paths([first | _], at) when is_map(first), do: paths(first, at ++ [0])
  defp paths(_, _), do: []

  # The answers of the review: each has every field with a right type.
  @contradictions [
    {"static, covered and exact",
     [
       {["host", "served", "host"], nil},
       {["host", "served", "source"], "static"}
     ]},
    {"another name", [{["host", "served", "host"], "b.example.com"}]},
    {"another source", [{["host", "served", "source"], "cert"}]},
    {"another expiry", [{["host", "served", "not_after"], 1_805_776_001}]},
    {"another certificate", [{["host", "served", "sha256"], String.duplicate("0", 64)}]},
    {"passed over", [{["certificates", 0, "selected"], false}]},
    {"for another name only", [{["certificates", 0, "names"], ["b.example.com"]}]},
    {"not listed", [{["certificates"], []}]},
    {"exact and not covered", [{["host", "covered"], false}]},
    {"its own and not exact", [{["host", "exact"], false}]},
    {"served without a listener",
     [{["listeners", "tls"], false}, {["host", "covered"], false}, {["host", "exact"], false}]},
    {"covered by a stranger",
     [
       {["host", "served", "host"], "*.other.com"},
       {["host", "exact"], false},
       {["certificates", 0, "selected"], false}
     ]},
    {"declared and not wanted", [{["wanted"], []}]},
    {"wanted otherwise", [{["host", "declared", "issuer"], "dns-01"}]},
    {"an attempt from the future", [{["wanted", 0, "last_attempt", "seq"], 2}]},
    {"valid until before it begins", [{["certificates", 0, "not_before"], 1_805_776_001}]},
    {"valid for no time", [{["certificates", 0, "not_before"], 1_805_776_000}]},
    {"requested, and no list", [{["requests", "in_force", "count"], 0}]},
    {"requested for the host alone",
     [{["requests", "in_force", "count"], 0}, {["wanted", 0, "state"], "running"}]},
    {"an attempt without its turn", [{["wanted", 0, "last_attempt", "state"], "running"}]}
  ]

  test "an answer that contradicts itself is no answer [TC29]", %{sim: sim} do
    for {what, changes} <- @contradictions do
      change = &Enum.reduce(changes, &1, fn {path, value}, reply -> put(reply, path, value) end)
      assert ask_with(sim, change) == {:unavailable, "contradiction"}, what
    end
  end

  @legal [
    {"dns-01", "pin"},
    {"manual", "cert"},
    {"http-01", "request"},
    {"dns-01", "domain"},
    {"http-01", "domain"},
    {nil, "domain"}
  ]

  test "a declaration has an issuer that its rule can give [TC29]", %{sim: sim} do
    # Both copies agree, and the running turn has its own.
    for issuer <- ["dns-01", "http-01", "manual", nil],
        by <- ~w(pin cert domain request),
        state <- ["due", "running"] do
      both = fn reply ->
        for {path, value} <- [
              {["wanted", 0, "issuer"], issuer},
              {["wanted", 0, "declared_by"], by},
              {["wanted", 0, "state"], state},
              {["host", "declared", "issuer"], issuer},
              {["host", "declared", "declared_by"], by}
            ],
            reduce: reply,
            do: (reply -> put(reply, path, value))
      end

      expected = if {issuer, by} in @legal, do: :ok, else: "contradiction"
      assert {issuer, by, state, elem_or_ok(ask_with(sim, both))} == {issuer, by, state, expected}
    end

    # No rule gives a wildcard to HTTP-01.
    Sim.set(sim, answer: nil, base: %{"*.example.com" => {"dns-01", "domain"}})
    assert {:ok, _} = ask(sim, requests: true)

    for by <- ["domain", "request"] do
      Sim.set(sim, base: %{"*.example.com" => {"http-01", by}})
      assert ask(sim, requests: true) == {:unavailable, "contradiction"}
    end
  end

  # A name that is not asked about, and that a request declares, is said to be there.
  test "whether there are other requested names is one word [TC29]", %{sim: sim} do
    for {names, others?} <- [{[@a], false}, {[@b], true}, {[], true}] do
      assert {:ok, %{answers: %{others: ^others?}}} = ask(sim, others: names)
    end
  end

  defp elem_or_ok({:ok, _}), do: :ok
  defp elem_or_ok({:unavailable, word}), do: word

  test "a name that a request declares is in the list in force [TC29]", %{sim: sim} do
    for count <- [0, 1], state <- ["due", "running"], extra <- [0, 1] do
      Sim.set(sim,
        answer: fn reply ->
          [row] = reply["wanted"]
          rows = for name <- Enum.take([@a, @b], 1 + extra), do: %{row | "name" => name}

          # The issuer has one turn at a time.
          rows = List.update_at(rows, 0, &%{&1 | "state" => state})
          put(%{reply | "wanted" => rows}, ["requests", "in_force", "count"], count)
        end
      )

      # The entry of a turn is not of the moment of the list.
      due = if state == "running", do: extra, else: 1 + extra
      right? = due <= count
      expected = if right?, do: :ok, else: "contradiction"

      assert {count, state, extra, elem_or_ok(ask(sim, requests: true))} ==
               {count, state, extra, expected}
    end
  end

  test "the issuer has one turn at a time [TC29]", %{sim: sim} do
    for {states, expected} <- [
          {%{@a => "running"}, :ok},
          {%{@a => "running", @b => "running"}, "contradiction"}
        ] do
      Sim.set(sim, base: %{@b => {"dns-01", "domain"}}, states: states)
      assert elem_or_ok(ask(sim, @everything)) == expected
    end
  end

  # Every number of an answer, one after the other, as a float of its value.
  test "a number that is no integer is no number [TC29]", %{sim: sim} do
    Sim.set(sim, attempts: %{@a => Sim.attempt(1, "failed", "timeout")})

    full = fn reply ->
      reply
      |> put(["issuer", "account"], %{
        "state" => "waiting",
        "until_unix" => 5,
        "kind" => "timeout"
      })
      |> put(["issuer", "first_issue", "next_place_unix"], 5)
      |> put(["wanted", 0, "next_permitted_unix"], 5)
    end

    assert {:ok, _} = ask_with(sim, full)
    paths = integers(full.(Sim.reply(sim, @a)), [])
    assert length(paths) == 15
    assert ["v"] in paths

    for path <- paths do
      assert {path, {:unavailable, _}} = {path, ask_with(sim, &floated(full.(&1), path))}
    end

    for v <- [1.0, true, "1", nil, 0] do
      Sim.set(sim, answer: fn _ -> %{"v" => v, "error" => "bad_request"} end)
      assert ask(sim, requests: true) == {:unavailable, "error"}
    end
  end

  defp integers(map, at) when is_map(map),
    do: Enum.flat_map(map, fn {key, value} -> integers(value, at ++ [key]) end)

  defp integers(list, at) when is_list(list),
    do: list |> Enum.with_index() |> Enum.flat_map(fn {v, i} -> integers(v, at ++ [i]) end)

  defp integers(n, at) when is_integer(n), do: [at]
  defp integers(_, _), do: []

  defp floated(n, []), do: n / 1
  defp floated(map, [key | path]) when is_map(map), do: Map.update!(map, key, &floated(&1, path))
  defp floated(list, [i | path]), do: List.update_at(list, i, &floated(&1, path))

  test "an answer about another host, or about one when all were asked [TC29]", %{sim: sim} do
    other = Sim.certificate(@b, "stored", 1, true)
    combined = Sim.certificate(nil, "combined", 1, nil)

    for entry <- [other, combined] do
      more = &Map.update!(&1, "certificates", fn list -> list ++ [entry] end)
      assert ask_with(sim, more) == {:unavailable, "host"}
    end

    [entry] = Sim.reply(sim, @a)["wanted"]
    more = &Map.update!(&1, "wanted", fn list -> list ++ [%{entry | "name" => @b}] end)
    assert ask_with(sim, more) == {:unavailable, "host"}

    for host <- [@a, @b] do
      Sim.set(sim, answer: fn _ -> Sim.reply(sim, host) end)
      assert ask(sim, requests: true) == {:unavailable, "host"}
    end

    # The list in force has a name on which there is no word.
    Sim.set(sim, answer: &%{&1 | "wanted" => []})
    assert ask(sim, requests: true) == {:unavailable, "contradiction"}
  end

  test "a list from no file has its counts, and they are none [TC29]", %{sim: sim} do
    File.rm!(sim.path)
    Sim.load(sim)

    for key <- ~w(count skipped over_limit), path = ["requests", "in_force", key] do
      assert {:ok, _} = ask_with(sim, &put(&1, path, nil))
      assert {:ok, _} = ask_with(sim, &put(&1, path, 0))
      assert ask_with(sim, &drop(&1, path)) == {:unavailable, "field"}
      assert ask_with(sim, &put(&1, path, 1)) == {:unavailable, "contradiction"}
    end
  end

  test "`bad_request` with anything beside it is another error [TC29]", %{sim: sim} do
    bad = %{"v" => 1, "error" => "bad_request"}

    for {reply, answer} <- [
          {bad, :bad_request},
          {Map.put(bad, "op", "serving"), {:unavailable, "error"}},
          {Map.delete(bad, "v"), {:unavailable, "error"}},
          {%{bad | "v" => 2}, {:unavailable, "error"}},
          {Map.merge(Sim.reply(sim, nil), bad), {:unavailable, "error"}}
        ] do
      Sim.set(sim, answer: fn _ -> reply end)
      assert ask(sim, requests: true) == answer
    end
  end

  test "a wildcard, the combined and the default certificate are not exact ones", %{sim: sim} do
    host = fn ->
      {:ok, %{answers: %{host: host}}} = ask(sim, [host: @a], host: @a)
      {host.covered, host.exact, host.served && host.served.source}
    end

    assert host.() == {true, true, "stored"}
    Sim.set(sim, stored: %{"*.example.com" => 5, "z.example.com" => 5})
    assert host.() == {true, false, "stored"}
    Sim.set(sim, stored: %{"z.example.com" => 5}, combined: [[@a]])
    assert host.() == {true, false, "combined"}
    Sim.set(sim, combined: [], default: "z.example.com")
    assert host.() == {false, false, "stored"}
    Sim.set(sim, default: nil)
    assert host.() == {false, false, nil}
  end

  test "two of one thing make the reply no answer [TC29]", %{sim: sim} do
    twice = fn key -> &Map.update!(&1, key, fn [first] -> [first, first] end) end
    assert ask_with(sim, twice.("certificates")) == {:unavailable, "selected"}
    assert ask_with(sim, twice.("wanted")) == {:unavailable, "duplicate"}

    frame = String.replace(Sim.frame(Sim.reply(sim, @a)), ~s("v":1), ~s("v":1,"v":1))

    opts = [
      serving: fn
        :lstat -> :socket
        {:certificates, _, [pid]} -> {:ok, frame, pid}
      end
    ]

    assert Serving.ask(
             [host: @a],
             [op: :certificates, host: @a, unit_pids: fn -> {:ok, [1]} end] ++ opts
           ) ==
             {:unavailable, "duplicate"}
  end

  test "more entries than the lists may have [TC29]", %{sim: sim} do
    many = fn key, n, entry -> &Map.put(&1, key, for(i <- 1..n, do: entry.(i))) end
    cert = &Sim.certificate("n#{&1}.example.com", "stored", 1, true)

    Sim.set(sim, answer: many.("certificates", 4096, cert))
    assert {:ok, _} = ask(sim, @everything)
    assert ask_with(sim, many.("certificates", 4097, cert)) == {:unavailable, "count"}
    [entry] = Sim.reply(sim, @a)["wanted"]
    wanted = &%{entry | "name" => "n#{&1}.example.com"}
    assert ask_with(sim, many.("wanted", 2049, wanted)) == {:unavailable, "count"}
  end

  test "an unknown key is dropped, and nothing of a reply is an atom or in the log [TC29]", %{
    sim: sim
  } do
    word = "zq#{Sim.hex(16)}"

    more = fn reply ->
      reply
      |> Map.put(word, word)
      |> put(["certificates", 0, word], word)
      |> put(["host", word], 1)
    end

    log =
      capture_log(fn ->
        assert {:ok, %{answers: answers}} = ask_with(sim, more)
        refute inspect(answers) =~ word
        assert {:unavailable, "word"} = ask_with(sim, &put(&1, ["wanted", 0, "state"], word))
        assert {:unavailable, "error"} = ask_with(sim, &Map.put(&1, "error", word))
        assert {:unavailable, "too_large"} = ask_with(sim, &Map.put(&1, "error", "too_large"))
      end)

    refute log =~ word
    assert_raise ArgumentError, fn -> String.to_existing_atom(word) end
  end

  # ── The questions ──────────────────────────────────────────────────────────

  test "the answers to the questions", %{sim: sim} do
    assert {:ok, %{head: %{instance: instance}, answers: answers}} =
             ask(sim, [host: @a] ++ @everything, host: @a)

    assert instance == Sim.get(sim, :instance)
    sha = Sim.digest(File.read!(sim.path))

    assert %{source: "file", sha256: ^sha, last_read: "accepted", last_kind: nil, attempt_seq: 1} =
             answers.requests

    assert %{directory: true, covered: true, exact: true, served: %{not_after: 1_805_776_000}} =
             answers.host

    assert answers.host.declared == %{issuer: "http-01", declared_by: "request"}
    assert answers.host.last_attempt == %{seq: 1, state: "stored", kind: nil}

    assert %{
             stored: %{names: [@a], not_after: 1_805_776_000, issuer_dn: "C=US, " <> _},
             running: false,
             cert_state: "served"
           } = answers.names[@a]

    assert answers.names[@b] == %{
             stored: nil,
             declared: nil,
             running: false,
             cert_state: "absent"
           }

    Sim.set(sim, running: [{@b, "domain"}])
    assert {:ok, %{answers: %{names: running}}} = ask(sim, names: [@b])
    assert %{running: true} = running[@b]
    Sim.set(sim, running: [])

    assert answers.outranked == []
    Sim.set(sim, base: %{@a => {"manual", "cert"}})
    assert {:ok, %{answers: %{outranked: [@a]}}} = ask(sim, outranked: [@a, @b])
  end

  test "what a listing says of a name follows the selection of the listener", %{sim: sim} do
    state = fn name ->
      {:ok, %{answers: %{names: names}}} = ask(sim, names: [name])
      names[name].cert_state
    end

    assert state.(@a) == "served"
    assert state.(@b) == "absent"
    Sim.store(sim, "*.example.com")
    assert state.(@b) == "served"
    Sim.set(sim, stored: %{}, combined: [["*.example.com"]])
    # Whether that one is used is not in this answer.
    assert state.(@b) == "unknown"
    Sim.set(sim, blocks: %{@b => 1_805_776_000})
    assert state.(@b) == "served"
    Sim.set(sim, tls: false)
    assert state.(@b) == "absent"
  end

  test "what cannot be excluded is unknown, and the wildcard rule is the gateway's", %{sim: sim} do
    state = fn name, change ->
      Sim.set(sim, answer: change)
      {:ok, %{answers: %{names: names}}} = ask(sim, names: [name])
      names[name].cert_state
    end

    more = fn n -> &put(&1, ["certificates", n, "more_names"], true) end
    Sim.set(sim, combined: [["z.example.com"]])
    assert state.(@b, nil) == "absent"
    # The name may be one of those that are not listed.
    assert state.(@b, more.(1)) == "unknown"
    assert state.(@a, more.(1)) == "served"

    # A stored wildcard is looked up under a parent with a dot, and a name in a
    # certificate has no such rule.
    Sim.set(sim, stored: %{"*.com" => 5}, combined: [], names: [])
    assert state.("a.com", nil) == "absent"
    Sim.set(sim, stored: %{}, combined: [["*.com"]])
    assert state.("a.com", nil) == "unknown"
    assert state.("a.b.com", nil) == "absent"
  end

  test "a thousand names are answered inside the bounded process (Watch 6)", %{sim: sim} do
    all = for i <- 1..1000, do: "n#{i}.#{String.duplicate("long-label-", 5)}x.example.com"

    File.write!(
      sim.path,
      Jason.encode!(%{"version" => 1, "names" => Enum.map(all, &%{"name" => &1})})
    )

    Sim.load(sim)
    Sim.set(sim, stored: Map.new(all, &{&1, Sim.expiry()}))
    # Built here: what the stub allocates would count for the bounded process.
    frame = Sim.frame(Sim.reply(sim, nil))
    assert byte_size(frame) in 500_000..2_000_000

    serving = fn
      :lstat -> :socket
      {:certificates, nil, [pid]} -> {:ok, frame, pid}
    end

    assert {:ok, %{answers: answers}} =
             Serving.ask([requests: true, names: all, outranked: all],
               op: :certificates,
               serving: serving,
               unit_pids: fn -> {:ok, [1]} end
             )

    assert map_size(answers.names) == 1000
    assert answers.outranked == []
  end

  # ── The four ways of no answer ─────────────────────────────────────────────

  test "no socket, a foreign peer, a slow one and a gateway without the operation", %{sim: sim} do
    word = fn answer ->
      Sim.set(sim, answer: answer)
      ask(sim, [requests: true], deadline_ms: 200)
    end

    assert word.(:absent) == :absent
    assert word.(:foreign) == {:unavailable, "peer"}
    assert word.(:slow) == {:unavailable, "deadline"}
    assert word.(:bad_request) == :bad_request
    # That answer counts from the checked peer alone.
    opts = [op: :certificates, unit_pids: fn -> {:ok, [1]} end]

    serving = fn
      :lstat -> :socket
      {:certificates, nil, _} -> {:ok, ~s({"v":1,"error":"bad_request"}\n), 2}
    end

    assert Serving.ask([requests: true], [serving: serving] ++ opts) == {:unavailable, "peer"}
  end

  # ── On a real socket ───────────────────────────────────────────────────────

  # Answers one connection at a time and sends the test what was asked.
  defp listen!(sim) do
    path = GatewaySim.socket_path()
    parent = self()

    {:ok, listener} =
      :gen_tcp.listen(0, [:binary, active: false, packet: :line, ifaddr: {:local, path}])

    pid = spawn_link(fn -> accept(listener, parent, sim) end)
    :ok = :gen_tcp.controlling_process(listener, pid)
    [socket: path, serving: nil, unit_pids: fn -> {:ok, [GatewaySim.os_pid()]} end]
  end

  defp accept(listener, parent, sim) do
    {:ok, client} = :gen_tcp.accept(listener)
    {:ok, line} = :gen_tcp.recv(client, 0, 2_000)
    send(parent, {:line, line})
    :gen_tcp.send(client, Sim.frame(Sim.reply(sim, Jason.decode!(line)["host"])))
    :gen_tcp.close(client)
    accept(listener, parent, sim)
  end

  test "the request lines", %{sim: sim} do
    opts = listen!(sim)
    assert {:ok, _} = Serving.ask([requests: true], [op: :certificates] ++ opts)
    assert_received {:line, ~s({"v":1,"op":"certificates"}\n)}
    assert {:ok, _} = Serving.ask([host: @a], [op: :certificates, host: @a] ++ opts)
    assert_received {:line, ~s({"v":1,"op":"certificates","host":"a.example.com"}\n)}
    Serving.ask([], opts)
    assert_received {:line, ~s({"v":1,"op":"serving"}\n)}
  end

  test "`off` does not govern this operation, and the peer is checked (C5g)", %{sim: sim} do
    before = Application.fetch_env!(:mjolnir, :gateway_serving_query)
    on_exit(fn -> Application.put_env(:mjolnir, :gateway_serving_query, before) end)
    Application.put_env(:mjolnir, :gateway_serving_query, :off)
    opts = [op: :certificates] ++ listen!(sim)
    assert {:ok, %{answers: %{requests: %{source: "file"}}}} = Serving.ask([requests: true], opts)
    assert_received {:line, _}

    strangers = Keyword.put(opts, :unit_pids, fn -> {:ok, [1]} end)
    assert Serving.ask([requests: true], strangers) == {:unavailable, "peer"}
  end

  test "a stub of one operation does not answer the other (C5g)", %{sim: sim} do
    capture_log(fn -> assert {:unavailable, _} = Serving.ask([], Sim.serving(sim)) end)
    dir = Path.join(sim.dir, "routes")
    routes = GatewaySim.start!(dir)
    assert {:ok, _} = Serving.ask([], GatewaySim.serving(routes))

    capture_log(fn ->
      assert {:unavailable, _} =
               Serving.ask([requests: true], [op: :certificates] ++ GatewaySim.serving(routes))
    end)
  end

  # ── Who may ────────────────────────────────────────────────────────────────

  defp modules_with(pattern) do
    for file <- Path.wildcard("lib/**/*.ex"), File.read!(file) =~ pattern, do: file
  end

  test "one module opens the socket [TC29]" do
    assert modules_with(~r/gateway_serving_socket|serving\.sock/) == [
             "lib/mjolnir/gateway/serving.ex"
           ]

    refute "lib/mjolnir/gateway/serving/certificates.ex" in modules_with(
             ~r/gen_tcp|:socket\b|File\./
           )

    # Who asks for the path, whatever it is called there: the one that names it
    # in a log line, and that one opens no socket.
    askers =
      for module <- Application.spec(:mjolnir, :modules),
          imports = imports(module),
          Enum.any?(imports, &match?({Serving, :socket_path, _}, &1)),
          do: {module, imports}

    assert [{Mjolnir.Gateway.Publisher, imports}] = askers
    refute Enum.any?(imports, &(elem(&1, 0) in [:gen_tcp, :socket, :gen_unix, :inet]))
  end

  defp imports(module) do
    {:ok, {_, imports: imports}} = module |> :code.which() |> :beam_lib.chunks([:imports])
    imports
  end

  test "one module knows the requests file (Steer 26)" do
    assert modules_with(~r/cert-requests\.json|:cert_requests_path/) == [
             "lib/mjolnir/gateway/cert_requests.ex"
           ]
  end
end
