defmodule Mjolnir.Gateway.Hosts do
  @moduledoc """
  The declarations that the gateway reports, and the questions asked of them.

  A row is one `[[route]]` or `[[alias]]` with its endpoint as the gateway's
  loader parsed it. `from_check/1` builds rows from the body of
  `config check --json`, `Mjolnir.Gateway.Serving` from an answer of the running
  gateway, and both are asked the same questions.

  A check of a gateway binary older than the typed endpoint gives `{:untyped,
  text}` for every route. That text is compared whole with the text the
  controller writes, and nothing is read from it: such a route may be anywhere.

  A target is `{fqdn, ip, port}` with the address as text. Addresses are compared
  as tuples, an IPv4-mapped one as its IPv4 address. A target whose port is not
  1 to 65535 equals no row.

  A question takes a table, or the result of `from_check/1` as it is. Of a body
  that cannot be used, nothing is served and every address may be routed.
  """

  @type endpoint ::
          {:tcp, :inet.ip_address(), 0..65_535, :none | pos_integer()}
          | :unix
          | :alias
          | {:untyped, String.t()}
  @type row :: %{
          required(:fqdn) => String.t(),
          required(:source) => String.t(),
          required(:endpoint) => endpoint(),
          optional(:serving) => boolean()
        }
  @type table :: %{list: [row()], by_name: %{String.t() => [row()]}}
  @type unreadable :: {:error, :gateway_config_unreadable}
  @type target :: {String.t(), String.t(), integer()}

  # ── Rows ───────────────────────────────────────────────────────────────────

  @spec table([row()]) :: table()
  def table(rows), do: %{list: rows, by_name: Enum.group_by(rows, & &1.fqdn)}

  @doc """
  The rows of a check body. Every host has to be complete, and its routes have
  to be all typed or all untyped.
  """
  @spec from_check(term()) :: {:ok, table()} | unreadable()
  def from_check(%{"hosts" => hosts}) when is_list(hosts) do
    rows = Enum.map(hosts, &check_row/1)

    kinds =
      for %{endpoint: endpoint} <- rows, endpoint != :alias, uniq: true, do: untyped?(endpoint)

    if :error in rows or length(kinds) > 1,
      do: {:error, :gateway_config_unreadable},
      else: {:ok, table(rows)}
  end

  def from_check(_), do: {:error, :gateway_config_unreadable}

  defp check_row(
         %{"fqdn" => fqdn, "kind" => kind, "source" => source, "backend" => backend} = host
       )
       when is_binary(fqdn) and fqdn != "" and is_binary(source) and source != "" and
              is_binary(backend) and backend != "" do
    case check_endpoint(kind, host) do
      :error -> :error
      endpoint -> %{fqdn: name(fqdn), source: source, endpoint: endpoint}
    end
  end

  defp check_row(_), do: :error

  defp check_endpoint("alias", host) do
    if is_map_key(host, "tcp") or is_map_key(host, "unix"), do: :error, else: :alias
  end

  defp check_endpoint("route", %{"tcp" => _, "unix" => _}), do: :error

  defp check_endpoint("route", %{"tcp" => %{"ip" => ip, "port" => port} = tcp}),
    do: tcp(ip, port, Map.get(tcp, "scope", :none))

  defp check_endpoint("route", %{"tcp" => _}), do: :error
  defp check_endpoint("route", %{"unix" => "/" <> _}), do: :unix
  defp check_endpoint("route", %{"unix" => _}), do: :error
  defp check_endpoint("route", %{"backend" => backend}), do: {:untyped, backend}
  defp check_endpoint(_, _), do: :error

  @doc "A TCP endpoint from the fields the gateway prints. `scope` is `:none` without one."
  @spec tcp(term(), term(), term()) :: endpoint() | :error
  def tcp(ip, port, scope) do
    address = address(ip)

    if address != nil and is_integer(port) and port in 0..65_535 and
         (scope == :none or (is_integer(scope) and scope in 1..0xFFFFFFFF)),
       do: {:tcp, address, port, scope},
       else: :error
  end

  @doc "An address as a tuple. `:inet` accepts short and octal spellings, and drops a scope."
  @spec address(term()) :: :inet.ip_address() | nil
  def address(ip) when is_binary(ip) and byte_size(ip) <= 64 do
    with false <- String.contains?(ip, "%"),
         {:ok, tuple} <- :inet.parse_strict_address(String.to_charlist(ip)) do
      fold(tuple)
    else
      _ -> nil
    end
  end

  def address(_), do: nil

  # ::ffff:0:0/96 is an IPv4 address in its last 32 bits.
  defp fold({0, 0, 0, 0, 0, 0xFFFF, hi, lo}),
    do: {div(hi, 256), rem(hi, 256), div(lo, 256), rem(lo, 256)}

  defp fold(tuple), do: tuple

  @doc "The text of an address, an IPv4-mapped one as dotted IPv4. `nil` if it is none."
  @spec address_text(term()) :: String.t() | nil
  def address_text(ip) do
    with tuple when is_tuple(tuple) <- address(ip), do: tuple |> :inet.ntoa() |> to_string()
  end

  @doc "The backend text that the controller writes for an address and a port."
  @spec backend_text(String.t(), integer()) :: String.t()
  def backend_text(ip, port), do: "#{ip}:#{port}"

  @doc "Whether the body is one of a gateway binary that prints no endpoints."
  @spec untyped?(table() | endpoint()) :: boolean()
  def untyped?(%{list: rows}), do: Enum.any?(rows, &untyped?(&1.endpoint))
  def untyped?({:untyped, _}), do: true
  def untyped?(_), do: false

  # ── The questions ──────────────────────────────────────────────────────────

  @doc "Some route has the name, and every route of the name is the target."
  @spec served_alone?(table() | {:ok, table()} | unreadable(), target()) :: boolean()
  def served_alone?({:ok, table}, target), do: served_alone?(table, target)
  def served_alone?({:error, _}, _target), do: false

  def served_alone?(table, {fqdn, _, _} = target) do
    routes = routes(table, fqdn)
    routes != [] and Enum.all?(routes, &equal?(&1, target))
  end

  @doc """
  Whether some route may go to an address, on any port. An address we cannot
  read may be anywhere, and so may a route that is untyped, has an IPv6 scope or
  goes to port 0. A unix route and an alias go to no address.
  """
  @spec points_to?(table() | {:ok, table()} | unreadable(), String.t()) :: boolean()
  def points_to?({:ok, table}, ip), do: points_to?(table, ip)
  def points_to?({:error, _}, _ip), do: true

  def points_to?(table, ip) do
    case address(ip) do
      nil -> true
      address -> Enum.any?(table.list, &may_be_at?(&1.endpoint, address))
    end
  end

  defp may_be_at?({:untyped, _}, _), do: true
  defp may_be_at?({:tcp, _, 0, _}, _), do: true
  defp may_be_at?({:tcp, _, _, scope}, _) when scope != :none, do: true
  defp may_be_at?({:tcp, found, _, _}, address), do: found == address
  defp may_be_at?(_, _), do: false

  @doc "The declarations of `source` are exactly these routes."
  @spec generated_equals?(table(), String.t(), [target()]) :: boolean()
  def generated_equals?(table, source, targets) do
    declared = for %{source: ^source} = row <- table.list, do: {row.fqdn, row.endpoint}
    wanted = for {fqdn, _, _} = target <- targets, do: {fqdn, wanted(target)}
    Enum.sort(declared) == Enum.sort(wanted)
  end

  @doc "The routes of a name, in the order of the gateway."
  @spec routes(table(), String.t()) :: [row()]
  def routes(table, fqdn),
    do: table.by_name |> Map.get(fqdn, []) |> Enum.reject(&(&1.endpoint == :alias))

  @doc "The routes of the target's name that are not the target."
  @spec rivals(table(), target()) :: [row()]
  def rivals(table, {fqdn, _, _} = target),
    do: table |> routes(fqdn) |> Enum.reject(&equal?(&1, target))

  @doc "Whether `source` declares the target."
  @spec declared_in?(table(), String.t(), target()) :: boolean()
  def declared_in?(table, source, {fqdn, _, _} = target),
    do: table |> routes(fqdn) |> Enum.any?(&(&1.source == source and equal?(&1, target)))

  @doc "The source of the first rival of the target."
  @spec rival_source({:ok, table()} | unreadable(), target()) :: String.t() | nil
  def rival_source({:ok, table}, {_, _, port} = target) when is_integer(port) do
    with [%{source: source} | _] <- rivals(table, target), do: source, else: (_ -> nil)
  end

  def rival_source(_, _), do: nil

  defp equal?(_row, {_, _, port}) when port not in 1..65_535, do: false
  defp equal?(%{endpoint: {:untyped, text}}, {_, ip, port}), do: text == backend_text(ip, port)
  defp equal?(%{endpoint: endpoint}, target), do: endpoint == wanted(target)

  defp wanted({_, ip, port}) when port in 1..65_535 do
    with address when is_tuple(address) <- address(ip), do: {:tcp, address, port, :none}
  end

  defp wanted(_), do: nil

  @doc "A name as it is compared: no trailing dot, lower case."
  @spec name(String.t()) :: String.t()
  def name(fqdn), do: fqdn |> String.trim() |> String.trim_trailing(".") |> String.downcase()
end
