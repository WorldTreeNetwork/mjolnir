defmodule Mjolnir.CallIngress.Plug do
  @moduledoc """
  The terminal plug of the TLS-only call ingress listener (advise d29b586e §§1, 2, 4).

  It is the ONLY plug on that listener: no API router, Auth, operator or AIE pipeline. Every
  request ends here, on every request of a keep-alive or pipelined connection.

  The scheme is a fact about the listener: only the gateway's TLS side can dial this socket
  (custody: `Mjolnir.CallIngress.Custody`), so every request on it is external HTTPS. The
  authority is checked per request:

    * exactly one raw `Host`, canonical, whose host is the configured call host and whose port
      (omitted = HTTPS default 443, never the configured port, never Bandit's Unix port 0 or the
      plain-HTTP 80) equals the configured public port;
    * the adapter's parsed authority must agree with that `Host` in host AND port, so an
      absolute-form request target cannot substitute another host or port. On this transport
      Bandit derives `conn.port` as the stated port or 80; that is compared for agreement only
      and never used as the external port.

  `Forwarded` and every `X-Forwarded-*` header (including the one the gateway may rewrite on a
  connection's first request) are never read.

  Body-bearing and upgrade requests (nonzero or repeated `Content-Length`, any
  `Transfer-Encoding`, `Expect`, `Upgrade`/`Connection: upgrade`, `CONNECT`) get the fixed 404
  with `Connection: close`: Bandit then neither drains the body (`ensure_completed` skips when
  keepalive is false) nor dispatches the pipelined tail. A zero `Content-Length` is accepted.

  Everything else is `Mjolnir.API.CallOriginPlug.serve/1`: GET/HEAD, empty query, `/call`,
  `/call/` or a manifested asset of the loaded page; otherwise the same fixed deny.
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
