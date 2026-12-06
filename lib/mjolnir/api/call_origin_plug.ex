defmodule Mjolnir.API.CallOriginPlug do
  @moduledoc """
  The call page's route boundary (add-call-e2ee amendment §2, advise 38840270 A2).

  Runs immediately after `Plug.Logger`, before body parsing, vanity hosts, AIE
  and Auth.

    * The call origin is selected only by trusted configuration
      (`MJOLNIR_CALL_ORIGIN`) and must equal the request's origin EXACTLY:
      scheme, host and port (an omitted port is the scheme default, never a
      wildcard). The request origin is built from connection facts only:
        - authority: the single parser-delivered `Host` header, canonical, whose
          hostname equals the adapter's `conn.host` (an absolute-form target cannot
          name another host; its port and spelling are not compared here);
        - scheme: the connection's own scheme (direct TLS, or explicit local
          http). `X-Forwarded-Proto` is never trusted: a request from a configured
          ingress peer (`MJOLNIR_CALL_INGRESS_PEERS`) is denied on the call host
          (trusted-proxy mode unsupported, review 7751cdb2 R1b).
      `Forwarded`, `X-Forwarded-*` are never read.
      See `docs/runbooks/call-page-ingress.md`.
    * On the call host EVERY request halts here. Only `GET`/`HEAD` with an empty
      adapter query and no upgrade, on the adapter's undecoded `request_path`
      (the parser has already dropped any fragment and collapsed an empty `?`;
      no decoding or dot-segment normalization) of exactly `/call`, `/call/`
      (the same shell, no redirect) and `/call/assets/<build-id>/<name>` for a
      manifested name, are served. Everything else is 404 with no detail.
    * On any other host — or when no call origin is configured — call paths
      are refused here with 404, so they never reach Auth (which would answer
      401) and there is no API-origin fallback.
    * No response sets a cookie. Every 404 carries the same fixed safe deny
      policy, whether or not a page is loaded.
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
      origin != nil and request_origin(conn) == origin -> serve(conn)
      configured_call_host?(conn) -> deny(conn)
      call_path?(conn.request_path) -> deny(conn)
      true -> conn
    end
  end

  # An invalid request origin must not turn the call host into an API host.
  # Parse configuration independently of ingress validity so a bad ingress setting
  # cannot make requests for an otherwise valid configured call host fall through.
  defp configured_call_host?(conn) do
    case CallPage.parse_origin(Application.get_env(:mjolnir, :call_origin)) do
      {_, host, _} ->
        String.downcase(conn.host || "") == host or
          Enum.any?(get_req_header(conn, "host"), fn raw ->
            case CallPage.parse_authority(raw) do
              {:ok, ^host, _} -> true
              _ -> false
            end
          end)

      _ ->
        false
    end
  end

  @doc false
  def call_path?(path),
    do:
      path == "/call" or String.starts_with?(path, "/call/") or
        Regex.match?(~r/\A\/call[;%\\.]/, path)

  @doc false
  # The request's origin from trusted connection facts, or nil.
  def request_origin(conn) do
    with [raw] <- get_req_header(conn, "host"),
         {:ok, host, port} <- CallPage.parse_authority(raw),
         true <- host == String.downcase(conn.host || ""),
         {:ok, scheme} <- request_scheme(conn) do
      {scheme, host, port || CallPage.default_port(scheme)}
    else
      _ -> nil
    end
  end

  # Trusted-proxy mode is UNSUPPORTED (review 7751cdb2 R1b): the gateway rewrites
  # X-Forwarded-Proto only on a connection's first request and raw-copies later ones, so the
  # header is never a scheme fact. A request from a configured ingress peer therefore has no
  # usable scheme and is denied on the call host. Supported: direct TLS (the connection's own
  # scheme) and explicit local http testing. Proposal: docs/runbooks/call-page-ingress.md.
  defp request_scheme(conn) do
    {:ok, peers} = CallPage.ingress_peers()
    if conn.remote_ip in peers, do: :error, else: {:ok, Atom.to_string(conn.scheme)}
  end

  @doc false
  # The page surface itself, shared with the terminal ingress plug (Mjolnir.CallIngress.Plug),
  # which has already established the origin by its own listener-bound rule.
  def serve(conn) do
    page =
      case CallPage.page() do
        {:ok, page} -> page
        {:error, _} -> nil
      end

    cond do
      page == nil -> deny(conn)
      conn.method not in ["GET", "HEAD"] -> deny(conn)
      conn.query_string != "" -> deny(conn)
      upgrade?(conn) -> deny(conn)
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
      _ -> deny(conn)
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

  # One fixed policy for every refusal: it must not depend on whether a page loaded, so a wrong
  # host, a disabled origin and a missing/invalid page are all denied identically.
  @deny_headers [
    {"cache-control", "no-store"},
    {"content-security-policy",
     "default-src 'none'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'"},
    {"cross-origin-opener-policy", "same-origin"},
    {"cross-origin-resource-policy", "same-origin"},
    {"permissions-policy", "camera=(), microphone=(), display-capture=()"},
    {"referrer-policy", "no-referrer"},
    {"x-content-type-options", "nosniff"}
  ]

  @doc false
  def deny_headers, do: @deny_headers

  @doc false
  # `close: true` adds `connection: close`: Bandit then skips draining the request body and
  # dispatches no pipelined tail (used by the ingress plug for body/upgrade requests).
  def deny(conn, opts \\ []) do
    @deny_headers
    |> then(&if(opts[:close], do: [{"connection", "close"} | &1], else: &1))
    |> Enum.reduce(conn, fn {k, v}, c -> put_resp_header(c, k, v) end)
    |> put_resp_content_type("text/plain", "utf-8")
    |> send_resp(404, "not found")
    |> halt()
  end
end
