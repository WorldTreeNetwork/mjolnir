defmodule Mjolnir.CallPage.Preflight do
  @moduledoc """
  Would this release start with the call settings it was handed? (call delivery review
  2026-12-26, findings 1, 4 and 5.)

  `Mjolnir.Application.start/2` refuses to start on a missing page, a missing or invalid relay
  list or an invalid ingress configuration. That is checked only after systemd has stopped the
  previous controller, and an automatic rollback reads the same settings file. So the release
  tooling asks first, without starting anything:

      bin/mjolnir eval 'Mjolnir.CallPage.Preflight.print()'

  run with the environment the unit will have (`scripts/release_control.py`, `preflight`). The
  release's config provider has already turned that environment into application config, and
  `report/0` then calls the same three checks startup does. Nothing is bound, written or started.

  The report is a bounded status. It carries the call host and socket path, which are public
  facts, and a digest of the call variables this process actually received, so the caller can
  tell whether its own reading of the settings file is what systemd delivered. It never carries
  the environment.

  `@contract` is the version of this report. A release without this module cannot answer, and
  the tooling refuses to run it with the call origin on.
  """

  alias Mjolnir.CallIngress
  alias Mjolnir.CallPage

  @contract 1
  @marker "MJOLNIR_CALL_PREFLIGHT "

  # Variable, and the application key config/runtime.exs copies it to.
  @vars [
    {"MJOLNIR_CALL_INGRESS_PEERS", :call_ingress_peers},
    {"MJOLNIR_CALL_ORIGIN", :call_origin},
    {"MJOLNIR_CALL_RELAYS", :call_relays},
    {"MJOLNIR_CALL_TLS_INGRESS_GROUP", :call_tls_ingress_group},
    {"MJOLNIR_CALL_TLS_INGRESS_OWNER", :call_tls_ingress_owner},
    {"MJOLNIR_CALL_TLS_INGRESS_SOCKET", :call_tls_ingress_socket}
  ]

  @doc "The line the release tooling reads. One line, one JSON object."
  def print, do: IO.puts(@marker <> Jason.encode!(report()))

  @doc false
  def marker, do: @marker

  @doc """
  The status map.

    * `startable` — the three startup checks pass, so `Mjolnir.Application.start/2` would get
      past them. True when the call surface is off.
    * `complete` — on, and fully usable: a canonical https origin, the page, a valid relay list,
      a valid ingress socket, and no trusted-proxy peers (unsupported). `enable` requires this.
    * `applied` — application config equals the process environment for every call variable.
      False means the config provider did not run, so nothing else here can be trusted.
    * `settings_sha256` — sha256 over `NAME=value\\n` for each non-empty call variable in the
      process environment, in name order.
  """
  def report do
    page = page()
    relays = relays()
    ingress = ingress()
    origin = origin()

    peers =
      if blank?(Application.get_env(:mjolnir, :call_ingress_peers)), do: "unset", else: "set"

    startable = Enum.all?([page.start, relays.start, ingress.start])

    %{
      contract: @contract,
      enabled: CallPage.enabled?(),
      applied: applied?(),
      settings_sha256: settings_digest(),
      startable: startable,
      complete:
        CallPage.enabled?() and startable and origin.status == "ok" and page.status == "ok" and
          relays.status == "ok" and ingress.status == "ok" and peers == "unset",
      origin: origin.status,
      host: origin[:host],
      port: origin[:port],
      page: page.status,
      build_id: page[:build_id],
      relays: relays.status,
      relay_count: relays.count,
      ingress: ingress.status,
      socket: ingress[:socket],
      owner: ingress[:owner],
      group: ingress[:group],
      peers: peers
    }
  end

  # `start`: does the startup check for this part pass? `status`: what the part is.
  defp page do
    start = passes?(&CallPage.require_page!/0)

    case CallPage.page() do
      {:ok, %{build_id: id}} -> %{start: start, status: "ok", build_id: id}
      {:error, :not_embedded} -> %{start: start, status: "absent"}
      {:error, reason} when is_atom(reason) -> %{start: start, status: "error:#{reason}"}
      _ -> %{start: start, status: "error:unknown"}
    end
  end

  defp relays do
    list = CallPage.relays()

    status =
      cond do
        blank?(Application.get_env(:mjolnir, :call_relays)) -> "unset"
        list == [] -> "invalid"
        true -> "ok"
      end

    %{start: passes?(&CallPage.require_relays!/0), status: status, count: length(list)}
  end

  defp ingress do
    case CallIngress.Config.load() do
      :disabled ->
        %{start: true, status: "disabled"}

      {:ok, cfg} ->
        %{start: true, status: "ok", socket: cfg.path, owner: cfg.owner, group: cfg.group}

      {:error, reason} when is_atom(reason) ->
        %{start: false, status: "error:#{reason}"}

      _ ->
        %{start: false, status: "error:unknown"}
    end
  end

  defp origin do
    text = Application.get_env(:mjolnir, :call_origin)

    case {blank?(text), CallPage.parse_origin(text)} do
      {true, _} -> %{status: "unset"}
      {_, {"https", host, port}} -> %{status: "ok", host: host, port: port}
      {_, {"http", host, port}} -> %{status: "local-http", host: host, port: port}
      _ -> %{status: "invalid"}
    end
  end

  defp passes?(check) do
    check.() == :ok
  rescue
    _ -> false
  end

  defp applied? do
    Enum.all?(@vars, fn {var, key} ->
      normal(System.get_env(var)) == normal(Application.get_env(:mjolnir, key))
    end)
  end

  defp settings_digest do
    text =
      for {var, _} <- @vars, value = System.get_env(var), value != "", into: "" do
        "#{var}=#{value}\n"
      end

    Base.encode16(:crypto.hash(:sha256, text), case: :lower)
  end

  defp blank?(value), do: value in [nil, ""]
  defp normal(value) when value in [nil, ""], do: nil
  defp normal(value), do: to_string(value)
end
