defmodule Mjolnir.CallIngress.Plug do
  @moduledoc """
  The terminal plug of the TLS-only call ingress listener (advise d29b586e §§1, 2, 4).

  It is the ONLY plug on that listener: no API router, Auth, operator or AIE pipeline. Every
  request ends here, on every request of a keep-alive or pipelined connection.

  The scheme is a fact about the listener: only the gateway's TLS side can dial this socket
  (custody: `Mjolnir.CallIngress.Custody`), so every request on it is external HTTPS. The
  authority is checked per request by TWO distinct checks (finite target-normalization
  amendment 3dd152c3, advise d7482373); neither replaces the other:

    * exactly one parser-delivered `Host` field (Bandit lowercases header names and trims field
      whitespace; this is not a check of raw wire octets), valid under CallPage's canonical
      grammar (DNS name case-insensitive; no empty or zero-padded port), naming the configured
      call host with a port (omitted = HTTPS default 443) equal to the configured public port;
    * the adapter's hostname (case-insensitive) and numeric port agree with that `Host`, using
      the parser-side default 80 that Bandit applies on this plain transport. That default is
      compared for agreement only and is never the external port.

  The request-target is NOT matched byte for byte. Before this plug runs, Bandit has dropped
  any fragment, collapsed an empty query, read an absolute-form port numerically (`host:` is
  absent, `:00080` is 80) and ignored the target scheme's case and value. So an absolute-form
  target cannot select another host or port, but its spelling is not validated: e.g. with a bare
  `Host` and public port 443, `http://host:80/call` is served while `http://host:443/call` is
  denied. Every accepted alias reaches only the same closed shell/asset map.

  `Forwarded` and every `X-Forwarded-*` header (including the one the gateway may rewrite on a
  connection's first request) are never read.

  Body-bearing and upgrade requests (nonzero or repeated `Content-Length`, any
  `Transfer-Encoding`, `Expect`, `Upgrade`/`Connection: upgrade`, `CONNECT`) get the fixed 404
  with `Connection: close`: Bandit then neither drains the body (`ensure_completed` skips when
  keepalive is false) nor dispatches the pipelined tail. A zero `Content-Length` is accepted.

  Everything else is `Mjolnir.API.CallOriginPlug.serve/1`: GET/HEAD, an empty adapter query,
  and an adapter `request_path` of exactly `/call`, `/call/` or a manifested asset of the loaded
  page (no decoding or dot-segment normalization); otherwise the same fixed deny.
  """

  @behaviour Plug
  import Plug.Conn
  alias Mjolnir.API.CallOriginPlug
  alias Mjolnir.CallPage

  @impl true
  def init(%{host: host, port: port} = opts) when is_binary(host) and port in 1..65_535, do: opts

  @impl true
  def call(conn, %{host: host, port: port}) do
    cond do
      framed_body?(conn) or upgrade?(conn) -> CallOriginPlug.deny(conn, close: true)
      authority?(conn, host, port) -> CallOriginPlug.serve(conn)
      true -> CallOriginPlug.deny(conn)
    end
  end

  defp framed_body?(conn) do
    get_req_header(conn, "content-length") not in [[], ["0"]] or
      get_req_header(conn, "transfer-encoding") != [] or
      get_req_header(conn, "expect") != []
  end

  defp upgrade?(conn) do
    conn.method == "CONNECT" or get_req_header(conn, "upgrade") != [] or
      Enum.any?(
        get_req_header(conn, "connection"),
        &(&1 |> String.downcase() |> String.contains?("upgrade"))
      )
  end

  @doc false
  def authority?(conn, host, port) do
    with [raw] <- get_req_header(conn, "host"),
         {:ok, ^host, stated} <- CallPage.parse_authority(raw) do
      (stated || 443) == port and String.downcase(conn.host || "") == host and
        conn.port == (stated || 80)
    else
      _ -> false
    end
  end
end
