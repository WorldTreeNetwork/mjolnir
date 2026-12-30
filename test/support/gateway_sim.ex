defmodule Mjolnir.Test.GatewaySim do
  @moduledoc """
  A gateway that is not one, for the tests of `add-gateway-serving-query`.

  It reads real files: `gateway.toml` and `gateway.d/*.toml` under `dir`, with
  `[[domain]]`, `[[route]]` and `[[alias]]` blocks of plain strings. It keeps a
  live table and a digest, and those change only when a reload is delivered and
  has finished. Saving, moving or deleting a file changes nothing that is live.

  It stands behind the seams of `Mjolnir.Gateway.Publisher` (`opts/1`), and it
  can answer on a real unix socket (`listen/1`).

  A reload has the two steps of the real one: `begin/1` raises the count of
  started attempts and reads the files, `finish/1` swaps the table in or
  refuses. With `reloads: :auto` a signal runs both, with `:held` it waits for
  the test, with `:dropped` it is lost.
  """

  use Agent

  @peer 4242

  defstruct [:pid, :dir, :path]

  @doc """
  Files are created with one apex, `example.com`, unless `base:` is given, and
  the gateway starts on them at generation 0.
  """
  def start!(dir, opts \\ []) do
    File.mkdir_p!(Path.join(dir, "gateway.d"))
    File.write!(Path.join(dir, "gateway.toml"), Keyword.get(opts, :base, domain("example.com")))

    state = %{
      dir: dir,
      instance: instance(),
      started: 0,
      finished: 0,
      generation: 0,
      rejected: nil,
      live: nil,
      loading: nil,
      reloads: Keyword.get(opts, :reloads, :auto),
      socket: Keyword.get(opts, :socket, :socket),
      marker: Keyword.get(opts, :marker, :prompt),
      # The check of a gateway binary older than the typed endpoint.
      untyped: Keyword.get(opts, :untyped, false),
      applied: nil,
      phase: :publication,
      hooks: %{},
      counts: %{},
      events: []
    }

    {:ok, pid} = Agent.start_link(fn -> state end)
    sim = %__MODULE__{pid: pid, dir: dir, path: Path.join(dir, "gateway.d/apps.toml")}
    {:ok, live} = read(dir, nil)
    update(sim, &%{&1 | live: live, applied: live.digest})
    sim
  end

  def instance, do: Base.encode16(:crypto.strong_rand_bytes(16), case: :lower)

  # ── Files ──────────────────────────────────────────────────────────────────

  def domain(suffix, fallthrough \\ "none"),
    do: ~s([[domain]]\nsuffix = "#{suffix}"\nfallthrough = "#{fallthrough}"\n)

  def route(fqdn, backend), do: declaration("route", fqdn, "backend", backend)
  def alias_of(fqdn, node), do: declaration("alias", fqdn, "node", node)

  defp declaration(kind, fqdn, key, value) do
    [sub, apex] = String.split(fqdn, ".", parts: 2)
    ~s([[#{kind}]]\napex = "#{apex}"\nsubdomain = "#{sub}"\n#{key} = "#{value}"\n)
  end

  def save!(sim, name, text), do: File.write!(Path.join(sim.dir, name), text)
  def append!(sim, name, text), do: File.write!(Path.join(sim.dir, name), text, [:append])
  def remove!(sim, name), do: File.rm!(Path.join(sim.dir, name))

  # ── Control ────────────────────────────────────────────────────────────────

  def set(sim, changes), do: update(sim, &Map.merge(&1, Map.new(changes)))
  def get(sim, key), do: Agent.get(sim.pid, &Map.fetch!(&1, key))
  def head(sim), do: Agent.get(sim.pid, &head_of/1)

  @doc """
  Run `fun` at a named point, in the process that got there:
  `:check` with `{call, ordinal, body}`, after the files were read, returns the
  result of the check; `:ask` with the ordinal, before the answer is taken,
  returns `:answer`, or a frame or script that is sent instead.
  """
  def hook(sim, point, fun), do: update(sim, &put_in(&1.hooks[point], fun))

  @doc "What was called, in order. `:clear` first forgets it."
  def events(sim), do: Agent.get(sim.pid, &Enum.reverse(&1.events))
  def clear(sim), do: update(sim, &%{&1 | events: [], counts: %{}})
  def count(sim, kind), do: Enum.count(events(sim), &(elem(&1, 0) == kind))

  @doc "A SIGHUP, from anyone."
  def signal(sim) do
    case get(sim, :reloads) do
      :auto ->
        begin(sim)
        finish(sim)

      _ ->
        :ok
    end
  end

  def begin(sim) do
    loaded = read(sim.dir, nil)
    update(sim, &%{&1 | started: &1.started + 1, loading: loaded})
  end

  def finish(sim) do
    update(sim, fn state ->
      ended = %{state | finished: state.started, loading: nil}

      case state.loading do
        {:ok, loaded} ->
          applied = if state.marker == :prompt, do: loaded.digest, else: state.applied

          %{
            ended
            | live: loaded,
              generation: state.started,
              rejected: nil,
              applied: applied
          }

        {:refused, kind} ->
          %{ended | rejected: %{"attempt" => state.started, "kind" => kind}}
      end
    end)
  end

  @doc "Write `applied-config` for the live table, which a `marker:` had held back."
  def write_marker(sim) do
    update(sim, &%{&1 | marker: :prompt, applied: &1.live.digest})
    record(sim, :marker_written, System.monotonic_time(:millisecond))
  end

  @doc "Another process of the unit, started on the files as they are now."
  def restart(sim, live \\ nil) do
    {:ok, loaded} = if live, do: {:ok, live}, else: read(sim.dir, nil)

    update(
      sim,
      &%{
        &1
        | instance: instance(),
          started: 0,
          finished: 0,
          generation: 0,
          rejected: nil,
          loading: nil,
          live: loaded
      }
    )
  end

  # ── The seams ──────────────────────────────────────────────────────────────

  @doc """
  Nothing at the path of the socket, for every caller in the test that does not
  bring a seam of its own: the inference path, chosen by the seam and not by a
  file that happens to be missing.
  """
  def absent! do
    # Anything but the look at the path raises, which is never an absence.
    Application.put_env(:mjolnir, :gateway_serving, fn :lstat -> :absent end)
    ExUnit.Callbacks.on_exit(fn -> Application.delete_env(:mjolnir, :gateway_serving) end)
  end

  @doc "Options for `Publisher.render/1` and the reconciler's `render_opts`."
  def opts(sim) do
    [
      path: sim.path,
      check: &check(sim, &1),
      reload: fn -> reload(sim) end,
      read_applied: fn ->
        record(sim, :marker, nil)
        read_marker(sim)
      end,
      read_generated: fn path ->
        read = File.read(path)
        record(sim, :generated, read)
        read
      end,
      confirm_poll: 5,
      budget: 1_000
    ] ++ serving(sim)
  end

  @doc "The socket's seams alone, for the publisher and for a deploy's ops."
  def serving(sim) do
    [serving: &serve(sim, &1), unit_pids: fn -> {:ok, [@peer]} end]
  end

  @doc "The controller's reload command, which is a signal that is recorded."
  def reload(sim) do
    record(sim, :reload, nil)
    signal(sim)
  end

  def check(sim, call) do
    n = record(sim, :check, call)
    result = look(sim, call, n)

    case Agent.get(sim.pid, & &1.hooks[:check]) do
      nil -> result
      fun -> fun.({call, n, result})
    end
  end

  @doc "What a check says, without being one that is recorded."
  def look(sim, call, n \\ 0) do
    fields = ~w(fqdn kind source backend) ++ if get(sim, :untyped), do: [], else: ~w(tcp unix)

    with {:ok, loaded} <- read(sim.dir, call[:replace]) do
      {:ok,
       %{
         "version" => 1,
         "digest" => loaded.digest,
         "apexes" => Enum.map(loaded.apexes, &Map.take(&1, ["suffix"])),
         "hosts" => Enum.map(loaded.hosts, &Map.take(&1, fields)),
         "names" => [],
         # Tells one check's body from another's.
         "mark" => n
       }}
    else
      _ -> {:error, :gateway_config_unreadable}
    end
  end

  defp read_marker(sim) do
    case Agent.get(sim.pid, &{&1.marker, &1.applied}) do
      {{:holds, fun}, _} when is_function(fun, 0) -> {:ok, fun.() <> "\n"}
      {_, digest} when is_binary(digest) -> {:ok, digest <> "\n"}
      _ -> {:error, :enoent}
    end
  end

  defp serve(sim, :lstat), do: get(sim, :socket)

  defp serve(sim, {:request, _}) do
    case respond(sim) do
      frame when is_binary(frame) -> {:ok, frame, @peer}
      other -> other
    end
  end

  # The hook runs before the snapshot, so that what it does is in the answer.
  defp respond(sim) do
    n = Agent.get_and_update(sim.pid, &bump(&1, :ask))
    hook = Agent.get(sim.pid, & &1.hooks[:ask])
    choice = if hook, do: hook.(n), else: :answer

    {frame, head, phase} =
      Agent.get(sim.pid, &{frame(answer(&1)), head_of(&1), &1.phase})

    generated =
      case File.read(sim.path) do
        {:ok, text} -> text
        _ -> nil
      end

    note(sim, {:ask, %{n: n, head: head, phase: phase, generated: generated}})
    if choice == :answer, do: frame, else: choice
  end

  # ── A real socket ──────────────────────────────────────────────────────────

  @doc """
  Listen on a unix socket and answer as `serve/2` does. An `:ask` hook may
  return a script: a list of `{:send, bytes}`, `{:sleep, ms}` and `:hang`, after
  which the connection is closed. Returns the options that ask it.
  """
  def listen(sim) do
    path = socket_path()
    listener = listener!(path, fn -> respond(sim) end)
    {listener, [socket: path, unit_pids: fn -> {:ok, [os_pid()]} end]}
  end

  @doc "A path short enough for a socket, not used before, and removed after the test."
  def socket_path do
    name = Base.encode16(:crypto.strong_rand_bytes(6), case: :lower)
    path = Path.join(System.tmp_dir!(), "mj-serving-#{name}.sock")
    ExUnit.Callbacks.on_exit(fn -> File.rm(path) end)
    path
  end

  def os_pid, do: String.to_integer(System.pid())

  @doc "A process that listens at `path` and plays `reply.()` to each connection."
  def listener!(path, reply) do
    parent = self()

    pid =
      spawn_link(fn ->
        {:ok, socket} =
          :gen_tcp.listen(0, [:binary, active: false, backlog: 16, ifaddr: {:local, path}])

        send(parent, {self(), :listening})
        accept(socket, reply)
      end)

    receive do
      {^pid, :listening} -> pid
    end
  end

  defp accept(socket, reply) do
    {:ok, client} = :gen_tcp.accept(socket)

    pid =
      spawn(fn ->
        receive do
          :go -> :ok
        end

        with {:ok, _request} <- :gen_tcp.recv(client, 0, 2_000) do
          reply.() |> List.wrap() |> Enum.each(&play(client, &1))
        end

        :gen_tcp.close(client)
      end)

    :ok = :gen_tcp.controlling_process(client, pid)
    send(pid, :go)
    accept(socket, reply)
  end

  defp play(client, bytes) when is_binary(bytes), do: :gen_tcp.send(client, bytes)
  defp play(client, {:send, bytes}), do: :gen_tcp.send(client, bytes)
  defp play(_client, {:sleep, ms}), do: Process.sleep(ms)
  defp play(_client, :hang), do: Process.sleep(5_000)

  # ── Answers ────────────────────────────────────────────────────────────────

  def frame(answer), do: Jason.encode!(answer) <> "\n"

  @doc "The answer the gateway would give now, as a map."
  def answer(%__MODULE__{} = sim), do: Agent.get(sim.pid, &answer/1)

  def answer(state) do
    %{
      "v" => 1,
      "instance" => state.instance,
      "reload" => %{
        "started" => state.started,
        "finished" => state.finished,
        "rejected" => state.rejected
      },
      "applied" => %{
        "generation" => state.generation,
        "digest" => state.live.digest,
        "apexes" => state.live.apexes,
        "hosts" => state.live.hosts
      }
    }
  end

  defp head_of(state) do
    state
    |> Map.take([:instance, :started, :finished, :generation, :rejected])
    |> Map.put(:digest, state.live.digest)
  end

  # ── Loading ────────────────────────────────────────────────────────────────

  @doc "The live part a load of the files as they are would give."
  def load!(sim) do
    {:ok, loaded} = read(sim.dir, nil)
    loaded
  end

  defp read(dir, replace) do
    names =
      Path.join(dir, "gateway.d/*.toml") |> Path.wildcard() |> Enum.map(&Path.basename/1)

    names = if replace, do: Enum.uniq(names ++ [elem(replace, 0)]), else: names

    files =
      [{"gateway.toml", File.read(Path.join(dir, "gateway.toml"))}] ++
        for name <- Enum.sort(names) do
          case replace do
            {^name, candidate} -> {"gateway.d/" <> name, File.read(candidate)}
            _ -> {"gateway.d/" <> name, File.read(Path.join([dir, "gateway.d", name]))}
          end
        end

    cond do
      Enum.any?(files, &match?({_, {:error, _}}, &1)) -> {:refused, "io"}
      Enum.any?(files, fn {_, {:ok, text}} -> text =~ "BROKEN" end) -> {:refused, "parse"}
      true -> {:ok, build(for {name, {:ok, text}} <- files, do: {name, text})}
    end
  end

  defp build(files) do
    blocks = for {source, text} <- files, block <- blocks(text), do: Map.put(block, "at", source)

    hosts =
      for %{"kind" => kind} = b <- blocks, kind in ["route", "alias"] do
        %{
          "fqdn" => fqdn(b),
          "kind" => kind,
          "source" => b["at"],
          "backend" => b["backend"] || b["node"]
        }
        |> Map.merge(if kind == "route", do: endpoint(b["backend"]), else: %{})
      end

    %{
      digest: :crypto.hash(:sha256, :erlang.term_to_binary(files)) |> Base.encode16(case: :lower),
      apexes:
        for(%{"kind" => "domain"} = b <- blocks, do: Map.take(b, ["suffix", "fallthrough"])),
      hosts: mark(hosts)
    }
  end

  defp fqdn(%{"subdomain" => "", "apex" => apex}), do: apex
  defp fqdn(%{"subdomain" => sub, "apex" => apex}), do: sub <> "." <> apex

  defp blocks(text) do
    text
    |> String.split(~r/^\[\[/m)
    |> Enum.drop(1)
    |> Enum.map(fn block ->
      [kind, rest] = String.split(block, "]]", parts: 2)

      Regex.scan(~r/^(\w+)\s*=\s*"([^"]*)"/m, rest)
      |> Map.new(fn [_, key, value] -> {key, value} end)
      |> Map.put("kind", kind)
    end)
  end

  @doc "Mark the first route of each name, or its first alias."
  def mark(hosts) do
    first =
      for {name, rows} <- Enum.group_by(Enum.with_index(hosts), fn {host, _} -> host["fqdn"] end),
          into: %{} do
        {_, at} =
          Enum.find(rows, hd(rows), fn {host, _} -> host["kind"] == "route" end)

        {name, at}
      end

    for {host, at} <- Enum.with_index(hosts),
        do: Map.put(host, "serving", first[host["fqdn"]] == at)
  end

  @doc """
  A host of a check body from its name and backend: a route of the generated file
  unless it says otherwise, with the endpoint that the gateway prints for it.
  """
  def host(fields) do
    host = Map.merge(%{"kind" => "route", "source" => "gateway.d/apps.toml"}, fields)
    if host["kind"] == "route", do: Map.merge(endpoint(host["backend"]), host), else: host
  end

  # The controller has no parser that this could share. `HostsTest` compares it
  # with what the real binary printed.
  @doc "The endpoint of a backend as the gateway parses it."
  def endpoint("unix:" <> path), do: %{"unix" => path}

  def endpoint(backend) do
    [_, v6, scope, v4, port] =
      Regex.run(~r/\A(?:\[([^%\]]+)(?:%(\d+))?\]|([0-9.]+)):(\d+)\z/, backend)

    {:ok, address} = :inet.parse_strict_address(to_charlist(if v6 == "", do: v4, else: v6))

    address =
      case address do
        {0, 0, 0, 0, 0, 0xFFFF, hi, lo} ->
          {div(hi, 256), rem(hi, 256), div(lo, 256), rem(lo, 256)}

        other ->
          other
      end

    tcp = %{"ip" => to_string(:inet.ntoa(address)), "port" => String.to_integer(port)}

    # A scope id of zero is no scope.
    if String.to_integer("0" <> scope) == 0,
      do: %{"tcp" => tcp},
      else: %{"tcp" => Map.put(tcp, "scope", String.to_integer(scope))}
  end

  # ── Bookkeeping ────────────────────────────────────────────────────────────

  defp update(sim, fun), do: Agent.update(sim.pid, fun)
  defp note(sim, event), do: update(sim, &%{&1 | events: [event | &1.events]})

  defp record(sim, kind, detail) do
    n = Agent.get_and_update(sim.pid, &bump(&1, kind))
    note(sim, {kind, detail})
    n
  end

  defp bump(state, kind) do
    n = Map.get(state.counts, kind, 0) + 1
    {n, put_in(state.counts[kind], n)}
  end
end
