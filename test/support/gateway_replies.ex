defmodule Mjolnir.Test.GatewayReplies do
  @moduledoc """
  Replies that are no answer, and unusual ones that are (design D7, task C5c).

  Each row is `{label, word, build}`. `build.(answer, held)` turns an answer
  that would decide in the controller's favour, and the head of the answer used
  before it, into a script for `Mjolnir.Test.GatewaySim.listener!/2`. One thing
  is wrong in each, so the word says that the check the row names refused it.
  """

  import Mjolnir.Test.GatewaySim, only: [frame: 1]

  @frame 8 * 1024 * 1024
  @route %{
    "fqdn" => "other.example.com",
    "kind" => "route",
    "source" => "gateway.toml",
    "backend" => "10.0.0.9:80",
    "serving" => true,
    "tcp" => %{"ip" => "10.0.0.9", "port" => 80}
  }
  @alias %{
    "fqdn" => "other.example.com",
    "kind" => "alias",
    "source" => "gateway.toml",
    "backend" => "node",
    "serving" => true
  }

  def route(changes \\ %{}), do: Map.merge(@route, changes)

  @doc "`previous` is the address of the previous VM."
  def refused(previous) do
    fields() ++ contents() ++ labels() ++ duplicates(previous) ++ framing()
  end

  # Every field, absent and of another type.
  defp fields do
    paths = [
      ["v"],
      ["instance"],
      ["reload"],
      ["reload", "started"],
      ["reload", "finished"],
      ["reload", "rejected"],
      ["applied"],
      ["applied", "generation"],
      ["applied", "digest"],
      ["applied", "apexes"],
      ["applied", "hosts"]
    ]

    nested =
      for {list, keys} <- [
            {"apexes", ~w(suffix fallthrough)},
            {"hosts", ~w(fqdn kind source backend serving)}
          ],
          key <- keys,
          do: {list, key}

    top =
      for path <- paths do
        name = Enum.join(path, ".")

        [
          {"no #{name}", ~w(field), &edit(&1, path, :drop, &2)},
          {"#{name} of another type", ~w(type v digest apex rejected),
           &edit(&1, path, %{"x" => 1.5} |> odd(path), &2)}
        ]
      end

    deep =
      for {list, key} <- nested do
        [
          {"no #{list}[].#{key}", ~w(field),
           fn a, _ -> ok(first(a, list, &Map.delete(&1, key))) end},
          {"#{list}[].#{key} of another type", ~w(type host apex),
           fn a, _ -> ok(first(a, list, &Map.put(&1, key, 7))) end}
        ]
      end

    endpoint =
      for key <- ~w(ip port) do
        [
          {"no tcp.#{key}", ~w(field),
           rival(&update_in(&1["tcp"], fn t -> Map.delete(t, key) end))},
          {"tcp.#{key} of another type", ~w(endpoint), rival(&put_in(&1["tcp"][key], [1]))}
        ]
      end

    List.flatten([top, deep, endpoint])
  end

  defp odd(value, ["reload"]), do: [value]
  defp odd(value, ["applied"]), do: [value]
  defp odd(value, _), do: value

  defp edit(answer, path, :drop, _), do: ok(elem(pop_in(answer, path), 1))
  defp edit(answer, path, value, _), do: ok(put_in(answer, path, value))

  defp contents do
    [
      {"version 2", ~w(v), fn a, _ -> ok(%{a | "v" => 2}) end},
      {"version 1.0", ~w(v), fn a, _ -> ok(%{a | "v" => 1.0}) end},
      {"an instance that ends in a newline", ~w(type),
       fn a, _ -> ok(%{a | "instance" => String.slice(a["instance"], 0, 31) <> "\n"}) end},
      {"an instance in capitals", ~w(type),
       fn a, _ -> ok(%{a | "instance" => String.duplicate("AB", 16)}) end},
      {"a short digest", ~w(digest), fn a, _ -> ok(put_in(a["applied"]["digest"], "ab")) end},
      {"finished above started", ~w(counters),
       fn a, _ -> ok(put_in(a["reload"]["started"], a["reload"]["finished"] - 1)) end},
      {"finished two below started", ~w(counters),
       fn a, _ -> ok(put_in(a["reload"]["started"], a["reload"]["finished"] + 2)) end},
      {"a count of 2^63", ~w(counters), fn a, _ -> ok(counts(a, 2 ** 63)) end},
      {"a negative count", ~w(counters), fn a, _ -> ok(counts(a, -1)) end},
      {"a generation above finished", ~w(generation),
       fn a, _ -> ok(update_in(a["applied"]["generation"], &(&1 + 1))) end},
      {"nothing refused and a generation below finished", ~w(rejected),
       fn a, _ -> ok(later(a, nil)) end},
      {"a refusal and a generation equal to finished", ~w(rejected),
       fn a, _ -> ok(put_in(a["reload"]["rejected"], refusal(a["reload"]["finished"]))) end},
      {"a refusal of another attempt", ~w(rejected),
       fn a, _ -> ok(later(a, refusal(a["reload"]["finished"] + 2))) end},
      {"a kind with a space", ~w(kind), kind("in valid")},
      {"the kind listen", ~w(kind), kind("listen")},
      {"the kind missing", ~w(kind), kind("missing")},
      {"no apex", ~w(apex), fn a, _ -> ok(put_in(a["applied"]["apexes"], [])) end},
      {"an apex twice", ~w(apex),
       fn a, _ -> ok(update_in(a["applied"]["apexes"], &(&1 ++ [hd(&1)]))) end},
      {"a declaration under no apex", ~w(host), rival(%{"fqdn" => "a.elsewhere.org"})},
      {"a declaration whose name only ends like an apex", ~w(host),
       rival(%{"fqdn" => "notexample.com"})},
      {"a fifth fallthrough", ~w(apex),
       fn a, _ -> ok(first(a, "apexes", &Map.put(&1, "fallthrough", "local"))) end},
      {"a suffix of 254 bytes", ~w(apex), fn a, _ -> ok(apex(a, name(254))) end},
      {"a name of 508 bytes", ~w(host), rival(%{"fqdn" => name(496) <> ".example.com"})},
      {"a name in capitals", ~w(host), rival(%{"fqdn" => "OTHER.example.com"})},
      {"an empty backend", ~w(type), rival(%{"backend" => ""})},
      {"an empty source", ~w(type), rival(%{"source" => ""})},
      {"a third kind of declaration", ~w(type), rival(%{"kind" => "redirect"})},
      {"a route with neither endpoint", ~w(endpoint), rival(&Map.delete(&1, "tcp"))},
      {"a route with both endpoints", ~w(endpoint), rival(%{"unix" => "/a"})},
      {"a route with a null beside its endpoint", ~w(endpoint), rival(%{"unix" => nil})},
      {"a relative unix path", ~w(endpoint),
       rival(&(&1 |> Map.delete("tcp") |> Map.put("unix", "a")))},
      {"an alias with an endpoint", ~w(endpoint), rival(%{"kind" => "alias"})},
      {"port 65536", ~w(endpoint), tcp(%{"port" => 65_536})},
      {"port -1", ~w(endpoint), tcp(%{"port" => -1})},
      {"scope 0", ~w(endpoint), tcp(%{"ip" => "fe80::1", "scope" => 0})},
      {"scope 2^32", ~w(endpoint), tcp(%{"ip" => "fe80::1", "scope" => 2 ** 32})},
      {"a null scope", ~w(endpoint), tcp(%{"ip" => "fe80::1", "scope" => nil})},
      {"an address that is none", ~w(endpoint), tcp(%{"ip" => "nope"})},
      {"an address in short form", ~w(endpoint), tcp(%{"ip" => "10.1"})},
      {"an address with its scope in the text", ~w(endpoint), tcp(%{"ip" => "fe80::1%1"})},
      {"a unix route with a TCP rival", ~w(serving),
       extra([unix(true), route(%{"serving" => false})])},
      {"a unix route with an alias", ~w(serving),
       extra([unix(true), %{@alias | "serving" => false}])},
      {"two unix routes of a name", ~w(serving), extra([unix(true), unix(false)])},
      {"two marks for a name", ~w(serving), extra([@route, @route])},
      {"no mark for a name", ~w(serving), rival(%{"serving" => false})},
      {"no mark for an alias", ~w(serving), extra([%{@alias | "serving" => false}])},
      {"an alias marked over a route", ~w(serving),
       extra([route(%{"serving" => false}), @alias])},
      {"the mark on the second of two equal routes", ~w(serving),
       extra([route(%{"serving" => false}), @route])},
      {"the answer too_large", ~w(too_large), fn _, _ -> [~s({"v":1,"error":"too_large"}\n)] end},
      {"the answer bad_request", ~w(error), fn _, _ -> [~s({"v":1,"error":"bad_request"}\n)] end},
      {"an error beside an answer", ~w(error), fn a, _ -> ok(Map.put(a, "error", "x")) end}
    ]
  end

  # What the loader refuses in a label (`is_ascii_label`, `is_ascii_fqdn`), in a
  # suffix and in a name under one. The rest of the name is in order.
  defp labels do
    bad = [
      {"an empty label at its start", ""},
      {"an empty label inside", "a..b"},
      {"a label of 64 bytes", String.duplicate("l", 64)},
      {"a second label of 64 bytes", "a." <> String.duplicate("l", 64)},
      {"a label that starts with a hyphen", "-a"},
      {"a label that ends in a hyphen", "a-"},
      {"a second label that starts with a hyphen", "a.-b"},
      {"a second label that ends in a hyphen", "a.b-"},
      {"a wildcard", "*"},
      {"an underscore", "a_b"}
    ]

    [
      {"an empty suffix", ~w(apex), fn a, _ -> ok(apex(a, "")) end},
      {"a suffix that ends in a dot", ~w(apex), fn a, _ -> ok(apex(a, "a.org.")) end}
    ] ++
      Enum.flat_map(bad, fn {what, label} ->
        [
          {"a suffix with #{what}", ~w(apex), fn a, _ -> ok(apex(a, label <> ".org")) end},
          {"a name with #{what}", ~w(host), rival(%{"fqdn" => label <> ".example.com"})}
        ]
      end)
  end

  defp duplicates(previous) do
    dirty =
      route(%{"backend" => previous <> ":9", "tcp" => %{"ip" => previous, "port" => 9}})

    [
      {"hosts twice, the clean list last", ~w(duplicate),
       fn a, _ -> twice(a, "applied", "hosts", &[&1 ++ [dirty], &1]) end},
      {"hosts twice, the clean list first", ~w(duplicate),
       fn a, _ -> twice(a, "applied", "hosts", &[&1, &1 ++ [dirty]]) end},
      {"applied twice", ~w(duplicate), fn a, _ -> ok(repeat(a, "applied", &[&1, &1])) end},
      {"v twice", ~w(duplicate), fn a, _ -> ok(repeat(a, "v", &[&1, &1])) end},
      {"a key twice in a declaration", ~w(duplicate),
       fn a, _ -> ok(first(a, "hosts", &repeat(&1, "backend", fn b -> [b, b] end))) end},
      {"a key twice in an endpoint", ~w(duplicate),
       fn a, _ ->
         ok(
           first(a, "hosts", fn host ->
             Map.update!(host, "tcp", &repeat(&1, "ip", fn ip -> [previous, ip] end))
           end)
         )
       end}
    ]
  end

  # What can only be sent, not encoded.
  defp framing do
    [
      {"a byte after the newline", ~w(trailing), fn a, _ -> [frame(a) <> " "] end},
      {"a second answer after the newline", ~w(trailing), fn a, _ -> [frame(a) <> frame(a)] end},
      {"a byte 200 ms after the newline", ~w(trailing),
       fn a, _ -> [frame(a), {:sleep, 200}, " "] end},
      {"no end of stream", ~w(deadline), fn a, _ -> [frame(a), :hang] end},
      {"no byte", ~w(deadline), fn _, _ -> [:hang] end},
      {"closed without a byte", ~w(truncated), fn _, _ -> [] end},
      {"8 MiB, no newline and no end of stream", ~w(frame),
       fn _, _ -> [String.duplicate(" ", @frame), :hang] end},
      {"no newline within 8 MiB", ~w(frame), fn _, _ -> [String.duplicate(" ", @frame + 1)] end},
      {"a newline just past 8 MiB", ~w(frame), fn a, _ -> [padded(a, @frame + 1)] end},
      {"a byte each 50 ms and no newline", ~w(deadline),
       fn _, _ -> Enum.flat_map(1..40, fn _ -> ["{", {:sleep, 50}] end) end},
      {"8 MiB of nested arrays", ~w(heap json),
       fn _, _ ->
         half = div(@frame, 2) - 1
         [String.duplicate("[", half) <> String.duplicate("]", half) <> "\n"]
       end},
      {"100,000 nested arrays in a complete line", ~w(json),
       fn _, _ ->
         [String.duplicate("[", 100_000) <> String.duplicate("]", 100_000) <> "\n"]
       end},
      {"truncated JSON", ~w(json), fn a, _ -> [String.slice(frame(a), 0, 60) <> "\n"] end},
      {"an answer that is a list", ~w(json), fn a, _ -> ok([a]) end}
    ]
  end

  @doc "The same instance and generation as `held`, with another digest."
  def contradiction do
    {"another digest for a generation already seen", ~w(contradiction),
     fn a, held ->
       a
       |> counts(held.generation)
       |> Map.put("instance", held.instance)
       |> put_in(["applied", "digest"], String.duplicate("0f", 32))
       |> ok()
     end}
  end

  @doc "Unusual, and answers. `{label, build}`; `build.(answer)` is an answer."
  def accepted do
    [
      {"an apex that falls through to sites",
       &first(&1, "apexes", fn apex -> Map.put(apex, "fallthrough", "sites") end)},
      {"a name of 507 bytes",
       fn a ->
         suffix = name(253)
         a |> apex(suffix) |> add([route(%{"fqdn" => name(253) <> "." <> suffix})])
       end},
      {"labels of 63 bytes, and hyphens inside a label",
       fn a ->
         label = String.duplicate("l", 63)
         suffix = label <> ".a--b.org"
         a |> apex(suffix) |> add([route(%{"fqdn" => "x-1.#{label}.#{suffix}"})])
       end},
      {"a route to port 0", &add(&1, [put_in(route()["tcp"]["port"], 0)])},
      {"a source of 2,000 bytes", &add(&1, [route(%{"source" => String.duplicate("s", 2_000)})])},
      {"an alias behind a route", &add(&1, [@route, %{@alias | "serving" => false}])},
      {"a lone alias", &add(&1, [@alias])},
      {"two equal routes", &add(&1, [@route, route(%{"serving" => false})])},
      {"a unix route", &add(&1, [unix(true)])},
      {"an address with a scope",
       &add(&1, [route(%{"tcp" => %{"ip" => "fe80::1", "port" => 80, "scope" => 2 ** 32 - 1}})])},
      {"the highest counts", &counts(&1, 2 ** 63 - 1)},
      {"ten thousand unknown keys", &unknown_keys/1}
    ]
  end

  defp unknown_keys(answer) do
    unknown = for n <- 1..5_000, into: %{}, do: {"later#{n}", %{"a" => [n, %{"b" => "c"}]}}
    more = for n <- 1..5_000, into: %{}, do: {"more#{n}", "text"}

    answer
    |> Map.merge(unknown)
    |> update_in(["applied"], &Map.merge(&1, more))
    |> add([route(%{"later" => %{"x" => 1}})])
  end

  # ── Parts ──────────────────────────────────────────────────────────────────

  defp ok(answer), do: [frame(answer)]

  @doc "An answer whose line is `size` bytes with its newline."
  def padded(answer, size) do
    empty = byte_size(frame(Map.put(answer, "pad", "")))
    frame(Map.put(answer, "pad", String.duplicate("p", size - empty)))
  end

  defp add(answer, hosts), do: update_in(answer["applied"]["hosts"], &(&1 ++ hosts))
  defp extra(hosts), do: fn answer, _ -> ok(add(answer, hosts)) end

  defp rival(changes) when is_map(changes), do: extra([route(changes)])
  defp rival(change), do: extra([change.(@route)])
  defp tcp(changes), do: rival(&update_in(&1["tcp"], fn tcp -> Map.merge(tcp, changes) end))

  defp unix(serving) do
    @route
    |> Map.delete("tcp")
    |> Map.merge(%{"unix" => "/run/a.sock", "backend" => "unix:/run/a.sock"})
    |> Map.put("serving", serving)
  end

  defp apex(answer, suffix) do
    update_in(answer["applied"]["apexes"], fn list ->
      list ++ [%{"suffix" => suffix, "fallthrough" => "none"}]
    end)
  end

  defp first(answer, list, change) do
    update_in(answer["applied"][list], fn [head | rest] -> [change.(head) | rest] end)
  end

  defp counts(answer, n) do
    answer
    |> Map.put("reload", %{"started" => n, "finished" => n, "rejected" => nil})
    |> put_in(["applied", "generation"], n)
  end

  # One more attempt than the generation, at rest.
  defp later(answer, rejected) do
    n = answer["reload"]["finished"] + 1
    Map.put(answer, "reload", %{"started" => n, "finished" => n, "rejected" => rejected})
  end

  defp refusal(attempt, kind \\ "parse"), do: %{"attempt" => attempt, "kind" => kind}

  defp kind(word),
    do: fn a, _ -> ok(later(a, refusal(a["reload"]["finished"] + 1, word))) end

  defp twice(answer, object, key, values),
    do: ok(Map.update!(answer, object, &repeat(&1, key, values)))

  # The same key more than once. A map cannot say that.
  defp repeat(map, key, values) do
    {value, rest} = Map.pop!(map, key)
    Jason.OrderedObject.new(Map.to_list(rest) ++ Enum.map(values.(value), &{key, &1}))
  end

  defp name(size) do
    "a"
    |> String.duplicate(size)
    |> String.to_charlist()
    |> Enum.with_index(1)
    |> Enum.map(fn {c, at} -> if rem(at, 60) == 0 and at != size, do: ?., else: c end)
    |> List.to_string()
  end
end
