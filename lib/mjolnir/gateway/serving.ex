defmodule Mjolnir.Gateway.Serving do
  @moduledoc false

  # One exchange with the gateway's read-only socket. The caller monitors a
  # short-lived process and ends it at one deadline. Only a small head and the
  # answers to the caller's questions leave that process (design D7, D16).

  @frame_max 8 * 1024 * 1024
  @heap_bytes 64 * 1024 * 1024
  @connect_ms 250
  @default_deadline_ms 1_000
  @request "{\"v\":1,\"op\":\"serving\"}\n"
  @instance ~r/^[0-9a-f]{32}$/
  @digest ~r/^[0-9a-f]{64}$/
  @kinds ~w(io parse invalid marker internal)
  @fallthroughs ~w(iroh none parked sites)
  @host_chars ~r/^[a-z0-9.-]+$/
  @count_max 0x7FFFFFFFFFFFFFFF

  @log_words ~w(v field type counters generation rejected kind digest apex host endpoint serving duplicate contradiction trailing truncated frame deadline heap too_large peer credentials procs connect permission link not_socket error internal path protocol)

  @spec ask(keyword() | map(), keyword()) ::
          {:ok, map()} | :absent | {:unavailable, String.t()}
  def ask(questions, opts \\ []) do
    questions = if is_map(questions), do: questions, else: Map.new(questions)
    ref = make_ref()
    parent = self()
    budget = Keyword.get(opts, :deadline_ms, @default_deadline_ms)
    deadline = System.monotonic_time(:millisecond) + budget
    words = div(@heap_bytes, :erlang.system_info(:wordsize))

    pid =
      :erlang.spawn_opt(
        fn ->
          result =
            try do
              exchange(questions, opts, deadline)
            catch
              kind, reason ->
                _ = {kind, reason}
                {:unavailable, "internal"}
            end

          send(parent, {ref, copy_result(result)})
        end,
        [
          {:max_heap_size,
           %{size: words, kill: true, error_logger: false, include_shared_binaries: true}}
        ]
      )

    mref = Process.monitor(pid)
    wait(pid, mref, ref, deadline)
  end

  @doc false
  @spec log_word?(String.t()) :: boolean()
  def log_word?(word) when is_binary(word), do: word in @log_words
  def log_word?(_), do: false

  @doc false
  def socket_path(opts \\ []) do
    Keyword.get(
      opts,
      :socket,
      Application.get_env(
        :mjolnir,
        :gateway_serving_socket,
        "/run/mjolnir-gateway/serving.sock"
      )
    )
  end

  @doc false
  def query_mode(opts \\ []) do
    raw =
      Keyword.get(
        opts,
        :gateway_serving_query,
        Application.get_env(:mjolnir, :gateway_serving_query, :auto)
      )

    case raw do
      :auto -> :auto
      :off -> :off
      :required -> :required
      "auto" -> :auto
      "off" -> :off
      "required" -> :required
      _ -> :required
    end
  end

  defp wait(pid, mref, ref, deadline) do
    left = max(deadline - System.monotonic_time(:millisecond), 0)

    receive do
      {^ref, result} ->
        flush_worker(pid, mref, ref)
        result

      {:DOWN, ^mref, :process, ^pid, reason} ->
        _ = reason
        word = if heap_kill?(reason), do: "heap", else: "internal"
        {:unavailable, word}
    after
      left ->
        Process.exit(pid, :kill)
        flush_worker(pid, mref, ref)
        {:unavailable, "deadline"}
    end
  end

  defp flush_worker(pid, mref, ref) do
    Process.demonitor(mref, [:flush])

    receive do
      {^ref, _} -> :ok
      {:DOWN, ^mref, :process, ^pid, _} -> :ok
    after
      0 -> :ok
    end

    :ok
  end

  defp heap_kill?({:shutdown, {:max_heap_size, _}}), do: true
  defp heap_kill?({:killed, {:max_heap_size, _}}), do: true
  defp heap_kill?(_), do: false

  defp copy_result({:ok, %{head: head, answers: answers}}) do
    {:ok, %{head: copy_head(head), answers: answers}}
  end

  defp copy_result({:unavailable, word}) when is_binary(word), do: {:unavailable, :binary.copy(word)}
  defp copy_result(:absent), do: :absent
  defp copy_result(_), do: {:unavailable, "internal"}

  defp copy_head(head) do
    %{
      instance: copy_bin(head.instance),
      started: head.started,
      finished: head.finished,
      generation: head.generation,
      digest: copy_bin(head.digest),
      rejected: copy_rejected(head.rejected)
    }
  end

  defp copy_rejected(nil), do: nil

  defp copy_rejected(%{attempt: n, kind: kind}) do
    %{attempt: n, kind: copy_bin(kind)}
  end

  defp copy_bin(bin) when is_binary(bin), do: :binary.copy(bin)

  defp exchange(questions, opts, deadline) do
    path = socket_path(opts)

    with :ok <- time(deadline),
         :socket <- look(path, opts),
         :ok <- time(deadline),
         {:ok, before} <- unit_pids(opts),
         :ok <- time(deadline),
         {:ok, frame, peer} <- converse(path, opts, before, deadline),
         :ok <- time(deadline),
         {:ok, after_pids} <- unit_pids(opts),
         true <- is_integer(peer) and peer in before and peer in after_pids,
         :ok <- time(deadline),
         {:ok, reduced} <- decode_checked(frame, questions) do
      cross(reduced, Keyword.get(opts, :previous))
    else
      :absent -> :absent
      {:unavailable, word} -> {:unavailable, word}
      false -> {:unavailable, "peer"}
      {:error, word} -> {:unavailable, word}
      _ -> {:unavailable, "internal"}
    end
  end

  defp time(deadline) do
    if System.monotonic_time(:millisecond) >= deadline, do: {:unavailable, "deadline"}, else: :ok
  end

  defp look(path, opts) do
    case seam(opts) do
      fun when is_function(fun, 1) ->
        case fun.(:lstat) do
          :socket -> :socket
          :absent -> :absent
          :symlink -> {:unavailable, "link"}
          :eacces -> {:unavailable, "permission"}
          :directory -> {:unavailable, "link"}
          :file -> {:unavailable, "not_socket"}
          other -> other
        end

      _ ->
        look_os(path)
    end
  end

  defp look_os(path) do
    dir = Path.dirname(path)

    case File.lstat(dir) do
      {:error, :enoent} ->
        :absent

      {:error, :eacces} ->
        {:unavailable, "permission"}

      {:ok, %File.Stat{type: :symlink}} ->
        {:unavailable, "link"}

      {:ok, %File.Stat{type: :directory}} ->
        case File.lstat(path) do
          {:error, :enoent} -> :absent
          {:error, :eacces} -> {:unavailable, "permission"}
          {:ok, %File.Stat{type: :socket}} -> :socket
          {:ok, %File.Stat{type: :symlink}} -> {:unavailable, "link"}
          {:ok, _} -> {:unavailable, "not_socket"}
          {:error, _} -> {:unavailable, "path"}
        end

      _ ->
        {:unavailable, "path"}
    end
  end

  defp unit_pids(opts) do
    case Keyword.get(opts, :unit_pids) do
      fun when is_function(fun, 0) ->
        case fun.() do
          {:ok, list} when is_list(list) -> numbers(list)
          :error -> {:unavailable, "procs"}
          {:error, _} -> {:unavailable, "procs"}
          list when is_list(list) -> numbers(list)
          _ -> {:unavailable, "procs"}
        end

      _ ->
        read_procs(opts)
    end
  end

  defp numbers(list) do
    if Enum.all?(list, &is_integer/1) do
      {:ok, list}
    else
      {:unavailable, "procs"}
    end
  end

  defp read_procs(opts) do
    path =
      Keyword.get(
        opts,
        :unit_procs,
        Application.get_env(
          :mjolnir,
          :gateway_serving_unit_procs,
          "/sys/fs/cgroup/system.slice/mjolnir-gateway.service/cgroup.procs"
        )
      )

    case File.read(path) do
      {:ok, body} ->
        parts = String.split(body, ~r/\s+/, trim: true)

        parsed =
          Enum.map(parts, fn part ->
            case Integer.parse(part) do
              {n, ""} -> n
              _ -> :bad
            end
          end)

        numbers(parsed)

      _ ->
        {:unavailable, "procs"}
    end
  end

  defp converse(path, opts, before, deadline) do
    case seam(opts) do
      fun when is_function(fun, 1) ->
        case fun.({:request, before}) do
          {:ok, frame, peer} when is_binary(frame) and is_integer(peer) ->
            {:ok, frame, peer}

          {:ok, %{} = map, peer} when is_integer(peer) ->
            {:ok, Jason.encode!(map) <> "\n", peer}

          {:chunks, chunks, peer, gap} when is_list(chunks) and is_integer(peer) ->
            read_scripted(chunks, gap, peer, deadline)

          :timeout ->
            {:unavailable, "deadline"}

          {:error, :econnrefused} ->
            {:unavailable, "connect"}

          {:error, _} ->
            {:unavailable, "connect"}

          {:unavailable, word} ->
            {:unavailable, word}

          _ ->
            {:unavailable, "protocol"}
        end

      _ ->
        converse_os(path, deadline)
    end
  end

  defp read_scripted(chunks, gap, peer, deadline) do
    binary = IO.iodata_to_binary(chunks)

    if gap > 0 do
      left = deadline - System.monotonic_time(:millisecond)

      if left <= gap do
        {:unavailable, "deadline"}
      else
        Process.sleep(gap)
        accept_frame(binary, peer, deadline)
      end
    else
      accept_frame(binary, peer, deadline)
    end
  end

  defp accept_frame(binary, peer, deadline) do
    case frame_of(binary, deadline) do
      {:ok, frame} -> {:ok, frame, peer}
      other -> other
    end
  end

  defp converse_os(path, deadline) do
    left = max(deadline - System.monotonic_time(:millisecond), 0)
    connect_timeout = min(@connect_ms, left)

    case :gen_tcp.connect({:local, String.to_charlist(path)}, 0, [:binary, active: false], connect_timeout) do
      {:ok, socket} ->
        try do
          with :ok <- tcp_send(socket, @request),
               {:ok, peer} <- peer_pid(socket),
               {:ok, frame} <- recv_frame(socket, deadline, <<>>) do
            {:ok, frame, peer}
          else
            {:unavailable, word} -> {:unavailable, word}
            _ -> {:unavailable, "connect"}
          end
        after
          :gen_tcp.close(socket)
        end

      {:error, :timeout} ->
        {:unavailable, "deadline"}

      {:error, _} ->
        {:unavailable, "connect"}
    end
  end

  defp tcp_send(socket, data) do
    case :gen_tcp.send(socket, data) do
      :ok -> :ok
      _ -> {:unavailable, "connect"}
    end
  end

  defp peer_pid(socket) do
    # Linux SOL_SOCKET=1, SO_PEERCRED=17, struct ucred {pid, uid, gid}.
    case :inet.getopts(socket, [{:raw, 1, 17, 12}]) do
      {:ok, [{:raw, 1, 17, <<pid::native-unsigned-32, _::binary>>}]} when pid > 0 ->
        {:ok, pid}

      _ ->
        {:unavailable, "credentials"}
    end
  end

  defp recv_frame(socket, deadline, acc) do
    left = deadline - System.monotonic_time(:millisecond)

    cond do
      left <= 0 ->
        {:unavailable, "deadline"}

      byte_size(acc) > @frame_max ->
        {:unavailable, "frame"}

      true ->
        case :gen_tcp.recv(socket, 0, min(left, 1_000)) do
          {:ok, chunk} ->
            next = acc <> chunk

            if byte_size(next) > @frame_max do
              {:unavailable, "frame"}
            else
              case :binary.match(next, "\n") do
                :nomatch ->
                  recv_frame(socket, deadline, next)

                {pos, _} ->
                  <<frame::binary-size(^pos), "\n", rest::binary>> = next

                  if rest != "" do
                    {:unavailable, "trailing"}
                  else
                    case recv_eof(socket, deadline, <<>>) do
                      :ok -> {:ok, frame <> "\n"}
                      other -> other
                    end
                  end
              end
            end

          {:error, :closed} ->
            if :binary.match(acc, "\n") == :nomatch do
              {:unavailable, "truncated"}
            else
              {:unavailable, "protocol"}
            end

          {:error, :timeout} ->
            if System.monotonic_time(:millisecond) >= deadline do
              {:unavailable, "deadline"}
            else
              recv_frame(socket, deadline, acc)
            end

          _ ->
            {:unavailable, "connect"}
        end
    end
  end

  defp recv_eof(socket, deadline, acc) do
    left = deadline - System.monotonic_time(:millisecond)

    cond do
      left <= 0 ->
        {:unavailable, "deadline"}

      true ->
        case :gen_tcp.recv(socket, 0, min(left, 200)) do
          {:error, :closed} ->
            if acc == "", do: :ok, else: {:unavailable, "trailing"}

          {:ok, chunk} ->
            if chunk == "" do
              recv_eof(socket, deadline, acc)
            else
              {:unavailable, "trailing"}
            end

          {:error, :timeout} ->
            {:unavailable, "deadline"}

          _ ->
            {:unavailable, "connect"}
        end
    end
  end

  defp frame_of(binary, deadline) do
    cond do
      System.monotonic_time(:millisecond) >= deadline ->
        {:unavailable, "deadline"}

      byte_size(binary) > @frame_max ->
        {:unavailable, "frame"}

      true ->
        case :binary.split(binary, "\n") do
          [line, ""] -> {:ok, line <> "\n"}
          [_line, extra] when extra != "" -> {:unavailable, "trailing"}
          [_] -> {:unavailable, "truncated"}
        end
    end
  end

  defp seam(opts) do
    Keyword.get(opts, :serving) || Application.get_env(:mjolnir, :gateway_serving)
  end

  defp decode_checked(frame, questions) do
    line =
      case :binary.split(frame, "\n") do
        [line, ""] -> line
        [line] -> line
        _ -> :trailing
      end

    with line when is_binary(line) <- line,
         true <- byte_size(frame) <= @frame_max,
         {:ok, decoded} <- Jason.decode(line, objects: :ordered_objects),
         :ok <- duplicates(decoded),
         {:ok, object} <- reduce_object(decoded),
         {:ok, head, hosts} <- validate(object) do
      {:ok, %{head: head, hosts: hosts, answers: answer(hosts, questions)}}
    else
      :trailing -> {:unavailable, "trailing"}
      false -> {:unavailable, "frame"}
      {:error, _} -> {:unavailable, "truncated"}
      {:unavailable, word} -> {:unavailable, word}
      _ -> {:unavailable, "truncated"}
    end
  end

  defp duplicates(term), do: dup(term)

  defp dup(%Jason.OrderedObject{values: pairs}) do
    keys = Enum.map(pairs, &elem(&1, 0))

    if length(keys) == length(Enum.uniq(keys)) do
      Enum.reduce_while(pairs, :ok, fn {_, value}, :ok ->
        case dup(value) do
          :ok -> {:cont, :ok}
          other -> {:halt, other}
        end
      end)
    else
      {:unavailable, "duplicate"}
    end
  end

  defp dup(list) when is_list(list) do
    Enum.reduce_while(list, :ok, fn value, :ok ->
      case dup(value) do
        :ok -> {:cont, :ok}
        other -> {:halt, other}
      end
    end)
  end

  defp dup(_), do: :ok

  defp reduce_object(%Jason.OrderedObject{values: pairs}) do
    {:ok, Map.new(pairs, fn {key, value} -> {key, reduce_value(value)} end)}
  end

  defp reduce_object(_), do: {:unavailable, "truncated"}

  defp reduce_value(%Jason.OrderedObject{values: pairs}) do
    Map.new(pairs, fn {key, value} -> {key, reduce_value(value)} end)
  end

  defp reduce_value(list) when is_list(list), do: Enum.map(list, &reduce_value/1)
  defp reduce_value(other), do: other

  defp validate(object) when is_map(object) do
    with :ok <- no_error(object),
         :ok <- version(object),
         {:ok, instance} <- instance(object),
         {:ok, started, finished, rejected} <- reload(object),
         {:ok, generation, digest, apexes, hosts} <- applied(object),
         :ok <- generation_ok(generation, finished, rejected),
         :ok <- apex_cover(apexes, hosts),
         :ok <- winners(hosts) do
      head = %{
        instance: instance,
        started: started,
        finished: finished,
        generation: generation,
        digest: digest,
        rejected: rejected
      }

      {:ok, head, hosts}
    end
  end

  defp validate(_), do: {:unavailable, "truncated"}

  defp no_error(%{"error" => "too_large"}), do: {:unavailable, "too_large"}
  defp no_error(%{"error" => _}), do: {:unavailable, "error"}
  defp no_error(_), do: :ok

  defp version(%{"v" => 1}), do: :ok
  defp version(%{"v" => _}), do: {:unavailable, "v"}
  defp version(_), do: {:unavailable, "field"}

  defp instance(%{"instance" => id}) when is_binary(id) do
    if Regex.match?(@instance, id), do: {:ok, id}, else: {:unavailable, "type"}
  end

  defp instance(%{"instance" => _}), do: {:unavailable, "type"}
  defp instance(_), do: {:unavailable, "field"}

  defp reload(%{"reload" => reload}) when is_map(reload) do
    with {:ok, started} <- count(reload["started"]),
         {:ok, finished} <- count(reload["finished"]),
         true <- finished == started or finished == started - 1,
         {:ok, rejected} <- rejected(reload["rejected"], finished) do
      {:ok, started, finished, rejected}
    else
      false -> {:unavailable, "counters"}
      other -> other
    end
  end

  defp reload(%{"reload" => _}), do: {:unavailable, "type"}
  defp reload(_), do: {:unavailable, "field"}

  defp count(n) when is_integer(n) and n >= 0 and n <= @count_max, do: {:ok, n}
  defp count(n) when is_integer(n), do: {:unavailable, "counters"}
  defp count(nil), do: {:unavailable, "field"}
  defp count(_), do: {:unavailable, "type"}

  defp rejected(nil, _), do: {:ok, nil}

  defp rejected(%{"attempt" => n, "kind" => kind}, finished) when is_binary(kind) do
    cond do
      kind not in @kinds -> {:unavailable, "kind"}
      not is_integer(n) or n < 0 or n > @count_max -> {:unavailable, "rejected"}
      n != finished -> {:unavailable, "rejected"}
      true -> {:ok, %{attempt: n, kind: kind}}
    end
  end

  defp rejected(%{"attempt" => _, "kind" => _}, _), do: {:unavailable, "type"}
  defp rejected(_, _), do: {:unavailable, "rejected"}

  defp generation_ok(generation, finished, _) when generation > finished,
    do: {:unavailable, "generation"}

  defp generation_ok(generation, finished, nil) do
    if generation == finished, do: :ok, else: {:unavailable, "rejected"}
  end

  defp generation_ok(generation, finished, %{attempt: _}) do
    if generation < finished, do: :ok, else: {:unavailable, "generation"}
  end

  defp applied(%{"applied" => applied}) when is_map(applied) do
    with {:ok, generation} <- count(applied["generation"]),
         {:ok, digest} <- digest(applied["digest"]),
         {:ok, apexes} <- apexes(applied["apexes"]),
         {:ok, hosts} <- hosts(applied["hosts"]) do
      {:ok, generation, digest, apexes, hosts}
    end
  end

  defp applied(%{"applied" => _}), do: {:unavailable, "type"}
  defp applied(_), do: {:unavailable, "field"}

  defp digest(value) when is_binary(value) do
    if Regex.match?(@digest, value), do: {:ok, value}, else: {:unavailable, "digest"}
  end

  defp digest(_), do: {:unavailable, "digest"}

  defp apexes(list) when is_list(list) and list != [] do
    parsed =
      Enum.reduce_while(list, [], fn
        %{"suffix" => suffix, "fallthrough" => fall}, acc
        when is_binary(suffix) and is_binary(fall) ->
          cond do
            byte_size(suffix) > 253 or not hostname?(suffix) ->
              {:halt, {:unavailable, "apex"}}

            fall not in @fallthroughs ->
              {:halt, {:unavailable, "apex"}}

            true ->
              {:cont, [%{suffix: suffix, fallthrough: fall} | acc]}
          end

        _, _ ->
          {:halt, {:unavailable, "apex"}}
      end)

    case parsed do
      {:unavailable, word} ->
        {:unavailable, word}

      rows ->
        rows = Enum.reverse(rows)
        suffixes = Enum.map(rows, & &1.suffix)

        if length(suffixes) == length(Enum.uniq(suffixes)) do
          {:ok, rows}
        else
          {:unavailable, "apex"}
        end
    end
  end

  defp apexes(_), do: {:unavailable, "apex"}

  defp hosts(list) when is_list(list) do
    parsed =
      Enum.reduce_while(list, [], fn host, acc ->
        case one_host(host) do
          {:ok, row} -> {:cont, [row | acc]}
          other -> {:halt, other}
        end
      end)

    case parsed do
      {:unavailable, _} = err -> err
      rows -> {:ok, Enum.reverse(rows)}
    end
  end

  defp hosts(_), do: {:unavailable, "host"}

  defp one_host(%{"kind" => "route"} = host) do
    with {:ok, fqdn, source, backend, serving} <- fields(host),
         {:ok, tcp, unix} <- endpoint_of(host) do
      {:ok,
       %{
         fqdn: fqdn,
         kind: :route,
         source: source,
         backend: backend,
         serving: serving,
         tcp: tcp,
         unix: unix
       }}
    end
  end

  defp one_host(%{"kind" => "alias"} = host) do
    with {:ok, fqdn, source, backend, serving} <- fields(host) do
      if Map.has_key?(host, "tcp") or Map.has_key?(host, "unix") do
        {:unavailable, "endpoint"}
      else
        {:ok,
         %{
           fqdn: fqdn,
           kind: :alias,
           source: source,
           backend: backend,
           serving: serving,
           tcp: nil,
           unix: nil
         }}
      end
    end
  end

  defp one_host(host) when is_map(host) do
    cond do
      Map.has_key?(host, "kind") and host["kind"] not in ["route", "alias"] ->
        {:unavailable, "type"}

      Enum.all?(["fqdn", "kind", "source", "backend", "serving"], &Map.has_key?(host, &1)) ->
        {:unavailable, "type"}

      true ->
        {:unavailable, "field"}
    end
  end

  defp one_host(_), do: {:unavailable, "host"}

  defp fields(%{
         "fqdn" => fqdn,
         "source" => source,
         "backend" => backend,
         "serving" => serving
       })
       when is_binary(fqdn) and is_binary(source) and is_binary(backend) and is_boolean(serving) do
    cond do
      byte_size(fqdn) > 507 or not hostname?(fqdn) -> {:unavailable, "host"}
      source == "" -> {:unavailable, "host"}
      backend == "" -> {:unavailable, "endpoint"}
      true -> {:ok, fqdn, source, backend, serving}
    end
  end

  defp fields(host) when is_map(host) do
    if Enum.all?(["fqdn", "source", "backend", "serving"], &Map.has_key?(host, &1)),
      do: {:unavailable, "type"},
      else: {:unavailable, "field"}
  end

  defp endpoint_of(%{"tcp" => tcp, "unix" => unix}) when not is_nil(tcp) and not is_nil(unix),
    do: {:unavailable, "endpoint"}

  defp endpoint_of(%{"tcp" => tcp}) when is_map(tcp) do
    with {:ok, ip} <- parse_ip(tcp["ip"]),
         {:ok, port} <- port(tcp["port"]),
         {:ok, scope} <- scope(tcp) do
      if scope == :none do
        {:ok, %{ip: ip, port: port}, nil}
      else
        {:ok, %{ip: ip, port: port, scope: scope}, nil}
      end
    end
  end

  defp endpoint_of(%{"unix" => path}) when is_binary(path) and path != "" do
    if String.starts_with?(path, "/"), do: {:ok, nil, path}, else: {:unavailable, "endpoint"}
  end

  defp endpoint_of(%{"tcp" => _}), do: {:unavailable, "type"}
  defp endpoint_of(_), do: {:unavailable, "endpoint"}

  defp parse_ip(ip) when is_binary(ip) do
    case :inet.parse_address(String.to_charlist(ip)) do
      {:ok, tuple} -> {:ok, tuple |> :inet.ntoa() |> to_string()}
      _ -> {:unavailable, "endpoint"}
    end
  end

  defp parse_ip(_), do: {:unavailable, "endpoint"}

  defp port(n) when is_integer(n) and n >= 0 and n <= 65535, do: {:ok, n}
  defp port(n) when is_integer(n), do: {:unavailable, "endpoint"}
  defp port(_), do: {:unavailable, "type"}

  defp scope(%{"scope" => n}) when is_integer(n) and n >= 1 and n <= 0xFFFFFFFF, do: {:ok, n}
  defp scope(%{"scope" => _}), do: {:unavailable, "endpoint"}
  defp scope(_), do: {:ok, :none}

  defp hostname?(value), do: Regex.match?(@host_chars, value)

  defp apex_cover(apexes, hosts) do
    suffixes = Enum.map(apexes, & &1.suffix)

    ok =
      Enum.all?(hosts, fn host ->
        Enum.any?(suffixes, fn suffix ->
          host.fqdn == suffix or String.ends_with?(host.fqdn, "." <> suffix)
        end)
      end)

    if ok, do: :ok, else: {:unavailable, "host"}
  end

  defp winners(hosts) do
    by_name = Enum.group_by(hosts, & &1.fqdn)

    ok =
      Enum.all?(by_name, fn {_name, rows} ->
        case exclusive(rows) do
          {:ok, index} ->
            Enum.with_index(rows) |> Enum.all?(fn {row, i} -> row.serving == (i == index) end)

          :error ->
            false
        end
      end)

    if ok, do: :ok, else: {:unavailable, "serving"}
  end

  defp exclusive(rows) do
    unix = Enum.any?(rows, &is_binary(&1.unix))

    cond do
      unix and length(rows) != 1 ->
        :error

      unix ->
        {:ok, 0}

      true ->
        case Enum.find_index(rows, &(&1.kind == :route)) do
          nil ->
            case Enum.find_index(rows, &(&1.kind == :alias)) do
              nil -> :error
              index -> {:ok, index}
            end

          index ->
            {:ok, index}
        end
    end
  end

  defp answer(hosts, questions) do
    %{}
    |> maybe_served(hosts, Map.get(questions, :served_alone))
    |> maybe_points(hosts, Map.get(questions, :points_to))
    |> maybe_generated(hosts, Map.get(questions, :generated_equals))
  end

  defp maybe_served(acc, _hosts, nil), do: acc

  defp maybe_served(acc, hosts, list) when is_list(list) do
    Map.put(acc, :served_alone, Enum.all?(list, &served?(hosts, &1)))
  end

  defp maybe_served(acc, hosts, target), do: Map.put(acc, :served_alone, served?(hosts, target))

  defp served?(hosts, {fqdn, ip, port}) when is_binary(fqdn) and is_binary(ip) and is_integer(port) do
    rows = Enum.filter(hosts, &(&1.fqdn == fqdn))
    marked = Enum.find(rows, & &1.serving)

    routes = Enum.filter(rows, &(&1.kind == :route))

    match?(%{kind: :route}, marked) and routes != [] and
      Enum.all?(routes, fn row ->
        row.tcp != nil and row.unix == nil and not Map.has_key?(row.tcp, :scope) and
          row.tcp.ip == ip and row.tcp.port == port
      end)
  end

  defp served?(_, _), do: false

  defp maybe_points(acc, _hosts, nil), do: acc

  defp maybe_points(acc, hosts, ip) when is_binary(ip) do
    hit =
      Enum.any?(hosts, fn
        %{kind: :route, tcp: %{scope: _}} ->
          true

        %{kind: :route, tcp: %{ip: ^ip}} ->
          true

        _ ->
          false
      end)

    Map.put(acc, :points_to, hit)
  end

  defp maybe_points(acc, _, _), do: Map.put(acc, :points_to, true)

  defp maybe_generated(acc, _hosts, nil), do: acc

  defp maybe_generated(acc, hosts, {source, routes}) when is_binary(source) and is_list(routes) do
    got =
      for %{source: ^source} = row <- hosts do
        case row do
          %{kind: :route, tcp: %{ip: ip, port: port}} ->
            if Map.has_key?(row.tcp, :scope), do: :scoped, else: {row.fqdn, ip, port}

          _ ->
            :other
        end
      end

    wanted = Enum.map(routes, fn {fqdn, ip, port} -> {fqdn, ip, port} end)
    Map.put(acc, :generated_equals, Enum.sort(got) == Enum.sort(wanted))
  end

  defp maybe_generated(acc, _, _), do: Map.put(acc, :generated_equals, false)

  defp cross(%{head: head} = reduced, %{instance: inst, generation: gen, digest: digest}) do
    if head.instance == inst and head.generation == gen and head.digest != digest do
      {:unavailable, "contradiction"}
    else
      {:ok, %{head: head, answers: reduced.answers}}
    end
  end

  defp cross(%{head: head, answers: answers}, _), do: {:ok, %{head: head, answers: answers}}
end
