defmodule Mjolnir.API.CallOriginPlug do
  @moduledoc """
  The call page's route boundary (add-call-e2ee amendment §2, advise 38840270 A2).

  Runs immediately after `Plug.Logger`, before body parsing, vanity hosts, AIE
  and Auth.

    * The call host is selected only by trusted configuration
      (`MJOLNIR_CALL_ORIGIN`), compared with `conn.host` (and the port when the
      origin names one). `X-Forwarded-Host` and `Forwarded` are never read.
      The gateway must pass the original `Host` through for the call host.
    * On the call host EVERY request halts here. Only `GET`/`HEAD` with an empty
      query and no upgrade, on the raw (undecoded) paths `/call`, `/call/`
      (the same shell, no redirect) and `/call/assets/<build-id>/<name>` for a
      manifested name, are served. Everything else is 404 with no detail.
    * On any other host — or when no call origin is configured — call paths
      are refused here with 404, so they never reach Auth (which would answer
      401) and there is no API-origin fallback.
    * No response sets a cookie.
  """

  @behaviour Plug
  import Plug.Conn
  alias Mjolnir.CallPage

  @asset ~r/\A\/call\/assets\/([0-9a-f]{16,64})\/([A-Za-z0-9_-][A-Za-z0-9._-]{0,127})\z/

  @impl true
  def init(opts), do: opts

  @impl true
  def call(conn, _opts) do
    origin = CallPage.origin()

    cond do
      origin != nil and call_host?(conn, origin) -> serve(conn)
      call_path?(conn.request_path) -> deny(conn, nil)
      true -> conn
    end
  end

  @doc false
  def call_path?(path),
    do:
      path == "/call" or String.starts_with?(path, "/call/") or
        Regex.match?(~r/\A\/call[;%\\.]/, path)

  defp call_host?(conn, {_scheme, host, port}) do
    String.downcase(conn.host || "") == host and (port == nil or conn.port == port)
  end

  defp serve(conn) do
    page =
      case CallPage.page() do
        {:ok, page} -> page
        {:error, _} -> nil
      end

    cond do
      page == nil -> deny(conn, nil)
      conn.method not in ["GET", "HEAD"] -> deny(conn, page)
      conn.query_string != "" -> deny(conn, page)
      upgrade?(conn) -> deny(conn, page)
      conn.request_path in ["/call", "/call/"] -> shell(conn, page)
      true -> asset(conn, page)
    end
  end

  defp upgrade?(conn) do
    get_req_header(conn, "upgrade") != [] or
      Enum.any?(
        get_req_header(conn, "connection"),
        &(&1 |> String.downcase() |> String.contains?("upgrade"))
      )
  end

  defp shell(conn, page) do
    relays = CallPage.relays()

    conn
    |> headers(page, :shell, relays)
    |> put_resp_content_type("text/html", "utf-8")
    |> send_resp(200, CallPage.render_shell(page, relays))
    |> halt()
  end

  defp asset(conn, page) do
    with [_, build_id, name] <- Regex.run(@asset, conn.request_path),
         true <- build_id == page.build_id,
         {bytes, type} <- Map.get(page.assets, name) do
      conn
      |> headers(page, :asset, CallPage.relays())
      |> put_resp_header("content-type", content_type(type))
      |> send_resp(200, bytes)
      |> halt()
    else
      _ -> deny(conn, page)
    end
  end

  defp content_type(type)
       when type in ["text/javascript", "text/css", "text/html", "text/plain", "application/json"],
       do: type <> "; charset=utf-8"

  defp content_type(type), do: type

  defp headers(conn, page, kind, relays) do
    Enum.reduce(CallPage.response_headers(page, kind, relays), conn, fn {k, v}, c ->
      put_resp_header(c, k, v)
    end)
  end

  defp deny(conn, page) do
    conn =
      if page,
        do: headers(conn, page, :deny, CallPage.relays()),
        else:
          conn
          |> put_resp_header("cache-control", "no-store")
          |> put_resp_header("x-content-type-options", "nosniff")
          |> put_resp_header("referrer-policy", "no-referrer")

    conn
    |> put_resp_content_type("text/plain", "utf-8")
    |> send_resp(404, "not found")
    |> halt()
  end
end
