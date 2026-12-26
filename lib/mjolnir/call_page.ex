defmodule Mjolnir.CallPage do
  @moduledoc """
  The protected call page's closed static asset set (add-call-e2ee amendment §2, §4).

  The browser build (`clients/call-crypto/scripts/build-page.sh`) writes, under
  `:call_page_dir` (default `priv/call`):

    * `manifest.json` — schema `mjolnir-call-manifest/1`: `build_id`, the `shell`
      file, every emitted asset (`name`, `sha256`, `size`, `type`), the header
      policy file and the dependency-graph pins;
    * `index.html`, `security-headers.json`, and `assets/<build_id>/<name>`.

  `load/1` reads the manifest once, checks every listed file is a regular file
  (no symlinks) whose size and SHA-256 match, and holds the bytes in memory.
  Requests are then answered only from that map: there is no filesystem path
  at request time, no SPA fallback and nothing outside the manifest.

  The header policy is the same JSON the built-asset acceptance server uses
  (`clients/call-crypto/page/serve-built.mjs`). `{relays}` in a header value is
  replaced with the configured relay origins, or `'none'`.
  """

  @schema "mjolnir-call-manifest/1"
  @header_schema "mjolnir-call-headers/1"
  @name ~r/\A[A-Za-z0-9_-][A-Za-z0-9._-]{0,127}\z/
  @build_id ~r/\A[0-9a-f]{16,64}\z/
  @relay ~r/\Ahttps:\/\/([A-Za-z0-9.-]+):([1-9][0-9]{0,4})\/?\z/
  @types ~w(text/html text/javascript text/css application/json text/plain image/svg+xml image/png font/woff2 application/manifest+json)

  @type page :: %{
          build_id: String.t(),
          shell: binary(),
          assets: %{String.t() => {binary(), String.t()}},
          headers: %{common: map(), shell: map(), asset: map()}
        }

  @doc """
  Configured canonical call origin as `{scheme, host, port}` with the port always resolved
  (https default 443, explicit-localhost http default 80), or nil: no call route anywhere.
  An invalid `MJOLNIR_CALL_INGRESS_PEERS` also yields nil (fail closed).
  """
  def origin do
    with text when is_binary(text) and text != "" <- Application.get_env(:mjolnir, :call_origin),
         {:ok, _} <- ingress_peers() do
      parse_origin(text)
    else
      _ -> nil
    end
  end

  # scheme://host[:port][/] — lowercase scheme, no userinfo/path/query/fragment, canonical port.
  @origin_re ~r/\A(https|http):\/\/([^\/:?#@\s\[\]]+)(?::([1-9][0-9]{0,4}))?\/?\z/
  @authority_re ~r/\A([^\/:?#@\s\[\]]+)(?::([1-9][0-9]{0,4}))?\z/
  @label ~r/\A[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\z/
  @local_hosts ["localhost", "127.0.0.1"]

  @doc false
  def parse_origin(text) when is_binary(text) do
    with [_, scheme, host | port] <- Regex.run(@origin_re, text),
         host = String.downcase(host),
         true <- canonical_host?(host),
         true <- scheme == "https" or host in @local_hosts,
         {:ok, port} <- port(port, scheme) do
      {scheme, host, port}
    else
      _ -> nil
    end
  end

  def parse_origin(_), do: nil

  @doc """
  A raw HTTP/1.1 `Host` header value as `{host, port | nil}` (host lowercased), or `:error`.
  The port, when present, is canonical decimal in 1..65535.
  """
  def parse_authority(raw) when is_binary(raw) do
    with [_, host | port] <- Regex.run(@authority_re, raw),
         host = String.downcase(host),
         true <- canonical_host?(host),
         {:ok, port} <- port(port, nil) do
      {:ok, host, port}
    else
      _ -> :error
    end
  end

  def parse_authority(_), do: :error

  @doc "Default port for an origin scheme."
  def default_port("https"), do: 443
  def default_port("http"), do: 80

  defp port([], scheme) when is_binary(scheme), do: {:ok, default_port(scheme)}
  defp port([], nil), do: {:ok, nil}
  defp port([""], scheme), do: port([], scheme)

  defp port([digits], _) do
    n = String.to_integer(digits)
    if n in 1..65_535, do: {:ok, n}, else: :error
  end

  defp canonical_host?(host) do
    byte_size(host) <= 253 and
      host |> String.split(".") |> Enum.all?(&Regex.match?(@label, &1))
  end

  @doc """
  Trusted ingress peers (`MJOLNIR_CALL_INGRESS_PEERS`): IP literals whose single
  `X-Forwarded-Proto` header states the request scheme. This is the TLS-terminating gateway,
  which dials the controller from loopback and overwrites that header
  (`native/mjolnir_gateway` `set_or_replace_header`). No other peer's forwarded facts are read;
  `Forwarded`, `X-Forwarded-Host` and `X-Forwarded-Port` are never read from anyone.
  `{:ok, []}` when unset; `:error` on any invalid entry.
  """
  def ingress_peers do
    items =
      (Application.get_env(:mjolnir, :call_ingress_peers) || "")
      |> String.split(~r/[\s,]+/, trim: true)

    parsed = Enum.map(items, &(&1 |> String.to_charlist() |> :inet.parse_strict_address()))

    if Enum.all?(parsed, &match?({:ok, _}, &1)) and length(items) <= 4,
      do: {:ok, Enum.map(parsed, fn {:ok, ip} -> ip end)},
      else: :error
  end

  @doc """
  Trusted relay origins (`MJOLNIR_CALL_RELAYS`), explicit `https://host:port` only; invalid
  config yields [] (refused at startup by `require_relays!/0`).

  The browser parses the rendered list again (`clients/call-crypto/call/relay-config.ts`
  `parseRelays`) and refuses the whole page on any item it rejects, so this accepts nothing that
  parser rejects. Shared cases: `clients/call-crypto/relay-parity-vectors.json`.
  """
  def relays, do: parse_relays(Application.get_env(:mjolnir, :call_relays))

  @doc false
  def parse_relays(text) when is_binary(text) do
    items = String.split(text, ~r/[\s,]+/, trim: true)

    parsed =
      Enum.map(items, fn item ->
        with [_, host, port] <- Regex.run(@relay, item),
             host = String.downcase(host),
             true <- relay_host?(host),
             p when p <= 65_535 <- String.to_integer(port) do
          "https://#{host}:#{p}"
        else
          _ -> :bad
        end
      end)

    if items == [] or length(items) > 4 or :bad in parsed, do: [], else: Enum.uniq(parsed)
  end

  def parse_relays(_), do: []

  # The URL parser the browser uses treats a host whose last label is a number (decimal, or 0x
  # hex) as IPv4 and rewrites it: `127.1` becomes `127.0.0.1`, `999.999.999.999` does not parse.
  # The page compares the rewritten name with what was configured and refuses a difference. So
  # such a host must already be a canonical dotted quad. Any other host is lowercase LDH labels;
  # `xn--` labels are refused because that parser validates their encoding and this does not.
  @ipv4_part ~r/\A(0|[1-9][0-9]{0,2})\z/
  @numeric_label ~r/\A([0-9]+|0x[0-9a-f]*)\z/

  defp relay_host?(host) do
    labels = String.split(host, ".")

    if Regex.match?(@numeric_label, List.last(labels)) do
      length(labels) == 4 and
        Enum.all?(labels, &(Regex.match?(@ipv4_part, &1) and String.to_integer(&1) <= 255))
    else
      canonical_host?(host) and not Enum.any?(labels, &String.starts_with?(&1, "xn--"))
    end
  end

  def dir do
    Application.get_env(:mjolnir, :call_page_dir) || Application.app_dir(:mjolnir, "priv/call")
  end

  # Test builds only (config/test.exs): a runtime directory loader so suites can swap fixtures.
  # Every other build serves the compile-bound bytes and never reads a page file at runtime.
  @runtime_dir_allowed Application.compile_env(:mjolnir, :call_page_runtime_dir_allowed, false)

  @doc """
  The page this controller serves: the bytes bound into the release at compile time
  (`Mjolnir.CallPage.Embedded`), or `{:error, :not_embedded}`. Immutable for the life of the
  release; a new page means a new release. (Test builds may point `:call_page_dir` at a
  fixture instead.)
  """
  def page do
    if @runtime_dir_allowed and Application.get_env(:mjolnir, :call_page_dir) != nil,
      do: dir_page(),
      else: Mjolnir.CallPage.Embedded.page()
  end

  @doc """
  Startup check (review R2): a configured call origin or call ingress socket requires a valid
  embedded page. Raises with an actionable, secret-free message; `:ok` when the call surface is
  off or the page is present.
  """
  def require_page! do
    case {enabled?(), page()} do
      {false, _} ->
        :ok

      {true, {:ok, _}} ->
        :ok

      {true, {:error, reason}} ->
        raise "call page: MJOLNIR_CALL_ORIGIN or MJOLNIR_CALL_TLS_INGRESS_SOCKET is set, but this " <>
                "release has no valid call page (#{reason}). Build the release with " <>
                "MJOLNIR_CALL_ARTIFACT=<artifact dir from clients/call-crypto/scripts/produce-artifact.sh>, " <>
                "or unset both."
    end
  end

  @doc """
  Startup check (release-readiness audit G4): a configured call origin or call ingress socket
  requires a valid relay list. Without one the page loads with `connect-src 'none'` and cannot
  connect. Raises like an invalid ingress configuration does; `:ok` when the call surface is off.
  """
  def require_relays! do
    if enabled?() and relays() == [] do
      state =
        if Application.get_env(:mjolnir, :call_relays) in [nil, ""],
          do: "not set",
          else: "invalid"

      raise ArgumentError,
            "call page: MJOLNIR_CALL_ORIGIN or MJOLNIR_CALL_TLS_INGRESS_SOCKET is set, but " <>
              "MJOLNIR_CALL_RELAYS is #{state}. Set it to one to four relay origins as " <>
              "https://host:port (port required), separated by spaces or commas, or unset the " <>
              "call variables."
    end

    :ok
  end

  @doc """
  Is the call surface on? The same two variables `scripts/release_control.py` reads
  (`CallSettings.enabled`).
  """
  def enabled? do
    Application.get_env(:mjolnir, :call_origin) not in [nil, ""] or
      Application.get_env(:mjolnir, :call_tls_ingress_socket) not in [nil, ""]
  end

  defp dir_page do
    d = dir()
    key = {__MODULE__, d}

    case :persistent_term.get(key, nil) do
      nil ->
        case load(d) do
          {:ok, page} ->
            :persistent_term.put(key, page)
            {:ok, page}

          error ->
            error
        end

      page ->
        {:ok, page}
    end
  end

  @doc false
  def forget(d \\ dir()), do: :persistent_term.erase({__MODULE__, d})

  @spec load(Path.t()) :: {:ok, page()} | {:error, atom()}
  def load(d) do
    with {:ok, manifest} <- read_json(Path.join(d, "manifest.json")),
         %{
           "schema" => @schema,
           "build_id" => build_id,
           "shell" => shell,
           "assets" => assets,
           "headers" => hfile
         } <-
           manifest,
         true <- is_binary(build_id) and Regex.match?(@build_id, build_id),
         {:ok, shell_bytes} <- verified(Path.join(d, "index.html"), shell),
         {:ok, assets} <- load_assets(d, build_id, assets),
         {:ok, hspec} <- verified_json(Path.join(d, "security-headers.json"), hfile),
         {:ok, headers} <- headers(hspec) do
      {:ok, %{build_id: build_id, shell: shell_bytes, assets: assets, headers: headers}}
    else
      {:error, reason} -> {:error, reason}
      _ -> {:error, :manifest_invalid}
    end
  end

  defp load_assets(d, build_id, assets) when is_list(assets) and assets != [] do
    Enum.reduce_while(assets, {:ok, %{}}, fn
      %{"name" => name, "type" => type} = entry, {:ok, acc}
      when is_binary(name) and is_binary(type) ->
        cond do
          not Regex.match?(@name, name) or String.contains?(name, "..") ->
            {:halt, {:error, :asset_name}}

          type not in @types ->
            {:halt, {:error, :asset_type}}

          Map.has_key?(acc, name) ->
            {:halt, {:error, :asset_duplicate}}

          true ->
            case verified(Path.join([d, "assets", build_id, name]), entry) do
              {:ok, bytes} -> {:cont, {:ok, Map.put(acc, name, {bytes, type})}}
              error -> {:halt, error}
            end
        end

      _, _ ->
        {:halt, {:error, :manifest_invalid}}
    end)
  end

  defp load_assets(_, _, _), do: {:error, :manifest_invalid}

  defp verified(path, %{"sha256" => sha, "size" => size})
       when is_binary(sha) and is_integer(size) do
    with {:ok, %File.Stat{type: :regular, size: ^size}} <- File.lstat(path),
         {:ok, bytes} <- File.read(path),
         true <- Base.encode16(:crypto.hash(:sha256, bytes), case: :lower) == sha do
      {:ok, bytes}
    else
      {:ok, %File.Stat{}} -> {:error, :asset_not_regular_or_size}
      false -> {:error, :asset_hash}
      {:error, _} -> {:error, :asset_missing}
    end
  end

  defp verified(_, _), do: {:error, :manifest_invalid}

  defp verified_json(path, entry) do
    with {:ok, bytes} <- verified(path, entry), {:ok, json} <- Jason.decode(bytes) do
      {:ok, json}
    else
      {:error, %Jason.DecodeError{}} -> {:error, :headers_invalid}
      error -> error
    end
  end

  defp read_json(path) do
    with {:ok, %File.Stat{type: :regular}} <- File.lstat(path),
         {:ok, bytes} <- File.read(path),
         {:ok, json} <- Jason.decode(bytes) do
      {:ok, json}
    else
      {:ok, %File.Stat{}} -> {:error, :manifest_not_regular}
      {:error, %Jason.DecodeError{}} -> {:error, :manifest_invalid}
      {:error, _} -> {:error, :manifest_missing}
    end
  end

  # One policy schema, identical to clients/call-crypto/page/policy.mjs `validateHeaders` and checked
  # by both suites against page/headers-vectors.json (C3 server/build review R6): exact header names
  # (shell/asset set only Cache-Control, never override common), fixed non-CSP values, and a parsed
  # CSP whose directives and sources come from fixed sets.
  @common_names ~w(Content-Security-Policy Cross-Origin-Opener-Policy Cross-Origin-Resource-Policy
                   Permissions-Policy Referrer-Policy X-Content-Type-Options)
  @fixed %{
    "Referrer-Policy" => "no-referrer",
    "X-Content-Type-Options" => "nosniff",
    "Cross-Origin-Opener-Policy" => "same-origin",
    "Cross-Origin-Resource-Policy" => "same-origin"
  }
  @cache %{shell: "no-store", asset: "public, max-age=31536000, immutable"}
  @permission_features ~w(camera display-capture microphone)
  # directive => {allowed sources, exact?}
  @csp_directives %{
    "default-src" => {["'none'"], true},
    "script-src" => {["'self'"], true},
    "worker-src" => {["'self'"], true},
    "style-src" => {["'self'"], true},
    "img-src" => {["'self'"], false},
    "media-src" => {["'self'", "blob:", "mediastream:"], false},
    "connect-src" => {["{relays}"], true},
    "frame-ancestors" => {["'none'"], true},
    "base-uri" => {["'none'"], true},
    "form-action" => {["'none'"], true}
  }

  @doc false
  def headers(%{"schema" => @header_schema, "common" => c, "shell" => s, "asset" => a} = spec)
      when map_size(spec) == 4 and is_map(c) and is_map(s) and is_map(a) do
    cond do
      Enum.sort(Map.keys(c)) != Enum.sort(@common_names) or Map.keys(s) != ["Cache-Control"] or
          Map.keys(a) != ["Cache-Control"] ->
        {:error, :headers_invalid}

      not Enum.all?([c, s, a], &printable_values?/1) ->
        {:error, :headers_invalid}

      Enum.any?(@fixed, fn {k, v} -> c[k] != v end) or s["Cache-Control"] != @cache.shell or
        a["Cache-Control"] != @cache.asset or not permissions_ok?(c["Permissions-Policy"]) ->
        {:error, :headers_invalid}

      not csp_ok?(c["Content-Security-Policy"]) ->
        {:error, :headers_unsafe}

      true ->
        {:ok, %{common: c, shell: s, asset: a}}
    end
  end

  def headers(_), do: {:error, :headers_invalid}

  defp printable_values?(m),
    do: Enum.all?(m, fn {_, v} -> is_binary(v) and Regex.match?(~r/\A[\x20-\x7e]+\z/, v) end)

  defp permissions_ok?(v) do
    feats =
      v
      |> String.split(",")
      |> Enum.map(&String.trim/1)
      |> Enum.map(fn item ->
        case Regex.run(~r/\A([a-z-]+)=\((self)?\)\z/, item) do
          [_, f | _] -> f
          _ -> nil
        end
      end)

    nil not in feats and Enum.sort(feats) == @permission_features
  end

  @doc false
  def csp_ok?(csp) do
    csp
    |> String.split(";")
    |> Enum.map(&String.split(String.trim(&1), " ", trim: true))
    |> Enum.reject(&(&1 == []))
    |> Enum.reduce_while(MapSet.new(), fn [name | srcs], seen ->
      with {allowed, exact} <- Map.get(@csp_directives, name),
           false <- MapSet.member?(seen, name),
           true <- srcs != [] and length(Enum.uniq(srcs)) == length(srcs),
           true <- Enum.all?(srcs, &(&1 in allowed)),
           true <- not exact or length(srcs) == length(allowed) do
        {:cont, MapSet.put(seen, name)}
      else
        _ -> {:halt, :bad}
      end
    end)
    |> case do
      %MapSet{} = seen -> MapSet.size(seen) == map_size(@csp_directives)
      :bad -> false
    end
  end

  @doc "Header list for a response kind (`:shell`, `:asset` or `:deny`), with `{relays}` rendered."
  def response_headers(%{headers: h}, kind, relays) do
    connect = if relays == [], do: "'none'", else: Enum.join(relays, " ")
    extra = if kind == :asset, do: h.asset, else: h.shell

    h.common
    |> Map.merge(extra)
    |> Enum.map(fn {k, v} -> {String.downcase(k), String.replace(v, "{relays}", connect)} end)
    |> Enum.sort()
  end

  @doc "The shell with the trusted relay list rendered into its meta placeholder."
  def render_shell(%{shell: shell}, relays) do
    value = relays |> Enum.join(" ") |> Plug.HTML.html_escape()
    String.replace(shell, "__MJOLNIR_CALL_RELAYS__", value)
  end
end
