defmodule Mjolnir.Test.CertSim do
  @moduledoc """
  The certificate side of a gateway that is not one, for the tests of
  `add-one-certificate-store`. The route side is `Mjolnir.Test.GatewaySim`.

  It reads the real requests file, and only when a reload reaches it, and it
  answers the `certificates` operation behind the `:serving` seam of
  `Mjolnir.Gateway.Serving` with a whole reply. The checks and the questions of
  the client run on it as they do on a real one.

  `reloads: :auto` loads on every signal, `:dropped` loses them, `:refused`
  keeps the list in force and reports a refused read. `answer:` replaces the
  reply: `:absent`, `:foreign` (a peer outside the unit), `:broken`,
  `:bad_request`, `:slow`, or a function of the reply.

  Its issuer orders a requested name when a load brings it into the list, and
  notes `{:order, name}`.
  """

  use Agent

  import ExUnit.Callbacks, only: [on_exit: 1, start_supervised!: 1, stop_supervised!: 1]

  alias Mjolnir.Gateway.{CertRequests, CertSupervisor}

  @peer 4242
  @expiry 1_805_776_000

  defstruct [:pid, :dir, :path]

  def start!(opts \\ []) do
    dir = Path.join(System.tmp_dir!(), "mj-certs-#{Mjolnir.VmId.generate()}")
    File.mkdir_p!(dir)
    on_exit(fn -> File.rm_rf!(dir) end)

    state =
      Map.merge(
        %{
          path: Path.join(dir, "cert-requests.json"),
          instance: hex(32),
          seq: 0,
          tls: true,
          source: "none",
          sha256: nil,
          names: [],
          last: {"missing", nil},
          reloads: :auto,
          answer: nil,
          # Declared by the base configuration, `%{name => {issuer, declared_by}}`.
          base: %{},
          # The issuer's word and the last attempt of a name.
          states: %{},
          attempts: %{},
          # Turns that go on for a name nothing declares any more: the name, or
          # `{name, declared_by}` for one that a request did not declare last.
          running: [],
          # Names with a stored bundle, and names with an empty directory.
          stored: %{},
          directories: [],
          blocks: %{},
          combined: [],
          # The stored name whose certificate is given for a name nothing covers.
          default: nil,
          before_answer: nil,
          events: []
        },
        Map.new(opts)
      )

    {:ok, pid} = Agent.start_link(fn -> state end)
    sim = %__MODULE__{pid: pid, dir: dir, path: state.path}
    unless opts[:unread], do: load(sim)
    sim
  end

  def hex(size), do: Base.encode16(:crypto.strong_rand_bytes(div(size, 2)), case: :lower)
  def expiry, do: @expiry

  def set(sim, changes), do: Agent.update(sim.pid, &Map.merge(&1, Map.new(changes)))
  def get(sim, key), do: Agent.get(sim.pid, &Map.fetch!(&1, key))
  def events(sim), do: Agent.get(sim.pid, &Enum.reverse(&1.events))
  def clear(sim), do: set(sim, events: [])
  def count(sim, kind), do: Enum.count(events(sim), &(&1 == kind or elem_of(&1) == kind))
  defp elem_of(event) when is_tuple(event), do: elem(event, 0)
  defp elem_of(_), do: nil
  defp note(sim, event), do: Agent.update(sim.pid, &%{&1 | events: [event | &1.events]})

  @doc "Store a certificate for `name`, as the issuer does: no reload."
  def store(sim, name) do
    Agent.update(sim.pid, fn s ->
      seq = s.seq + 1

      %{
        s
        | stored: Map.put(s.stored, name, @expiry),
          seq: seq,
          attempts: Map.put(s.attempts, name, attempt(seq, "stored", nil))
      }
    end)
  end

  @doc "A failed attempt for `name` that starts now."
  def fail(sim, name, kind) do
    Agent.update(sim.pid, fn s ->
      seq = s.seq + 1
      %{s | seq: seq, attempts: Map.put(s.attempts, name, attempt(seq, "failed", kind))}
    end)
  end

  def attempt(seq, state, kind),
    do: %{"seq" => seq, "state" => state, "kind" => kind, "ended_unix" => 1_798_000_100}

  @doc "A SIGHUP that arrives."
  def signal(sim) do
    note(sim, :reload)

    case get(sim, :reloads) do
      :auto -> load(sim)
      :refused -> set(sim, last: {"refused", "io"})
      :dropped -> :ok
    end

    :ok
  end

  @doc "Read the file and put it in force."
  def load(sim) do
    case File.read(sim.path) do
      {:ok, bytes} ->
        hold(sim, bytes)

      {:error, :enoent} ->
        set(sim, source: "missing", sha256: nil, names: [], last: {"missing", nil})
    end
  end

  @doc "Put `bytes` in force, wherever they come from."
  def hold(sim, bytes) do
    names = Enum.map(Jason.decode!(bytes)["names"], & &1["name"])
    for name <- names -- get(sim, :names), do: note(sim, {:order, name})
    set(sim, source: "file", sha256: digest(bytes), names: names, last: {"accepted", nil})
  end

  def digest(bytes), do: :crypto.hash(:sha256, bytes) |> Base.encode16(case: :lower)

  # ── The controller's process ───────────────────────────────────────────────

  @doc """
  Take the place of the controller's own process for this test. That one is
  dormant, and it is put back.
  """
  def take_over! do
    # The controller does not wait for it, so the first test can be here first.
    await_child!(200)
    :ok = Supervisor.terminate_child(CertSupervisor, CertRequests)
    CertRequests.forget()

    on_exit(fn ->
      CertRequests.forget()
      {:ok, _} = Supervisor.restart_child(CertSupervisor, CertRequests)
    end)
  end

  defp await_child!(left) when left > 0 do
    unless List.keymember?(Supervisor.which_children(CertSupervisor), CertRequests, 0) do
      Process.sleep(25)
      await_child!(left - 1)
    end
  end

  @doc """
  Start the supervisor for a process that does not come up, and wait for its end.
  The caller traps exits.
  """
  def start_in_vain!(options) do
    {:ok, pid} = CertSupervisor.start_link([name: nil] ++ options)

    receive do
      {:EXIT, ^pid, :shutdown} -> :ok
    after
      5_000 -> raise "the supervisor stands without its process"
    end
  end

  @doc "Start it against `sim`. Without `timers: true` it observes when asked."
  def start_requests!(sim, allow, opts \\ []) do
    start_supervised!({CertRequests, options(sim, allow, opts)})
  end

  def options(sim, allow, opts \\ []) do
    {fs, opts} = Keyword.pop(opts, :fs, [])

    Keyword.merge(
      [
        allow: allow,
        path: sim.path,
        serving: serving(sim),
        reload: fn -> signal(sim) end,
        timers: false,
        fs: Keyword.merge([chown: fn _, 0, 988 -> :ok end], fs)
      ],
      opts
    )
  end

  @doc "The value in force, or nil."
  def value, do: (key = CertRequests.in_force()) && :persistent_term.get(key)

  @doc "Put what `fun` makes of the value in force in its place."
  def rewrite!(fun), do: :persistent_term.put(CertRequests.in_force(), fun.(value()))

  @doc "A restart of the controller: nothing published survives it."
  def restart_requests!(sim, allow, opts \\ []) do
    stop_supervised!(CertRequests)
    CertRequests.forget()
    start_requests!(sim, allow, opts)
  end

  @doc "A clock that only the test moves: `{read, advance}`."
  def clock do
    ref = :atomics.new(1, signed: true)
    {fn -> :atomics.get(ref, 1) end, fn ms -> :atomics.add(ref, 1, ms) end}
  end

  @doc "The names in the file on disk."
  def on_disk(sim) do
    case File.read(sim.path) do
      {:ok, bytes} -> Enum.map(Jason.decode!(bytes)["names"], & &1["name"])
      _ -> nil
    end
  end

  # ── The seam ───────────────────────────────────────────────────────────────

  @doc "Options of `Serving.ask/2`."
  def serving(sim), do: [serving: &serve(sim, &1), unit_pids: fn -> {:ok, [@peer]} end]

  defp serve(sim, :lstat), do: if(get(sim, :answer) == :absent, do: :absent, else: :socket)

  defp serve(sim, {:certificates, host, _pids}) do
    if hook = get(sim, :before_answer), do: hook.(host)
    note(sim, {:ask, host})

    case get(sim, :answer) do
      nil -> {:ok, frame(reply(sim, host)), @peer}
      fun when is_function(fun, 1) -> {:ok, frame(fun.(reply(sim, host))), @peer}
      :foreign -> {:ok, frame(reply(sim, host)), @peer + 1}
      :broken -> {:ok, frame(%{reply(sim, host) | "instance" => 7}), @peer}
      :bad_request -> {:ok, frame(%{"v" => 1, "error" => "bad_request"}), @peer}
      :slow -> Process.sleep(:infinity)
    end
  end

  def frame(reply), do: Jason.encode!(reply) <> "\n"

  # ── The reply ──────────────────────────────────────────────────────────────

  @doc "The reply to a request for `host`, or for the whole catalog."
  def reply(%__MODULE__{} = sim, host), do: Agent.get(sim.pid, &reply(&1, host))

  def reply(s, host) do
    {result, kind} = s.last
    counts = if s.source == "file", do: length(s.names)
    zero = if s.source == "file", do: 0

    %{
      "v" => 1,
      "instance" => s.instance,
      "listeners" => %{"tls" => s.tls, "quic" => false},
      "requests" => %{
        "in_force" => %{
          "source" => s.source,
          "sha256" => s.sha256,
          "count" => counts,
          "skipped" => zero,
          "over_limit" => zero
        },
        "last_read" => %{"result" => result, "kind" => kind, "sha256" => nil}
      },
      "issuer" => %{
        "attempt_seq" => s.seq,
        "account" => %{"state" => "ok", "until_unix" => nil, "kind" => nil},
        "first_issue" => %{"used" => 0, "limit" => 10, "next_place_unix" => nil}
      },
      "certificates" => for(c <- certificates(s), host in [nil, c["host"]], do: c),
      "wanted" => for(w <- wanted(s), host in [nil, w["name"]], do: w)
    }
    |> Map.merge(if host, do: %{"host" => host(s, host)}, else: %{})
  end

  defp certificates(s) do
    for({name, until} <- s.blocks, do: certificate(name, "cert", until, true)) ++
      for(
        {name, until} <- s.stored,
        do: certificate(name, "stored", until, not is_map_key(s.blocks, name))
      ) ++
      for(
        names <- s.combined,
        do: %{certificate(nil, "combined", @expiry, nil) | "names" => names}
      )
  end

  # What the listener gives for `name`, and whether that covers it.
  defp picked(%{tls: false}, _name), do: nil

  defp picked(s, name) do
    [_label, parent] = String.split(name, ".", parts: 2)
    wildcard = "*." <> parent

    cond do
      until = s.blocks[name] -> {name, "cert", until, true}
      until = s.stored[name] -> {name, "stored", until, true}
      until = s.stored[wildcard] -> {wildcard, "stored", until, true}
      Enum.any?(s.combined, &(name in &1)) -> {nil, "combined", @expiry, true}
      s.default -> {s.default, "stored", s.stored[s.default], false}
      true -> nil
    end
  end

  def certificate(name, source, until, selected) do
    record = if source == "stored", do: "request"

    %{
      "host" => name,
      "names" => List.wrap(name),
      "more_names" => false,
      "source" => source,
      "selected" => selected,
      "authority" => record,
      "produced_by" => record,
      "not_before" => max(until - 90 * 86_400, 0),
      "not_after" => until,
      "sha256" => digest("#{name} #{source}"),
      "issuer_dn" => "C=US, O=Let's Encrypt, CN=R11"
    }
  end

  # The base configuration outranks a request.
  defp wanted(s) do
    declared = for {name, {issuer, by}} <- s.base, do: entry(s, name, issuer, by)

    requested =
      for name <- s.names, not is_map_key(s.base, name), do: entry(s, name, "http-01", "request")

    left =
      for turn <- s.running,
          {name, by} = if(is_binary(turn), do: {turn, "request"}, else: turn),
          name not in s.names and not is_map_key(s.base, name),
          do: %{entry(s, name, "http-01", by) | "state" => "running"}

    declared ++ requested ++ left
  end

  defp entry(s, name, issuer, by) do
    %{
      "name" => name,
      "issuer" => issuer,
      "declared_by" => by,
      "authority" => if(is_map_key(s.stored, name), do: "request"),
      "state" => Map.get(s.states, name, if(is_map_key(s.stored, name), do: "ok", else: "due")),
      "next_permitted_unix" => nil,
      "last_attempt" => s.attempts[name]
    }
  end

  @doc "The entry of a requested name, as a list."
  def wanted_of(name),
    do: [entry(%{stored: %{}, states: %{}, attempts: %{}}, name, "http-01", "request")]

  defp host(s, name) do
    served = picked(s, name)
    entry = Enum.find(wanted(s), &(&1["name"] == name))

    %{
      "name" => name,
      "directory" => is_map_key(s.stored, name) or name in s.directories,
      "declared" => entry && Map.take(entry, ~w(issuer declared_by)),
      "covered" => match?({_, _, _, true}, served),
      "exact" => match?({^name, _, _, _}, served),
      "served" =>
        with {host, source, until, _} <- served do
          %{
            "host" => host,
            "source" => source,
            "not_after" => until,
            "sha256" => digest("#{host} #{source}")
          }
        end
    }
  end
end
