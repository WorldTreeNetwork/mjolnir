defmodule Mjolnir.CallIngressWire do
  @moduledoc """
  Raw HTTP/1.1 wire client for the C3 runtime packets (R2 Linux custody, R3 gateway → Bandit).

  Same semantics as the accepted reader in `test/mjolnir/call_ingress_test.exs` (that file is not
  changed): one parsed response per expected method, data after a response retained for the next
  read, an orderly close reported as `:closed`, an idle timeout a failure (never "closed"). The
  transport is `{:gen_tcp, socket}` (Unix or TCP) or `{:ssl, socket}` (TLS through the gateway).
  """
  import ExUnit.Assertions

  @type conn :: {:gen_tcp | :ssl, term()}

  def req(method, target, host, extra \\ []) do
    hosts = if host == nil, do: [], else: List.wrap(host) |> Enum.map(&"host: #{&1}\r\n")
    "#{method} #{target} HTTP/1.1\r\n#{hosts}#{Enum.map(extra, &"#{&1}\r\n")}\r\n"
  end

  def send!({mod, s}, data), do: :ok = mod.send(s, data)

  def exchange(conn, data, methods, timeout \\ 5000) do
    send!(conn, data)
    read(conn, methods, timeout)
  end

  def read(conn, methods, timeout \\ 5000),
    do: read(conn, methods, Process.delete({:wire_tail, conn}) || "", [], timeout)

  defp read(conn, [], buf, acc, _t) do
    Process.put({:wire_tail, conn}, buf)
    Enum.reverse(acc)
  end

  defp read({mod, s} = conn, [m | ms] = all, buf, acc, t) do
    case parse(buf, m) do
      {:ok, resp, rest} ->
        read(conn, ms, rest, [resp | acc], t)

      :more ->
        case mod.recv(s, 0, t) do
          {:ok, more} ->
            read(conn, all, buf <> more, acc, t)

          {:error, :closed} ->
            Process.put({:wire_closed, conn}, true)
            Process.put({:wire_tail, conn}, buf)
            Enum.reverse([:closed | acc])

          {:error, :timeout} ->
            flunk("wire reader timed out after #{t} ms; the peer did not answer or close")

          {:error, reason} ->
            flunk("wire reader failed: #{inspect(reason)}")
        end
    end
  end

  def parse(buf, method) do
    with [head, rest] <- :binary.split(buf, "\r\n\r\n") do
      [status_line | lines] = String.split(head, "\r\n")
      [<<"HTTP/1.", _>>, code | _] = String.split(status_line, " ")

      headers =
        Enum.map(lines, fn l ->
          [k, v] = String.split(l, ":", parts: 2)
          {String.downcase(k), String.trim(v)}
        end)

      len =
        if method == "HEAD",
          do: 0,
          else:
            String.to_integer(List.keyfind(headers, "content-length", 0, {nil, "0"}) |> elem(1))

      if byte_size(rest) >= len do
        <<body::binary-size(^len), tail::binary>> = rest

        {:ok, %{status: String.to_integer(code), headers: headers, body: body, method: method},
         tail}
      else
        :more
      end
    else
      _ -> :more
    end
  end

  def header(resp, k), do: resp.headers |> List.keyfind(k, 0, {k, nil}) |> elem(1)

  @doc "No response on these paths ever sets a cookie, redirects or challenges."
  def assert_safe(%{headers: h}),
    do:
      for(
        k <- ["set-cookie", "location", "www-authenticate"],
        do: refute(List.keymember?(h, k, 0))
      )

  def assert_safe(:closed), do: :ok

  @doc "The controller's fixed deny: 404, body `not found`, and every deny header."
  def denied?(%{status: 404, body: "not found"} = r),
    do: Enum.all?(Mjolnir.API.CallOriginPlug.deny_headers(), fn {k, v} -> header(r, k) == v end)

  def denied?(_), do: false

  def statuses(resps),
    do:
      Enum.map(resps, fn
        %{status: c} -> c
        :closed -> :closed
      end)

  @doc "True when the peer closed and nothing unparsed is pending."
  def closed?({mod, s} = conn, t \\ 3000) do
    (Process.get({:wire_tail, conn}) || "") == "" and
      (Process.get({:wire_closed, conn}, false) or
         case mod.recv(s, 0, t) do
           {:error, :closed} ->
             Process.put({:wire_closed, conn}, true)
             true

           _ ->
             false
         end)
  end

  def no_date(r), do: Enum.reject(r.headers, &match?({"date", _}, &1))
end
