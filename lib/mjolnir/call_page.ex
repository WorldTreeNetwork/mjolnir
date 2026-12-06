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

  @doc "Configured canonical call origin as `{scheme, host, port | nil}`, or nil (no call route anywhere)."
  def origin do
    case Application.get_env(:mjolnir, :call_origin) do
      nil -> nil
      "" -> nil
      text when is_binary(text) -> parse_origin(text)
      _ -> nil
    end
  end

  @doc false
  def parse_origin(text) do
    uri = URI.parse(text)

    cond do
      uri.scheme == "https" and valid_host?(uri.host) and bare?(uri) ->
        {"https", String.downcase(uri.host), explicit_port(text, uri)}

      uri.scheme == "http" and uri.host in ["localhost", "127.0.0.1"] and bare?(uri) ->
        {"http", uri.host, explicit_port(text, uri)}

      true ->
        nil
    end
  end

  defp bare?(uri),
    do:
      uri.path in [nil, "", "/"] and is_nil(uri.query) and is_nil(uri.fragment) and
        is_nil(uri.userinfo)

  defp valid_host?(host), do: is_binary(host) and Regex.match?(~r/\A[A-Za-z0-9.-]{1,253}\z/, host)

  defp explicit_port(text, uri) do
    if Regex.match?(~r/\Ahttps?:\/\/[^\/]+:[0-9]+\/?\z/, text), do: uri.port, else: nil
  end

  @doc "Trusted relay origins (`MJOLNIR_CALL_RELAYS`), explicit `https://host:port` only; invalid config yields []."
  def relays do
    items =
      (Application.get_env(:mjolnir, :call_relays) || "")
      |> String.split(~r/[\s,]+/, trim: true)

    parsed =
      Enum.map(items, fn item ->
        case Regex.run(@relay, item) do
          [_, host, port] ->
            p = String.to_integer(port)
            if p <= 65_535, do: "https://#{String.downcase(host)}:#{p}", else: :bad

          _ ->
            :bad
        end
      end)

    if items == [] or length(items) > 4 or :bad in parsed, do: [], else: Enum.uniq(parsed)
  end

  def dir do
    Application.get_env(:mjolnir, :call_page_dir) || Application.app_dir(:mjolnir, "priv/call")
  end

  @doc "The verified page for the configured dir, cached; `{:error, reason}` when absent or invalid."
  def page do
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

  @doc false
  def headers(%{"schema" => @header_schema, "common" => c, "shell" => s, "asset" => a} = spec)
      when map_size(spec) == 4 and is_map(c) and is_map(s) and is_map(a) do
    if Enum.all?([c, s, a], &string_map?/1) and Map.has_key?(c, "Content-Security-Policy") and
         Map.has_key?(c, "Referrer-Policy") do
      {:ok, %{common: c, shell: s, asset: a}}
    else
      {:error, :headers_invalid}
    end
  end

  def headers(_), do: {:error, :headers_invalid}

  defp string_map?(m),
    do:
      Enum.all?(m, fn {k, v} ->
        is_binary(k) and is_binary(v) and Regex.match?(~r/\A[A-Za-z-]+\z/, k)
      end)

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
