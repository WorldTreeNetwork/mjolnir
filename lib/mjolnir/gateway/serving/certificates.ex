defmodule Mjolnir.Gateway.Serving.Certificates do
  @moduledoc """
  What a reply to the `certificates` operation must be, and what is asked of it.

  It runs inside the bounded process of `Mjolnir.Gateway.Serving.ask/2` and
  opens nothing. `check/2` takes a reply whole or not at all. `answer/3` gives a
  small result whose strings are copies, so the reply can be freed.

  Questions:

    * `requests: true` — the report about the requests file, with the instance
      and the number of attempts
    * `host: name` — the one host that the request named
    * `names: names` — for each, its stored certificate, its declaration, the
      state of an entry that a request declares, and whether it is served
    * `outranked: names` — those that something else than a request declares
  """

  import Mjolnir.Gateway.Serving,
    only: [
      decode: 1,
      unique_keys: 1,
      object: 2,
      fetch: 2,
      fetch_object: 2,
      version: 1,
      hex: 4,
      count: 2,
      collect: 2,
      hostname?: 2
    ]

  @sources ~w(cert stored combined static)
  @authorities ~w(dns-01 http-01 request manual)
  @producers @authorities ++ ~w(unknown adopted)
  @issuers ~w(dns-01 http-01 manual)
  @declarers ~w(pin cert domain request)
  @states ~w(ok due running waiting deferred held blocked transfer_pending zone_not_visible
             no_token local_retry reserved manual)
  @attempt_states ~w(running stored failed superseded)
  @attempt_kinds ~w(validation rate_limited rejected_name ca_error ca_unreachable timeout dns
                    store internal)
  @account_kinds ~w(rate_limited ca_error ca_unreachable timeout internal)
  @read_kinds ~w(io not_regular too_large parse version)
  @names_max 100
  @certificates_max 4_096
  @wanted_max 2_048
  # The last second of the year 9999, which is also the last a certificate has.
  @date_max 253_402_300_799

  @doc "Check a reply. `host` is the name the request gave, or nil."
  @spec check(binary(), String.t() | nil) ::
          {:ok, map()} | :bad_request | {:unavailable, String.t()}
  def check(line, host) do
    with {:ok, decoded} <- decode(line),
         :ok <- unique_keys(decoded),
         {:ok, reply} <- object(decoded, "json"),
         :ok <- no_error(reply),
         :ok <- version(reply),
         {:ok, instance} <- hex(reply, "instance", 32, "type"),
         {:ok, tls} <- listeners(reply),
         {:ok, requests} <- requests(reply),
         {:ok, seq} <- issuer(reply),
         {:ok, certificates} <- list(reply, "certificates", @certificates_max, &certificate/1),
         :ok <- one_selected(certificates),
         {:ok, wanted} <- list(reply, "wanted", @wanted_max, &wanted/1),
         :ok <- one_entry(wanted),
         {:ok, asked} <- host(reply, host, tls) do
      {:ok,
       %{
         instance: instance,
         tls: tls,
         requests: requests,
         attempt_seq: seq,
         certificates: certificates,
         wanted: Map.new(wanted, &{&1.name, &1}),
         host: asked
       }}
    end
  end

  defp no_error(%{"v" => 1, "error" => "bad_request"}), do: :bad_request
  defp no_error(%{"error" => "too_large"}), do: {:unavailable, "too_large"}
  defp no_error(%{"error" => _}), do: {:unavailable, "error"}
  defp no_error(_), do: :ok

  defp listeners(reply) do
    with {:ok, listeners} <- fetch_object(reply, "listeners"),
         {:ok, tls} <- bool(listeners, "tls"),
         {:ok, _} <- bool(listeners, "quic"),
         do: {:ok, tls}
  end

  defp requests(reply) do
    with {:ok, report} <- fetch_object(reply, "requests"),
         {:ok, in_force} <- fetch_object(report, "in_force"),
         {:ok, source} <- word(in_force, "source", ~w(file missing none)),
         {:ok, sha256} <- digest_when(in_force, source == "file"),
         :ok <- counts(in_force, source),
         {:ok, last} <- fetch_object(report, "last_read"),
         {:ok, result} <- word(last, "result", ~w(accepted missing refused)),
         {:ok, kind} <- word_when(last, "kind", @read_kinds, result == "refused"),
         {:ok, _} <- digest_when(last, kind in ~w(parse version)) do
      {:ok, %{source: source, sha256: sha256, last_read: result, last_kind: kind}}
    end
  end

  # A list that came from no file has no rows to count.
  defp counts(in_force, source) do
    all(~w(count skipped over_limit), fn key ->
      case {source, in_force[key]} do
        {"file", _} -> count(in_force, key)
        {_, nil} -> {:ok, nil}
        _ -> count(in_force, key)
      end
    end)
  end

  defp issuer(reply) do
    with {:ok, issuer} <- fetch_object(reply, "issuer"),
         {:ok, seq} <- count(issuer, "attempt_seq"),
         {:ok, account} <- fetch_object(issuer, "account"),
         {:ok, state} <- word(account, "state", ~w(ok waiting)),
         {:ok, _} <- word_when(account, "kind", @account_kinds, state == "waiting"),
         {:ok, _} <- count_or_nil(account, "until_unix"),
         {:ok, first} <- fetch_object(issuer, "first_issue"),
         {:ok, _} <- count(first, "used"),
         {:ok, _} <- count(first, "limit"),
         {:ok, _} <- count_or_nil(first, "next_place_unix"),
         do: {:ok, seq}
  end

  defp certificate(value) do
    with {:ok, entry} <- object(value, "type"),
         {:ok, source} <- word(entry, "source", @sources),
         {:ok, host} <- host_of(entry, source in ~w(cert stored)),
         {:ok, names} <- names(entry),
         {:ok, _} <- bool(entry, "more_names"),
         {:ok, selected} <- selected(entry, host),
         stored? = source == "stored",
         {:ok, _} <- record(entry, "authority", @authorities, stored?),
         {:ok, _} <- record(entry, "produced_by", @producers, stored?),
         {:ok, _} <- date(entry, "not_before"),
         {:ok, not_after} <- date(entry, "not_after"),
         {:ok, _} <- hex(entry, "sha256", 64, "digest"),
         {:ok, dn} <- issuer_dn(entry) do
      {:ok,
       %{
         host: host,
         names: names,
         source: source,
         selected: selected,
         not_after: not_after,
         issuer_dn: dn
       }}
    end
  end

  defp host_of(entry, true), do: name(entry, "host")
  defp host_of(entry, false), do: null(entry, "host", "host")

  defp names(entry) do
    case fetch(entry, "names") do
      {:ok, names} when is_list(names) and length(names) <= @names_max ->
        if Enum.all?(names, &name?/1), do: {:ok, names}, else: {:unavailable, "name"}

      {:ok, names} when is_list(names) ->
        {:unavailable, "count"}

      {:ok, _} ->
        {:unavailable, "type"}

      unavailable ->
        unavailable
    end
  end

  defp selected(entry, nil), do: null(entry, "selected", "selected")
  defp selected(entry, _host), do: bool(entry, "selected")

  # The two records of the store. One that cannot be read is null.
  defp record(entry, key, words, true), do: word_or_nil(entry, key, words)
  defp record(entry, key, _words, false), do: null(entry, key, "word")

  defp issuer_dn(entry) do
    case fetch(entry, "issuer_dn") do
      {:ok, dn} when is_binary(dn) ->
        if byte_size(dn) <= 255 and dn =~ ~r/\A[\x20-\x7e]*\z/,
          do: {:ok, dn},
          else: {:unavailable, "name"}

      {:ok, _} ->
        {:unavailable, "type"}

      unavailable ->
        unavailable
    end
  end

  defp one_selected(certificates) do
    hosts = for %{selected: true, host: host} <- certificates, do: host
    if Enum.uniq(hosts) == hosts, do: :ok, else: {:unavailable, "selected"}
  end

  defp one_entry(wanted) do
    names = Enum.map(wanted, & &1.name)
    if Enum.uniq(names) == names, do: :ok, else: {:unavailable, "duplicate"}
  end

  defp wanted(value) do
    with {:ok, entry} <- object(value, "type"),
         {:ok, name} <- name(entry, "name"),
         {:ok, declared} <- declaration(entry),
         {:ok, _} <- word_or_nil(entry, "authority", @authorities),
         {:ok, state} <- word(entry, "state", @states),
         {:ok, _} <- count_or_nil(entry, "next_permitted_unix"),
         {:ok, attempt} <- fetch(entry, "last_attempt"),
         {:ok, attempt} <- attempt(attempt) do
      {:ok, %{name: name, declared: declared, state: state, attempt: attempt}}
    end
  end

  # Null for a name that is reserved without an issuer.
  defp declaration(entry) do
    with {:ok, issuer} <- word_or_nil(entry, "issuer", @issuers),
         {:ok, by} <- word(entry, "declared_by", @declarers),
         do: {:ok, %{issuer: issuer, declared_by: by}}
  end

  defp attempt(nil), do: {:ok, nil}

  defp attempt(value) do
    with {:ok, attempt} <- object(value, "type"),
         {:ok, seq} <- count_or_nil(attempt, "seq"),
         {:ok, state} <- word(attempt, "state", @attempt_states),
         {:ok, kind} <- word_when(attempt, "kind", @attempt_kinds, state == "failed"),
         {:ok, _} <- count_or_nil(attempt, "ended_unix") do
      if seq == nil and state != "failed",
        do: {:unavailable, "count"},
        else: {:ok, %{seq: seq, state: state, kind: kind}}
    end
  end

  defp host(_reply, nil, _tls), do: {:ok, nil}

  defp host(reply, asked, tls) do
    with {:ok, host} <- fetch_object(reply, "host"),
         {:ok, ^asked} <- name(host, "name"),
         {:ok, directory} <- bool(host, "directory"),
         {:ok, declared} <- fetch(host, "declared"),
         {:ok, declared} <- declared(declared),
         {:ok, covered} <- bool(host, "covered"),
         {:ok, exact} <- bool(host, "exact"),
         {:ok, served} <- fetch(host, "served"),
         {:ok, served} <- served(served) do
      if (covered or exact) and (served == nil or not tls) do
        {:unavailable, "contradiction"}
      else
        {:ok,
         %{
           name: asked,
           directory: directory,
           declared: declared,
           covered: covered,
           exact: exact,
           served: served
         }}
      end
    else
      {:ok, _another} -> {:unavailable, "host"}
      unavailable -> unavailable
    end
  end

  defp declared(nil), do: {:ok, nil}
  defp declared(value), do: with({:ok, entry} <- object(value, "type"), do: declaration(entry))

  defp served(nil), do: {:ok, nil}

  defp served(value) do
    with {:ok, served} <- object(value, "type"),
         {:ok, source} <- word(served, "source", @sources),
         {:ok, _} <- host_of(served, source in ~w(cert stored)),
         {:ok, not_after} <- date(served, "not_after"),
         {:ok, sha256} <- hex(served, "sha256", 64, "digest"),
         do: {:ok, %{not_after: not_after, sha256: sha256}}
  end

  # ── Fields ─────────────────────────────────────────────────────────────────

  defp list(reply, key, max, fun) do
    case fetch(reply, key) do
      {:ok, list} when is_list(list) and length(list) <= max -> collect(list, fun)
      {:ok, list} when is_list(list) -> {:unavailable, "count"}
      {:ok, _} -> {:unavailable, "type"}
      unavailable -> unavailable
    end
  end

  defp all(keys, fun) do
    Enum.find_value(keys, :ok, fn key ->
      with {:ok, _} <- fun.(key), do: nil
    end)
  end

  defp bool(map, key) do
    case fetch(map, key) do
      {:ok, value} when is_boolean(value) -> {:ok, value}
      {:ok, _} -> {:unavailable, "type"}
      unavailable -> unavailable
    end
  end

  defp word(map, key, words) do
    with {:ok, value} <- fetch(map, key) do
      if value in words, do: {:ok, value}, else: {:unavailable, "word"}
    end
  end

  defp word_or_nil(map, key, words) do
    with {:ok, value} <- fetch(map, key) do
      if value == nil or value in words, do: {:ok, value}, else: {:unavailable, "word"}
    end
  end

  # A word exactly when there is something to name.
  defp word_when(map, key, words, true), do: word(map, key, words)
  defp word_when(map, key, _words, false), do: null(map, key, "word")

  defp digest_when(map, true), do: hex(map, "sha256", 64, "digest")
  defp digest_when(map, false), do: null(map, "sha256", "digest")

  defp null(map, key, word) do
    case fetch(map, key) do
      {:ok, nil} -> {:ok, nil}
      {:ok, _} -> {:unavailable, word}
      unavailable -> unavailable
    end
  end

  defp count_or_nil(map, key) do
    case fetch(map, key) do
      {:ok, nil} -> {:ok, nil}
      {:ok, _} -> count(map, key)
      unavailable -> unavailable
    end
  end

  # A date the API cannot print is not one it can report.
  defp date(map, key) do
    with {:ok, unix} <- count(map, key) do
      if unix <= @date_max, do: {:ok, unix}, else: {:unavailable, "date"}
    end
  end

  defp name(map, key) do
    with {:ok, value} <- fetch(map, key) do
      if name?(value), do: {:ok, value}, else: {:unavailable, "name"}
    end
  end

  defp name?("*." <> rest = name), do: byte_size(name) <= 253 and hostname?(rest, 251)
  defp name?(name), do: hostname?(name, 253)

  # ── The questions ──────────────────────────────────────────────────────────

  @doc "Answer one question about a checked reply."
  @spec answer(map(), atom(), term()) :: term()
  def answer(view, :requests, _) do
    view.requests
    |> Map.merge(%{instance: view.instance, attempt_seq: view.attempt_seq})
    |> own()
  end

  def answer(%{host: %{name: name}} = view, :host, name) do
    view.host
    |> Map.merge(%{
      instance: view.instance,
      attempt_seq: view.attempt_seq,
      last_attempt: view.wanted[name] && view.wanted[name].attempt
    })
    |> own()
  end

  def answer(view, :names, names) do
    by_host = Enum.group_by(view.certificates, & &1.host)

    Map.new(names, fn name ->
      entry = view.wanted[name]

      stored =
        Enum.find_value(Map.get(by_host, name, []), fn c ->
          c.source == "stored" && Map.take(c, [:names, :not_after, :issuer_dn])
        end)

      {name,
       own(%{
         stored: stored,
         declared: entry && entry.declared,
         requested: if(by_request?(entry), do: entry.state),
         cert_state: cert_state(view.tls, name, by_host)
       })}
    end)
  end

  def answer(view, :outranked, names) do
    for name <- names,
        entry = view.wanted[name],
        not by_request?(entry),
        do: :binary.copy(name)
  end

  defp by_request?(%{declared: %{declared_by: "request"}}), do: true
  defp by_request?(_), do: false

  # The listener's order: the exact entries of the name, then a stored wildcard
  # over it, then the previous combined certificate. Whether that last one is
  # usable is not in an answer that names no host.
  defp cert_state(false, _name, _by_host), do: "absent"

  defp cert_state(true, name, by_host) do
    wildcard = wildcard(name)

    selected? = fn host, sources ->
      Enum.any?(Map.get(by_host, host, []), &(&1.selected == true and &1.source in sources))
    end

    cond do
      selected?.(name, ~w(cert stored)) ->
        "served"

      selected?.(wildcard, ~w(stored)) ->
        "served"

      Enum.any?(Map.get(by_host, nil, []), fn c ->
        c.source == "combined" and (name in c.names or wildcard in c.names)
      end) ->
        "unknown"

      true ->
        "absent"
    end
  end

  defp wildcard(name) do
    case String.split(name, ".", parts: 2) do
      [_label, parent] -> "*." <> parent
      _ -> "*." <> name
    end
  end

  # The strings of a decoded reply are references into the frame.
  defp own(value) when is_binary(value), do: :binary.copy(value)
  defp own(value) when is_list(value), do: Enum.map(value, &own/1)
  defp own(value) when is_map(value), do: Map.new(value, fn {k, v} -> {k, own(v)} end)
  defp own(value), do: value
end
