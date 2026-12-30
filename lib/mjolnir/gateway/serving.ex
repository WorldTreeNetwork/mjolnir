defmodule Mjolnir.Gateway.Serving do
  @moduledoc """
  Asks the running gateway what it serves, over its read-only socket.

  One exchange runs in a process of its own, with a capped heap and one
  deadline. The reply is read, checked and questioned there. Only a small head
  and the answers to the caller's questions leave it, so nothing a peer sends
  can cost the caller memory or appear in a log or an exit reason.

  `ask/2` returns `:absent` only when no entry exists at the socket path. Every
  other failure is `{:unavailable, word}`, with a word from a closed list that
  says which check failed or which limit was passed.
  """

  require Logger

  import Bitwise, only: [&&&: 2]

  alias Mjolnir.Gateway.Config
  alias Mjolnir.Gateway.Serving.Certificates

  @frame_max 8 * 1024 * 1024
  @heap_bytes 64 * 1024 * 1024
  @recv_bytes 64 * 1024
  @connect_ms 250
  @default_deadline_ms 1_000
  @kinds ~w(io parse invalid marker internal)
  @fallthroughs ~w(iroh none parked sites)
  @count_max 0x7FFFFFFFFFFFFFFF

  # `File.Stat` has no type for a socket. The mode carries the file type bits.
  @type_mask 0o170000
  @type_socket 0o140000

  @log_words ~w(v json field type counters generation rejected kind digest apex host
                endpoint serving duplicate contradiction trailing truncated frame deadline
                heap too_large peer credentials procs connect permission link not_socket
                error internal path word count name selected date)

  @type head :: %{
          instance: String.t(),
          started: non_neg_integer(),
          finished: non_neg_integer(),
          generation: non_neg_integer(),
          digest: String.t(),
          rejected: nil | %{attempt: non_neg_integer(), kind: String.t()}
        }

  @doc """
  Ask the gateway and answer `questions` about its table.

  Questions, all optional:

    * `:served_alone` — `{fqdn, ip, port}` or a list of them. Each name is served
      by a route, and every route of that name is that endpoint.
    * `:points_to` — an address. Some route goes there, on any port, or has an
      IPv6 scope, which is not compared.
    * `:generated_equals` — `{source, [{fqdn, ip, port}]}`. The declarations of
      that source are exactly those routes.

  Options: `:deadline_ms`; `:previous`, the head of an earlier answer that this
  one must not contradict; `:socket`; `:unit_procs`. Tests replace the gateway
  with `:serving`, the process list with `:unit_pids`, the kernel's answer
  about the peer with `:peer_pid` and `lstat` with `:stat`.

  With `op: :certificates` the running gateway is asked about its certificates
  instead, about one name when `:host` gives a canonical one. The questions are
  those of `Mjolnir.Gateway.Serving.Certificates`, the head holds the instance
  alone, and `:bad_request` means that the checked peer is a gateway without the
  operation. The answer describes the instant it was made, not a reload.
  """
  @spec ask(keyword() | map(), keyword()) ::
          {:ok, %{head: head() | %{instance: String.t()}, answers: map()}}
          | :absent
          | :bad_request
          | {:unavailable, String.t()}
  def ask(questions, opts \\ []) do
    questions = Map.new(questions)
    deadline = now() + Keyword.get(opts, :deadline_ms, @default_deadline_ms)
    words = div(@heap_bytes, :erlang.system_info(:wordsize))

    # A reply sent to an alias that has been taken back is dropped by the
    # runtime, so a late one never reaches the caller's mailbox.
    reply = Process.alias([:reply])

    {pid, monitor} =
      :erlang.spawn_opt(
        fn -> send(reply, {reply, guarded(questions, opts, deadline)}) end,
        [
          :monitor,
          {:max_heap_size,
           %{size: words, kill: true, error_logger: false, include_shared_binaries: true}}
        ]
      )

    receive do
      {^reply, result} ->
        Process.demonitor(monitor, [:flush])
        if now() < deadline, do: result, else: {:unavailable, "deadline"}

      {:DOWN, ^monitor, :process, ^pid, reason} ->
        Process.unalias(reply)
        # Nothing else kills this process while the caller waits.
        {:unavailable, if(reason == :killed, do: "heap", else: "internal")}
    after
      max(deadline - now(), 0) ->
        Process.unalias(reply)
        Process.exit(pid, :kill)
        Process.demonitor(monitor, [:flush])

        receive do
          {^reply, _} -> :ok
        after
          0 -> :ok
        end

        {:unavailable, "deadline"}
    end
  end

  @doc false
  @spec log_word?(term()) :: boolean()
  def log_word?(word), do: word in @log_words

  @doc false
  @spec socket_path(keyword()) :: String.t()
  def socket_path(opts \\ []) do
    Keyword.get_lazy(opts, :socket, fn ->
      Application.get_env(:mjolnir, :gateway_serving_socket, "/run/mjolnir-gateway/serving.sock")
    end)
  end

  @doc """
  How a publication is confirmed: `:auto`, `:off` or `:required`. A value that
  is none of them is `:required`, which never falls back to the marker.
  """
  @spec query_mode(keyword()) :: :auto | :off | :required
  def query_mode(opts \\ []) do
    case raw_mode(opts) do
      mode when mode in [:auto, "auto"] -> :auto
      mode when mode in [:off, "off"] -> :off
      _ -> :required
    end
  end

  @doc "Log the mode in force. The route reconciler calls it once when it starts."
  @spec log_mode(keyword()) :: :auto | :off | :required
  def log_mode(opts \\ []) do
    mode = query_mode(opts)

    if raw_mode(opts) in [:auto, :off, :required, "auto", "off", "required"] do
      Logger.info("Gateway.Routes: serving query mode is #{mode}")
    else
      Logger.warning(
        "Gateway.Routes: MJOLNIR_GATEWAY_SERVING_QUERY is not auto, off or required; " <>
          "serving query mode is #{mode}"
      )
    end

    mode
  end

  defp raw_mode(opts) do
    Keyword.get_lazy(opts, :gateway_serving_query, fn ->
      Application.get_env(:mjolnir, :gateway_serving_query, :auto)
    end)
  end

  defp now, do: System.monotonic_time(:millisecond)

  # An exception carries its arguments, which can be the frame. It ends here.
  defp guarded(questions, opts, deadline) do
    exchange(questions, opts, deadline)
  catch
    _, _ -> {:unavailable, "internal"}
  end

  # The process list is read before the connection and after the reply (D16). A
  # failure after the first look is never looked up again as absence.
  defp exchange(questions, opts, deadline) do
    path = socket_path(opts)

    with :socket <- look(path, opts),
         {:ok, before} <- unit_pids(opts),
         {:ok, line, peer} <- converse(path, opts, before, deadline),
         {:ok, later} <- unit_pids(opts),
         :ok <- member(peer, before, later),
         :ok <- in_time(deadline) do
      judge(Keyword.get(opts, :op, :serving), line, questions, opts)
    end
  end

  defp judge(:serving, line, questions, opts) do
    with {:ok, head, hosts} <- check(line),
         :ok <- consistent(head, Keyword.get(opts, :previous)) do
      {:ok, %{head: own(head), answers: answer(hosts, questions)}}
    end
  end

  defp judge(:certificates, line, questions, opts) do
    with {:ok, view} <- Certificates.check(line, Keyword.get(opts, :host)) do
      {:ok, %{head: %{instance: :binary.copy(view.instance)}, answers: answers(view, questions)}}
    end
  end

  defp answers(view, questions) do
    Map.new(questions, fn {key, subject} -> {key, Certificates.answer(view, key, subject)} end)
  end

  defp in_time(deadline) do
    if now() < deadline, do: :ok, else: {:unavailable, "deadline"}
  end

  defp member(peer, before, later) do
    if peer in before and peer in later, do: :ok, else: {:unavailable, "peer"}
  end

  # The strings of a decoded reply are references into the frame.
  defp own(%{rejected: rejected} = head) do
    %{
      head
      | instance: :binary.copy(head.instance),
        digest: :binary.copy(head.digest),
        rejected: rejected && %{rejected | kind: :binary.copy(rejected.kind)}
    }
  end

  defp consistent(%{instance: i, generation: g} = head, %{instance: i, generation: g} = previous) do
    if head.digest == previous.digest, do: :ok, else: {:unavailable, "contradiction"}
  end

  # One process only counts up.
  defp consistent(%{instance: i} = head, %{instance: i} = previous)
       when head.generation < previous.generation,
       do: {:unavailable, "generation"}

  defp consistent(_head, _previous), do: :ok

  # ── The path ───────────────────────────────────────────────────────────────

  defp look(path, opts) do
    case seam(opts) do
      nil -> look_os(path, Keyword.get(opts, :stat, &File.lstat/1))
      fun -> fun.(:lstat)
    end
  end

  defp look_os(path, stat) do
    with {:ok, dir} <- stat.(Path.dirname(path)),
         :ok <- directory(dir),
         {:ok, entry} <- stat.(path) do
      cond do
        (entry.mode &&& @type_mask) == @type_socket -> :socket
        entry.type == :symlink -> {:unavailable, "link"}
        true -> {:unavailable, "not_socket"}
      end
    else
      {:error, :enoent} -> :absent
      {:error, :eacces} -> {:unavailable, "permission"}
      {:error, _} -> {:unavailable, "path"}
      {:unavailable, _} = unavailable -> unavailable
    end
  end

  defp directory(%File.Stat{type: :directory}), do: :ok
  defp directory(%File.Stat{type: :symlink}), do: {:unavailable, "link"}
  defp directory(_), do: {:unavailable, "path"}

  # ── Who is in the unit, and who answered ───────────────────────────────────

  defp unit_pids(opts) do
    read = Keyword.get_lazy(opts, :unit_pids, fn -> fn -> read_procs(opts) end end)

    case read.() do
      {:ok, [_ | _] = pids} ->
        if Enum.all?(pids, &(is_integer(&1) and &1 > 0)),
          do: {:ok, pids},
          else: {:unavailable, "procs"}

      _ ->
        {:unavailable, "procs"}
    end
  end

  defp read_procs(opts) do
    path =
      Keyword.get_lazy(opts, :unit_procs, fn ->
        Application.get_env(
          :mjolnir,
          :gateway_serving_unit_procs,
          "/sys/fs/cgroup/system.slice/mjolnir-gateway.service/cgroup.procs"
        )
      end)

    with {:ok, body} <- File.read(path) do
      {:ok,
       for part <- String.split(body) do
         case Integer.parse(part) do
           {pid, ""} -> pid
           _ -> :not_a_number
         end
       end}
    end
  end

  # The process that called `listen` on the socket, from the kernel. Linux:
  # SOL_SOCKET, SO_PEERCRED, `struct ucred {pid, uid, gid}`. macOS, where the
  # controller is developed: SOL_LOCAL, LOCAL_PEERPID.
  defp peer_pid(socket, opts) do
    read = Keyword.get(opts, :peer_pid, &kernel_peer/1)

    case read.(socket) do
      {:ok, pid} when is_integer(pid) and pid > 0 -> {:ok, pid}
      _ -> {:unavailable, "credentials"}
    end
  end

  defp kernel_peer(socket) do
    {level, option, size} =
      case :os.type() do
        {:unix, :darwin} -> {0, 2, 4}
        _ -> {1, 17, 12}
      end

    case :inet.getopts(socket, [{:raw, level, option, size}]) do
      {:ok, [{:raw, _, _, <<pid::native-signed-32, _::binary>>}]} -> {:ok, pid}
      _ -> :error
    end
  end

  # ── The exchange ───────────────────────────────────────────────────────────

  defp seam(opts),
    do: Keyword.get(opts, :serving) || Application.get_env(:mjolnir, :gateway_serving)

  defp converse(path, opts, before, deadline) do
    case seam(opts) do
      nil ->
        converse_os(path, opts, deadline)

      fun ->
        case fun.(seam_call(opts, before)) do
          {:ok, frame, peer} when is_binary(frame) and is_integer(peer) ->
            with {:ok, line} <- line_of(frame), do: {:ok, line, peer}

          {:unavailable, word} ->
            {:unavailable, word}

          _ ->
            {:unavailable, "connect"}
        end
    end
  end

  # Each operation has a message of its own, so a stub of one answers no other.
  defp seam_call(opts, before) do
    case Keyword.get(opts, :op, :serving) do
      :serving -> {:request, before}
      :certificates -> {:certificates, Keyword.get(opts, :host), before}
    end
  end

  defp request(opts) do
    fields =
      case {Keyword.get(opts, :op, :serving), Keyword.get(opts, :host)} do
        {:serving, _} -> [v: 1, op: "serving"]
        {:certificates, nil} -> [v: 1, op: "certificates"]
        {:certificates, host} -> [v: 1, op: "certificates", host: host]
      end

    Jason.encode!(Jason.OrderedObject.new(fields)) <> "\n"
  end

  defp line_of(frame) when byte_size(frame) > @frame_max, do: {:unavailable, "frame"}

  defp line_of(frame) do
    case :binary.split(frame, "\n") do
      [line, ""] -> {:ok, line}
      [_line, _rest] -> {:unavailable, "trailing"}
      [_] when byte_size(frame) == @frame_max -> {:unavailable, "frame"}
      [_] -> {:unavailable, "truncated"}
    end
  end

  defp converse_os(path, opts, deadline) do
    options = [
      :binary,
      active: false,
      buffer: @recv_bytes,
      send_timeout: @connect_ms,
      send_timeout_close: true
    ]

    timeout = min(@connect_ms, max(deadline - now(), 0))

    case :gen_tcp.connect({:local, path}, 0, options, timeout) do
      {:ok, socket} ->
        try do
          with {:ok, peer} <- peer_pid(socket, opts),
               :ok <- send_request(socket, request(opts)),
               {:ok, line} <- recv_line(socket, deadline, <<>>) do
            {:ok, line, peer}
          end
        after
          :gen_tcp.close(socket)
        end

      {:error, _} ->
        {:unavailable, "connect"}
    end
  end

  defp send_request(socket, request) do
    case :gen_tcp.send(socket, request) do
      :ok -> :ok
      _ -> {:unavailable, "connect"}
    end
  end

  # Only the new bytes are searched for the newline. A search from the start at
  # each read would cost seconds on a frame near the limit.
  defp recv_line(socket, deadline, acc) do
    case recv(socket, deadline) do
      {:ok, chunk} when byte_size(acc) + byte_size(chunk) > @frame_max ->
        {:unavailable, "frame"}

      {:ok, chunk} ->
        frame = acc <> chunk

        case :binary.match(chunk, "\n") do
          # Full, and the newline would be one byte more. Nothing the peer does
          # next can make it an answer, so it is not waited for.
          :nomatch when byte_size(frame) == @frame_max ->
            {:unavailable, "frame"}

          :nomatch ->
            recv_line(socket, deadline, frame)

          {at, 1} when at + 1 == byte_size(chunk) ->
            with :ok <- recv_end(socket, deadline),
                 do: {:ok, binary_part(frame, 0, byte_size(frame) - 1)}

          _ ->
            {:unavailable, "trailing"}
        end

      :closed ->
        {:unavailable, "truncated"}

      {:unavailable, _} = unavailable ->
        unavailable
    end
  end

  # The gateway closes after the newline. A byte before that, however late, is
  # not part of an answer.
  defp recv_end(socket, deadline) do
    case recv(socket, deadline) do
      :closed -> :ok
      {:ok, _} -> {:unavailable, "trailing"}
      {:unavailable, _} = unavailable -> unavailable
    end
  end

  defp recv(socket, deadline) do
    case :gen_tcp.recv(socket, 0, max(deadline - now(), 0)) do
      {:ok, chunk} -> with :ok <- in_time(deadline), do: {:ok, chunk}
      {:error, :closed} -> :closed
      {:error, :timeout} -> {:unavailable, "deadline"}
      {:error, _} -> {:unavailable, "connect"}
    end
  end

  # ── The checks of D7 ───────────────────────────────────────────────────────

  # Objects stay ordered lists of pairs until their keys are known to be
  # unique. A map would keep the last `hosts` and hide the first.
  defp check(line) do
    with {:ok, decoded} <- decode(line),
         :ok <- unique_keys(decoded),
         {:ok, reply} <- object(decoded, "json"),
         :ok <- no_error(reply),
         :ok <- version(reply),
         {:ok, instance} <- hex(reply, "instance", 32, "type"),
         {:ok, reload} <- fetch_object(reply, "reload"),
         {:ok, applied} <- fetch_object(reply, "applied"),
         {:ok, started, finished} <- counters(reload),
         {:ok, generation} <- generation(applied, finished),
         {:ok, rejected} <- rejected(reload, generation, finished),
         {:ok, digest} <- hex(applied, "digest", 64, "digest"),
         {:ok, suffixes} <- apexes(applied),
         {:ok, hosts} <- hosts(applied, suffixes),
         by_name = Enum.group_by(hosts, & &1.fqdn),
         :ok <- winners(by_name) do
      head = %{
        instance: instance,
        started: started,
        finished: finished,
        generation: generation,
        digest: digest,
        rejected: rejected
      }

      {:ok, head, %{list: hosts, by_name: by_name}}
    end
  end

  @doc false
  def decode(line) do
    case Jason.decode(line, objects: :ordered_objects) do
      {:ok, decoded} -> {:ok, decoded}
      {:error, _} -> {:unavailable, "json"}
    end
  end

  @doc false
  def unique_keys(%Jason.OrderedObject{values: pairs}) do
    if length(pairs) == pairs |> MapSet.new(&elem(&1, 0)) |> MapSet.size() do
      all_unique(pairs, &elem(&1, 1))
    else
      {:unavailable, "duplicate"}
    end
  end

  def unique_keys(list) when is_list(list), do: all_unique(list, & &1)
  def unique_keys(_), do: :ok

  defp all_unique(list, value) do
    Enum.find_value(list, :ok, fn item ->
      with :ok <- unique_keys(value.(item)), do: nil
    end)
  end

  @doc false
  def object(%Jason.OrderedObject{values: pairs}, _word), do: {:ok, Map.new(pairs)}
  def object(_, word), do: {:unavailable, word}

  @doc false
  def fetch(map, key) do
    with :error <- Map.fetch(map, key), do: {:unavailable, "field"}
  end

  @doc false
  def fetch_object(map, key) do
    with {:ok, value} <- fetch(map, key), do: object(value, "type")
  end

  defp no_error(%{"error" => "too_large"}), do: {:unavailable, "too_large"}
  defp no_error(%{"error" => _}), do: {:unavailable, "error"}
  defp no_error(_), do: :ok

  @doc false
  def version(reply) do
    case fetch(reply, "v") do
      {:ok, 1} -> :ok
      {:ok, _} -> {:unavailable, "v"}
      unavailable -> unavailable
    end
  end

  @doc false
  def hex(map, key, size, word) do
    with {:ok, value} <- fetch(map, key) do
      if is_binary(value) and byte_size(value) == size and value =~ ~r/\A[0-9a-f]+\z/,
        do: {:ok, value},
        else: {:unavailable, word}
    end
  end

  @doc false
  def count(map, key) do
    case fetch(map, key) do
      {:ok, n} when is_integer(n) and n in 0..@count_max -> {:ok, n}
      {:ok, n} when is_integer(n) -> {:unavailable, "counters"}
      {:ok, _} -> {:unavailable, "type"}
      unavailable -> unavailable
    end
  end

  defp counters(reload) do
    with {:ok, started} <- count(reload, "started"),
         {:ok, finished} <- count(reload, "finished") do
      if finished in [started, started - 1],
        do: {:ok, started, finished},
        else: {:unavailable, "counters"}
    end
  end

  defp generation(applied, finished) do
    with {:ok, generation} <- count(applied, "generation") do
      if generation <= finished, do: {:ok, generation}, else: {:unavailable, "generation"}
    end
  end

  # Null exactly when the most recent finished attempt was applied. Its other
  # fields, known or not, do not leave this process.
  defp rejected(reload, generation, finished) do
    with {:ok, value} <- fetch(reload, "rejected") do
      cond do
        generation == finished and value == nil ->
          {:ok, nil}

        generation == finished or value == nil ->
          {:unavailable, "rejected"}

        true ->
          with {:ok, refusal} <- object(value, "type"),
               {:ok, attempt} <- fetch(refusal, "attempt"),
               {:ok, kind} <- fetch(refusal, "kind") do
            cond do
              attempt !== finished -> {:unavailable, "rejected"}
              kind not in @kinds -> {:unavailable, "kind"}
              true -> {:ok, %{attempt: attempt, kind: kind}}
            end
          end
      end
    end
  end

  defp apexes(applied) do
    with {:ok, [_ | _] = list} <- fetch(applied, "apexes"),
         {:ok, suffixes} <- collect(list, &apex/1),
         set = MapSet.new(suffixes),
         true <- MapSet.size(set) == length(suffixes) do
      {:ok, set}
    else
      {:unavailable, _} = unavailable -> unavailable
      _ -> {:unavailable, "apex"}
    end
  end

  defp apex(value) do
    with {:ok, apex} <- object(value, "type"),
         {:ok, suffix} <- fetch(apex, "suffix"),
         {:ok, fallthrough} <- fetch(apex, "fallthrough") do
      if hostname?(suffix, 253) and fallthrough in @fallthroughs,
        do: {:ok, suffix},
        else: {:unavailable, "apex"}
    end
  end

  defp hosts(applied, suffixes) do
    case fetch(applied, "hosts") do
      {:ok, list} when is_list(list) -> collect(list, &host(&1, suffixes))
      {:ok, _} -> {:unavailable, "type"}
      unavailable -> unavailable
    end
  end

  @doc false
  def collect(list, fun) do
    result =
      Enum.reduce_while(list, [], fn item, acc ->
        case fun.(item) do
          {:ok, value} -> {:cont, [value | acc]}
          unavailable -> {:halt, unavailable}
        end
      end)

    if is_list(result), do: {:ok, Enum.reverse(result)}, else: result
  end

  defp host(value, suffixes) do
    with {:ok, host} <- object(value, "type"),
         {:ok, fqdn} <- fetch(host, "fqdn"),
         {:ok, kind} <- fetch(host, "kind"),
         {:ok, source} <- fetch(host, "source"),
         {:ok, backend} <- fetch(host, "backend"),
         {:ok, serving} <- fetch(host, "serving"),
         :ok <- texts(kind, source, backend, serving),
         true <- hostname?(fqdn, 507) and covered?(fqdn, suffixes),
         {:ok, endpoint} <- endpoint(kind, host) do
      {:ok, %{fqdn: fqdn, source: source, serving: serving, endpoint: endpoint}}
    else
      false -> {:unavailable, "host"}
      unavailable -> unavailable
    end
  end

  defp texts(kind, source, backend, serving) do
    if kind in ["route", "alias"] and is_binary(source) and source != "" and is_binary(backend) and
         backend != "" and is_boolean(serving),
       do: :ok,
       else: {:unavailable, "type"}
  end

  # The labels that the gateway's loader accepts, for a suffix and for the names
  # under it. No label starts with `*`: a wildcard is not a name it serves.
  @doc false
  def hostname?(name, max) do
    is_binary(name) and byte_size(name) <= max and
      name =~ ~r/\A(?:[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?(?:\.(?!\z)|\z))+\z/
  end

  defp covered?(name, suffixes) do
    MapSet.member?(suffixes, name) or
      case :binary.split(name, ".") do
        [_label, rest] -> covered?(rest, suffixes)
        [_] -> false
      end
  end

  # An address that cannot be read refuses the whole answer. It is never "not
  # the previous VM's".
  defp endpoint("alias", host) do
    if is_map_key(host, "tcp") or is_map_key(host, "unix"),
      do: {:unavailable, "endpoint"},
      else: {:ok, :alias}
  end

  defp endpoint("route", %{"tcp" => _, "unix" => _}), do: {:unavailable, "endpoint"}

  defp endpoint("route", %{"tcp" => value}) do
    with {:ok, tcp} <- object(value, "type"),
         {:ok, ip} <- fetch(tcp, "ip"),
         {:ok, port} <- fetch(tcp, "port") do
      scope = Map.get(tcp, "scope", :none)
      address = address(ip)

      if is_binary(address) and is_integer(port) and port in 0..65_535 and
           (scope == :none or (is_integer(scope) and scope in 1..0xFFFFFFFF)),
         do: {:ok, {:tcp, address, port, scope}},
         else: {:unavailable, "endpoint"}
    end
  end

  defp endpoint("route", %{"unix" => "/" <> _}), do: {:ok, :unix}
  defp endpoint("route", _), do: {:unavailable, "endpoint"}

  # `:inet` accepts short and octal spellings, and drops a scope.
  defp address(ip) when is_binary(ip) and byte_size(ip) <= 64 do
    with false <- String.contains?(ip, "%"),
         {:ok, _} <- :inet.parse_strict_address(String.to_charlist(ip)) do
      Config.normalize_addr(ip)
    else
      _ -> nil
    end
  end

  defp address(_), do: nil

  # The loader refuses any rival of a unix route. Otherwise the first route of
  # a name serves it, or its first alias when it has no route.
  defp winners(by_name) do
    ok? =
      Enum.all?(by_name, fn {_name, rows} ->
        first = Enum.find_index(rows, &(&1.endpoint != :alias)) || 0

        (length(rows) == 1 or Enum.all?(rows, &(&1.endpoint != :unix))) and
          rows |> Enum.with_index() |> Enum.all?(fn {row, at} -> row.serving == (at == first) end)
      end)

    if ok?, do: :ok, else: {:unavailable, "serving"}
  end

  # ── The questions ──────────────────────────────────────────────────────────

  defp answer(hosts, questions) do
    Map.new(questions, fn
      {:served_alone, targets} ->
        {:served_alone, targets |> List.wrap() |> Enum.all?(&served_alone?(hosts, &1))}

      {:points_to, ip} ->
        {:points_to, points_to?(hosts, address(ip))}

      {:generated_equals, {source, routes}} ->
        declared = for %{source: ^source} = row <- hosts.list, do: {row.fqdn, row.endpoint}
        wanted = for {fqdn, ip, port} <- routes, do: {fqdn, {:tcp, address(ip), port, :none}}
        {:generated_equals, Enum.sort(declared) == Enum.sort(wanted)}
    end)
  end

  # The mark is already known to be on the first route when the name has one.
  defp served_alone?(hosts, {fqdn, ip, port}) do
    wanted = {:tcp, address(ip), port, :none}

    case for %{endpoint: endpoint} <- Map.get(hosts.by_name, fqdn, []),
             endpoint != :alias,
             do: endpoint do
      [] -> false
      routes -> Enum.all?(routes, &(&1 == wanted))
    end
  end

  # An address we cannot read may be anywhere.
  defp points_to?(_hosts, nil), do: true

  defp points_to?(hosts, ip) do
    Enum.any?(hosts.list, fn
      %{endpoint: {:tcp, _ip, _port, scope}} when scope != :none -> true
      %{endpoint: {:tcp, ^ip, _port, _scope}} -> true
      _ -> false
    end)
  end
end
