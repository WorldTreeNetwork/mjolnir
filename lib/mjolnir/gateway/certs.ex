defmodule Mjolnir.Gateway.Certs do
  @moduledoc """
  Per-domain TLS certificate provisioning for the Rust `mjolnir-gateway`.

  The gateway (`native/mjolnir_gateway`, config `/etc/mjolnir/gateway.toml`)
  serves TLS one of two ways:

    * `[acme]` — Let's Encrypt via DNS-01. The Cloudflare token is scoped to the
      **worldtree** zones only, so ACME can *only* auto-issue for hostnames under
      those zones. Arbitrary customer apex domains cannot be issued this way.
    * `[[cert]]` — a hand-installed "bring-your-own" / Origin-CA cert. The gateway
      serves the PEM at `cert`/`key` when the TLS SNI matches `host`. This is how
      `zine.identikey.io` and `startupcentral.build` are served today.

  This module owns the Elixir side of the **Origin-CA / BYO** path (the primary
  path for custom apex domains). `:acme` is not an install mode:

    * writes the cert + key PEM under `/etc/mjolnir/certs/<slug>/`
      (`fullchain.pem` / `privkey.pem`), owned by the gateway user (999:988),
      key mode `0600`;
    * ensures a `[[cert]] host=… cert=… key=…` entry in the base
      `gateway.toml`, and a `[[domain]]` only for the longest apex that
      already covers the host;
    * requests a gateway reload (`systemctl reload mjolnir-gateway`, which
      SIGHUPs the gateway — no restart).

  `[[cert]]`/`[[domain]]` blocks must live in the **base** `gateway.toml`, not in
  a `gateway.d/*.toml` drop-in: the gateway rejects drop-ins that declare
  anything beyond `[[route]]`/`[[alias]]` (see `FileConfig::declares_non_route_alias_content`).
  That is why this module edits `gateway.toml` in place rather than dropping a
  file next to `Mjolnir.Gateway.Routes`' `apps.toml`.

  ## Effects seam (macOS-testable)

  Every filesystem / gateway.toml / reload / ownership / openssl effect is
  injectable via `opts` (see `effects/1`), defaulting to the real system. Tests
  pass fakes and assert the choreography (paths, modes, owner, emitted TOML,
  reload, validation, idempotency) without ever touching `/etc` or reloading
  anything.

  ## Integration seam

  The custom-domain endpoint (a separate lane) calls:

      Mjolnir.Gateway.Certs.ensure(fqdn,
        mode: :origin_ca,
        cert: cert_pem,   # fullchain PEM
        key: key_pem      # private-key PEM
      )

  and receives `{:ok, :installed | :unchanged}` or `{:error, reason}`.
  """

  require Logger

  @default_gateway_toml "/etc/mjolnir/gateway.toml"
  @default_certs_dir "/etc/mjolnir/certs"

  # Gateway user (from the deploy). Key is 0600, cert 0644, dir 0755.
  @uid 999
  @gid 988
  @key_mode 0o600
  @cert_mode 0o644
  @dir_mode 0o755

  # Zones the gateway's Cloudflare ACME token can issue for. Anything outside
  # these is unsupported-for-now on the :acme path (explicit error, not silent).
  @default_acme_zones ["worldtree.network", "worldtree.io"]

  @cert_file "fullchain.pem"
  @key_file "privkey.pem"

  @typedoc "Result of an `ensure/2` origin-ca install."
  @type ensure_result ::
          {:ok, :installed | :unchanged | :acme_requested} | {:error, term()}

  # ==========================================================================
  # Public API
  # ==========================================================================

  @doc """
  Ensure a serving TLS cert exists for `fqdn`.

  ## Modes

    * `mode: :origin_ca` (default) — bring-your-own / Cloudflare Origin CA.
      Requires `cert:` and `key:` PEM strings. Validates the pair (public keys
      match) and that the cert's SANs cover `fqdn` before any live file
      changes, writes the PEM under `/etc/mjolnir/certs/<slug>/`, ensures the
      `[[cert]]` entry, and reloads the gateway. A `[[domain]]` block is added
      only for an apex the gateway already declared. Idempotent: a re-`ensure`
      with the same PEM and existing TOML entry is `{:ok, :unchanged}`.
      Renewal (`domain: false`) reloads even when those paths already match.
      This path does not run the strict route check, so a malformed drop-in
      cannot block a site certificate.

  Returns `{:ok, :installed | :unchanged}` or `{:error, reason}`.
  `mode: :acme` returns `{:error, {:unsupported_mode, :acme}}`.

  ## Options

    * `:mode` — `:origin_ca` (default). `:acme` is rejected.
    * `:cert`, `:key` — PEM strings (origin_ca)
    * `:apex` — extra apex candidate. The longest candidate that covers the
      host wins, including `:gateway_apexes` and suffixes already in the file.
    * `:apexes` — replaces `:gateway_apexes` when choosing that candidate.
    * `:alias_hosts` — live site-alias hosts. Default reads the alias index.
      `:unreadable` refuses a new `[[domain]]`.
    * `:domain` — when `false`, do not append a `[[domain]]` block. Default
      `true` may append the longest covering apex. Renewal and site-alias
      install pass `false`.
    * plus any effect/config override accepted by `effects/1`.
  """
  @spec ensure(String.t(), keyword()) :: ensure_result()
  def ensure(fqdn, opts \\ []) do
    fqdn = normalize_fqdn(fqdn)
    eff = effects(opts)

    result =
      Mjolnir.Gateway.BaseFile.transact(fn ->
        case Keyword.get(opts, :mode, :origin_ca) do
          mode when mode in [:origin_ca, :byo] -> ensure_origin_ca(fqdn, opts, eff)
          other -> {:error, {:unsupported_mode, other}}
        end
      end)

    reload_after(eff, result)
    result
  end

  @doc """
  Enumerate the configured `[[cert]]` entries.

  Parses the `[[cert]]` blocks in `gateway.toml` and, for each, reads the cert
  PEM and derives `not_after`/`issuer`/`sans` via the `:cert_info` seam
  (`openssl` by default). Read-only. Returns `{:ok, [map]}` where each map has
  `:host`, `:cert_path`, `:key_path` and (when readable) `:not_after`,
  `:issuer`, `:sans`.
  """
  @spec list(keyword()) :: {:ok, [map()]} | {:error, term()}
  def list(opts \\ []) do
    eff = effects(opts)

    with {:ok, content} <- read_toml(eff) do
      certs =
        content
        |> toml_list_certs()
        |> Enum.map(fn c -> Map.merge(c, cert_details(eff, c.cert_path)) end)

      {:ok, certs}
    end
  end

  @doc """
  Whether a serving `[[cert]]` entry exists for `fqdn` in the gateway config.

  Authoritative for "is TLS wired up for this host" — checks the `[[cert]]`
  block the gateway actually serves, not just a file on disk.
  """
  @spec present?(String.t(), keyword()) :: boolean()
  def present?(fqdn, opts \\ []) do
    fqdn = normalize_fqdn(fqdn)
    eff = effects(opts)

    case read_toml(eff) do
      {:ok, content} -> toml_has_cert?(content, fqdn)
      _ -> false
    end
  end

  @doc """
  Remove the `[[cert]]` (and optionally `[[domain]]`) for `fqdn` and reload.

  Options:

    * `:remove_domain` (default `false`) — also drop the `[[domain]]` for the
      apex. Off by default because an apex `[[domain]]` may be shared by other
      subdomains/routes.
    * `:gc` (default `false`) — also remove the on-disk cert dir.

  Returns `{:ok, :removed}` when a cert entry existed, `{:ok, :absent}` when
  none did, or `{:error, reason}`.
  """
  @spec remove(String.t(), keyword()) :: {:ok, :removed | :absent} | {:error, term()}
  def remove(fqdn, opts \\ []) do
    fqdn = normalize_fqdn(fqdn)
    eff = effects(opts)

    result =
      Mjolnir.Gateway.BaseFile.transact(fn ->
        remove_locked(fqdn, opts, eff)
      end)

    reload_after(eff, result)
    result
  end

  defp remove_locked(fqdn, opts, eff) do
    with {:ok, content} <- read_toml(eff) do
      if toml_has_cert?(content, fqdn) do
        content
        |> toml_remove_cert(fqdn)
        |> maybe_remove_domain(fqdn, opts)
        |> write_and_reload(eff, fn ->
          if Keyword.get(opts, :gc, false) do
            eff.rm_rf.(Path.join(eff.certs_dir, slugify(fqdn)))
          end

          :removed
        end)
      else
        {:ok, :absent}
      end
    end
  end

  @doc """
  Drop `[acme].domains` and set `wildcard = false` on `suffixes`, in one locked
  edit. The result is validated before it replaces the base file.
  """
  @spec remove_acme_pin([String.t()], keyword()) :: {:ok, :unpinned} | {:error, term()}
  def remove_acme_pin(suffixes, opts \\ []) when is_list(suffixes) do
    eff = effects(opts)
    wanted = MapSet.new(Enum.map(suffixes, &normalize_fqdn/1))

    result =
      Mjolnir.Gateway.BaseFile.transact(fn ->
        with {:ok, content} <- read_toml(eff),
             :ok <- after_read(opts),
             {:ok, edited} <- edit_pin(content, wanted) do
          write_and_reload(edited, eff, fn -> :unpinned end, Keyword.put(opts, :strict, true))
        end
      end)

    reload_after(eff, result)
    result
  end

  @doc """
  Take from the base file one owner by which the gateway orders certificates for
  `name` by itself. An operator calls it on the running node, because an edit from
  elsewhere can be undone by an install that has read the file before it.

    * `:pin` takes the entry `name` out of `[acme].domains`. The last entry is not
      removed: without a pin the gateway chooses names of its own.
    * `{:apex, suffix}` sets `certificates = "none"` on the `[[domain]]` in effect
      for `suffix`, and with it for every other name that this block decides.

  `name` is an exact hostname, and a wildcard that covers it is left alone. Every
  other byte of the file stays, and so do its mode and owner. The gateway binary
  checks the edited file before it takes the place of the old one, also where the
  controller manages no routes. The gateway is reloaded and not restarted.

  `{:ok, :absent}` when there was nothing to remove: nothing is written and nothing
  reloaded. After any error the file is unchanged. A reload that fails is logged,
  and the answer is still `{:ok, :removed}`.
  """
  @spec remove_automatic_owner(String.t(), :pin | {:apex, String.t()}, keyword()) ::
          {:ok, :removed | :absent} | {:error, term()}
  def remove_automatic_owner(name, owner, opts \\ []) do
    eff = effects(opts)

    result =
      Mjolnir.Gateway.BaseFile.transact(fn ->
        with {:ok, name, owner} <- owner_of(name, owner),
             {:ok, content} <- read_toml(eff),
             :ok <- after_read(opts),
             {:ok, before} <- decode_toml(content),
             {:ok, wanted} <- without_owner(before, name, owner) do
          if wanted == before,
            do: {:ok, :absent},
            else: replace_owner(content, name, owner, wanted, eff, opts)
        end
      end)

    reload_after(eff, result)
    result
  end

  # ==========================================================================
  # Pure helpers (public — directly unit-testable)
  # ==========================================================================

  @doc """
  Turn an fqdn into a filesystem-safe cert-dir name.

  Keeps dots and hyphens (so ordinary apex domains map to themselves), maps a
  leading `*.` wildcard to `wildcard.`, and replaces any other unsafe char with
  `-`.

      iex> Mjolnir.Gateway.Certs.slugify("StartupCentral.Build")
      "startupcentral.build"
      iex> Mjolnir.Gateway.Certs.slugify("*.example.com")
      "wildcard.example.com"
  """
  @spec slugify(String.t()) :: String.t()
  def slugify(fqdn) do
    fqdn
    |> String.downcase()
    |> String.replace_prefix("*.", "wildcard.")
    |> String.replace(~r/[^a-z0-9.\-]/, "-")
    |> String.replace(~r/-+/, "-")
    |> String.trim("-")
  end

  @doc """
  Derive the apex (registrable domain) used for the `[[domain]]` block.

  Uses `opts[:apex]` when given, otherwise the last two dot-labels of `fqdn`.

      iex> Mjolnir.Gateway.Certs.apex_of("www.startupcentral.build")
      "startupcentral.build"

  Note: naive last-two-labels does not handle multi-part public suffixes like
  `co.uk`; pass `:apex` explicitly for those.
  """
  @spec apex_of(String.t(), keyword()) :: String.t()
  def apex_of(fqdn, opts \\ []) do
    case Keyword.get(opts, :apex) do
      apex when is_binary(apex) and apex != "" ->
        normalize_fqdn(apex)

      _ ->
        fqdn
        |> normalize_fqdn()
        |> String.split(".")
        |> Enum.take(-2)
        |> Enum.join(".")
    end
  end

  @doc "Render a `[[cert]]` block (no trailing newline)."
  @spec render_cert_block(String.t(), String.t(), String.t()) :: String.t()
  def render_cert_block(host, cert_path, key_path) do
    """
    [[cert]]
    host = #{quote_str(host)}
    cert = #{quote_str(cert_path)}
    key = #{quote_str(key_path)}\
    """
  end

  @doc "Render a `[[domain]]` block (no trailing newline)."
  @spec render_domain_block(String.t()) :: String.t()
  def render_domain_block(suffix) do
    """
    [[domain]]
    suffix = #{quote_str(suffix)}\
    """
  end

  # ==========================================================================
  # origin_ca / BYO
  # ==========================================================================

  defp ensure_origin_ca(fqdn, opts, eff) do
    slug = slugify(fqdn)
    dir = Path.join(eff.certs_dir, slug)
    cert_path = Path.join(dir, @cert_file)
    key_path = Path.join(dir, @key_file)

    with {:ok, cert} <- fetch_pem(opts, :cert),
         {:ok, key} <- fetch_pem(opts, :key),
         :ok <- eff.validate_pair.(cert, key),
         :ok <- eff.cert_covers.(cert, fqdn),
         {:ok, content} <- read_toml(eff),
         :ok <- after_read(opts) do
      edited =
        content
        |> ensure_cert_block(fqdn, cert_path, key_path)
        |> maybe_ensure_domain(fqdn, opts)

      files_same? =
        read_matches?(eff, cert_path, cert) and read_matches?(eff, key_path, key)

      paths_same? = toml_cert_paths(content, fqdn) == {cert_path, key_path}
      renewal? = Keyword.get(opts, :domain, true) == false

      cond do
        files_same? and paths_same? and edited == content and not renewal? ->
          {:ok, :unchanged}

        files_same? and paths_same? and edited == content ->
          {:ok, :installed}

        true ->
          with :ok <- validate_edit(edited, opts),
               :ok <- write_cert_files(eff, dir, cert_path, key_path, cert, key),
               {:ok, :installed} <- write_and_reload(edited, eff, fn -> :installed end, opts) do
            {:ok, :installed}
          end
      end
    end
  end

  defp write_cert_files(eff, dir, cert_path, key_path, cert, key) do
    {uid, gid} = eff.owner

    with :ok <- eff.mkdir_p.(dir),
         :ok <- eff.chmod.(dir, @dir_mode),
         :ok <- eff.chown.(dir, uid, gid),
         :ok <- place(eff, cert_path, cert, @cert_mode, uid, gid),
         :ok <- place(eff, key_path, key, @key_mode, uid, gid) do
      :ok
    end
  end

  # Mode and owner are applied to the temporary file. The rename is what
  # publishes the name, so a reload cannot observe the private create.
  defp place(%{place: place}, path, contents, mode, uid, gid) when is_function(place, 5) do
    place.(path, contents, mode, uid, gid)
  end

  defp place(eff, path, contents, mode, uid, gid) do
    with :ok <- eff.write_file.(path, contents),
         :ok <- eff.chmod.(path, mode),
         :ok <- eff.chown.(path, uid, gid) do
      :ok
    end
  end

  # ==========================================================================
  # Shared side-effect helpers
  # ==========================================================================

  # Write the (possibly unchanged) TOML then reload iff we're actually writing.
  # `on_ok` returns the success tag.
  defp write_and_reload(content, eff, on_ok, opts \\ []) do
    maybe_yield(opts)

    with :ok <- validate_edit(content, opts),
         :ok <-
           place(
             eff,
             eff.gateway_toml_path,
             content,
             0o644,
             elem(eff.owner, 0),
             elem(eff.owner, 1)
           ) do
      tag = on_ok.()
      Logger.info("Gateway.Certs: #{tag}; wrote #{eff.gateway_toml_path}")
      {:ok, tag}
    else
      {:error, reason} = err ->
        Logger.error(
          "Gateway.Certs: failed to write #{eff.gateway_toml_path}: #{inspect(reason)}"
        )

        err
    end
  end

  defp maybe_yield(opts) do
    case Keyword.get(opts, :yield_ms) do
      ms when is_integer(ms) and ms > 0 -> Process.sleep(ms)
      _ -> :ok
    end
  end

  # Routes off: the suite has no gateway binary. Routes on: the binary must
  # accept the candidate before it replaces the base file.
  defp validate_edit(content, opts) do
    cond do
      check = Keyword.get(opts, :check) ->
        check.(content)

      Keyword.get(opts, :strict, false) and Mjolnir.Gateway.Config.routes_enabled?(opts) ->
        Mjolnir.Gateway.Config.validate_document(content, opts)

      true ->
        :ok
    end
  end

  defp after_read(opts) do
    case Keyword.get(opts, :after_read) do
      fun when is_function(fun, 0) ->
        fun.()
        :ok

      _ ->
        :ok
    end
  end

  defp edit_pin(content, wanted) do
    with {:ok, content} <- drop_domains_assignment(content),
         {:ok, content} <- force_wildcard_false(content, wanted),
         :ok <- verify_wildcards(content, wanted),
         :ok <- domains_gone(content) do
      {:ok, content}
    end
  end

  # The line editor only sees a bare `domains` key. Decode the result and
  # refuse any spelling the parser still finds, before the file is renamed.
  defp domains_gone(content) do
    case Toml.decode(content) do
      {:ok, decoded} ->
        acme = Map.get(decoded, "acme") || Map.get(decoded, :acme) || %{}

        if Map.has_key?(acme, "domains") or Map.has_key?(acme, :domains) do
          {:error, :acme_domains_remain}
        else
          :ok
        end

      {:error, _} ->
        {:error, :unsupported_acme_syntax}
    end
  end

  # ---- One automatic owner ---------------------------------------------------

  defp owner_of(name, owner) do
    name = exact(name)

    cond do
      not Mjolnir.Gateway.Serving.hostname?(name, 253) -> {:error, :not_a_hostname}
      owner == :pin -> {:ok, name, :pin}
      match?({:apex, suffix} when is_binary(suffix), owner) -> apex_over(name, elem(owner, 1))
      true -> {:error, :unknown_owner}
    end
  end

  # A mistake in the call must not take the certificates of another apex.
  defp apex_over(name, suffix) do
    suffix = exact(suffix)

    if name == suffix or String.ends_with?(name, "." <> suffix),
      do: {:ok, name, {:apex, suffix}},
      else: {:error, :unrelated_suffix}
  end

  defp exact(name) when is_binary(name),
    do: name |> String.replace_suffix(".", "") |> String.downcase(:ascii)

  defp exact(_), do: nil

  defp same?(entry, name), do: is_binary(entry) and String.downcase(entry, :ascii) == name

  defp decode_toml(content) do
    with {:error, _} <- Toml.decode(content), do: {:error, :unsupported_syntax}
  end

  # The decoded file as it is to be.
  defp without_owner(%{"acme" => %{"domains" => pin} = acme} = file, name, :pin) do
    cond do
      not is_list(pin) or not Enum.all?(pin, &plain_name?/1) ->
        {:error, :unsupported_syntax}

      Enum.count(pin, &same?(&1, name)) > 1 ->
        {:error, :ambiguous_duplicates}

      true ->
        case Enum.reject(pin, &same?(&1, name)) do
          ^pin -> {:ok, file}
          [] -> {:error, :last_pin_entry}
          left -> {:ok, %{file | "acme" => %{acme | "domains" => left}}}
        end
    end
  end

  defp without_owner(file, _name, :pin), do: {:ok, file}

  # The gateway takes the first block of a suffix.
  defp without_owner(file, _name, {:apex, suffix}) do
    domains = List.wrap(file["domain"])

    cond do
      not Enum.all?(domains, &(is_map(&1) and plain_name?(&1["suffix"]))) ->
        {:error, :unsupported_syntax}

      i = Enum.find_index(domains, &same?(&1["suffix"], suffix)) ->
        none = &Map.put(&1, "certificates", "none")
        {:ok, %{file | "domain" => List.update_at(domains, i, none)}}

      true ->
        {:error, :no_such_apex}
    end
  end

  # The gateway refuses a name that ends in a dot.
  defp plain_name?(name), do: is_binary(name) and not String.ends_with?(name, ".")

  defp replace_owner(content, name, owner, wanted, eff, opts) do
    with {:ok, edited} <- edit_owner(content, name, owner),
         # Nothing else may read differently, however the file is spelled.
         {:edited, {:ok, ^wanted}} <- {:edited, decode_toml(edited)},
         {:ok, stat} <- eff.stat.(eff.gateway_toml_path),
         :ok <- check_candidate(edited, eff, opts),
         :ok <-
           place(
             eff,
             eff.gateway_toml_path,
             edited,
             Bitwise.band(stat.mode, 0o7777),
             stat.uid,
             stat.gid
           ) do
      Logger.info("Gateway.Certs: #{name} is no longer declared by #{inspect(owner)}")
      {:ok, :removed}
    else
      {:edited, _} -> {:error, :unsupported_syntax}
      {:error, _} = error -> error
    end
  end

  defp check_candidate(content, eff, opts) do
    case Keyword.get(opts, :check) do
      nil ->
        Mjolnir.Gateway.Config.validate_document(
          content,
          Keyword.merge(opts, routes_enabled: true, config: eff.gateway_toml_path)
        )

      check ->
        check.(content)
    end
  end

  defp edit_owner(content, name, :pin) do
    with {before, [_ | _] = pin} <- split_at_pin(String.split(content, "\n"), :other, []),
         [_, head, array] <- Regex.run(~r/\A(\s*domains\s*=\s*\[)(.*)\z/s, Enum.join(pin, "\n")),
         {:ok, array} <- drop_entries(array, name) do
      {:ok, Enum.map_join(before, &(&1 <> "\n")) <> head <> array}
    else
      _ -> {:error, :unsupported_syntax}
    end
  end

  defp edit_owner(content, _name, {:apex, suffix}) do
    chunks = chunks(content)

    case Enum.find_index(chunks, &apex_chunk?(&1, suffix)) do
      nil -> {:error, :unsupported_syntax}
      i -> {:ok, chunks |> List.update_at(i, &set_certificates_none/1) |> flatten_chunks()}
    end
  end

  defp apex_chunk?(chunk, suffix) do
    with {"domain", true} <- chunk_type(chunk),
         {:ok, found} <- quoted_suffix(chunk),
         do: same?(found, suffix),
         else: (_ -> false)
  end

  defp split_at_pin([], _section, _before), do: :error

  defp split_at_pin([line | rest], section, before) do
    cond do
      header_line?(line) -> split_at_pin(rest, section_of(line), [line | before])
      section == :acme and domains_key?(line) -> {Enum.reverse(before), [line | rest]}
      true -> split_at_pin(rest, section, [line | before])
    end
  end

  # `array` begins after the bracket and goes on to the end of the file.
  defp drop_entries(array, name, done \\ "")
  defp drop_entries("]" <> _ = rest, _name, done), do: {:ok, done <> rest}

  defp drop_entries(array, name, done) do
    case Regex.run(~r/\A(?:[\s,]+|#[^\n]*|"[^"\\\n]*"|'[^'\n]*')/, array) do
      [<<quote, _::binary>> = token] when quote in [?", ?'] ->
        rest = binary_part(array, byte_size(token), byte_size(array) - byte_size(token))

        if same?(String.slice(token, 1..-2//1), name) do
          {done, rest} = close_gap(done, rest)
          drop_entries(rest, name, done)
        else
          drop_entries(rest, name, done <> token)
        end

      [token] ->
        rest = binary_part(array, byte_size(token), byte_size(array) - byte_size(token))
        drop_entries(rest, name, done <> token)

      nil ->
        :error
    end
  end

  # An entry goes with the comma behind it, and with its line when it has one of
  # its own. The last entry of a line goes with the comma before it.
  defp close_gap(before, rest) do
    {comma?, rest} =
      case Regex.run(~r/\A[ \t]*,(.*)\z/s, rest) do
        [_, rest] -> {true, rest}
        nil -> {false, rest}
      end

    own_line = Regex.run(~r/\A(.*\n)[ \t]*\z/s, before)
    line_end = Regex.run(~r/\A[ \t]*\r?\n(.*)\z/s, rest)

    cond do
      own_line && line_end -> {Enum.at(own_line, 1), Enum.at(line_end, 1)}
      own_line -> {before, rest}
      comma? -> {before, String.replace(rest, ~r/\A[ \t]+/, "")}
      true -> {String.replace(before, ~r/,[ \t]*\z/, ""), rest}
    end
  end

  defp set_certificates_none(lines) do
    if Enum.any?(lines, &(&1 =~ ~r/^\s*certificates\s*=/)) do
      Enum.map(
        lines,
        &Regex.replace(~r/^(\s*certificates\s*=\s*)("[^"]*"|'[^']*')/, &1, ~S(\1"none"))
      )
    else
      Enum.flat_map(lines, fn line ->
        case Regex.run(~r/^(\s*)suffix\s*=.*?(\r?)$/, line) do
          [_, indent, cr] -> [line, indent <> ~s(certificates = "none") <> cr]
          nil -> [line]
        end
      end)
    end
  end

  defp reload_after(eff, {:ok, tag}) when tag in [:installed, :removed, :unpinned] do
    eff.reload.()
    :ok
  end

  defp reload_after(_eff, _other), do: :ok

  defp drop_domains_assignment(content) do
    case drop_domains_lines(String.split(content, "\n"), :outside, []) do
      {:ok, lines} -> {:ok, Enum.join(lines, "\n")}
      :error -> {:error, :unsupported_acme_syntax}
    end
  end

  defp drop_domains_lines([], _section, acc), do: {:ok, Enum.reverse(acc)}

  defp drop_domains_lines([line | rest], section, acc) do
    cond do
      header_line?(line) ->
        drop_domains_lines(rest, section_of(line), [line | acc])

      section == :acme and domains_key?(line) ->
        case domains_form(line) do
          :inline ->
            drop_domains_lines(rest, section, acc)

          :open_array ->
            case take_array(rest, []) do
              {:ok, rest} -> drop_domains_lines(rest, section, acc)
              :error -> :error
            end

          :unsupported ->
            :error
        end

      true ->
        drop_domains_lines(rest, section, [line | acc])
    end
  end

  defp section_of(line) do
    case chunk_type([line]) do
      {"acme", false} -> :acme
      _ -> :other
    end
  end

  defp domains_key?(line), do: String.match?(line, ~r/^\s*domains\s*=/)

  defp domains_form(line) do
    value = line |> String.replace(~r/^\s*domains\s*=\s*/, "") |> String.trim()

    cond do
      value =~ ~r/[']|"""|'''|\+/ -> :unsupported
      String.contains?(value, "[") and String.contains?(value, "]") -> :inline
      String.contains?(value, "[") -> :open_array
      value =~ ~r/\A"[^"]*"\z/ -> :inline
      true -> :unsupported
    end
  end

  defp take_array([], _acc), do: :error

  defp take_array([line | rest], acc) do
    cond do
      line =~ ~r/[']|"""|'''/ -> :error
      String.contains?(line, "]") -> {:ok, rest}
      true -> take_array(rest, [line | acc])
    end
  end

  defp force_wildcard_false(content, wanted) do
    {chunks, status} =
      content
      |> chunks()
      |> Enum.map_reduce(:ok, fn chunk, status ->
        case chunk_type(chunk) do
          {"domain", true} ->
            case quoted_suffix(chunk) do
              {:ok, suffix} ->
                if MapSet.member?(wanted, normalize_fqdn(suffix)) do
                  case set_wildcard_false(chunk) do
                    {:ok, updated} -> {updated, status}
                    :error -> {chunk, :error}
                  end
                else
                  {chunk, status}
                end

              :unsupported ->
                {chunk, :error}

              :none ->
                {chunk, status}
            end

          _ ->
            {chunk, status}
        end
      end)

    if status == :ok do
      {:ok, flatten_chunks(chunks)}
    else
      {:error, :unsupported_acme_syntax}
    end
  end

  defp quoted_suffix(chunk) do
    Enum.find_value(chunk, :none, fn line ->
      cond do
        String.match?(line, ~r/^\s*suffix\s*=\s*"/) ->
          case Regex.run(~r/^\s*suffix\s*=\s*"([^"]*)"/, line) do
            [_, value] -> {:ok, value}
            _ -> :unsupported
          end

        String.match?(line, ~r/^\s*suffix\s*=/) ->
          :unsupported

        true ->
          nil
      end
    end)
  end

  defp set_wildcard_false(lines) do
    rendered = "wildcard = false"

    case Enum.find_index(lines, &String.match?(&1, ~r/^\s*wildcard\s*=/)) do
      nil ->
        {:ok, lines ++ [rendered]}

      i ->
        line = Enum.at(lines, i)

        cond do
          String.match?(line, ~r/^\s*wildcard\s*=\s*false\s*$/) ->
            {:ok, lines}

          String.match?(line, ~r/^\s*wildcard\s*=\s*true\s*$/) ->
            indent = String.replace(line, ~r/\S.*\z/s, "")
            {:ok, List.replace_at(lines, i, indent <> rendered)}

          true ->
            :error
        end
    end
  end

  defp verify_wildcards(content, wanted) do
    chunks = chunks(content)

    ok? =
      Enum.all?(wanted, fn suffix ->
        Enum.any?(chunks, fn chunk ->
          match?({"domain", true}, chunk_type(chunk)) and
            case quoted_suffix(chunk) do
              {:ok, quoted} ->
                normalize_fqdn(quoted) == suffix and
                  Enum.any?(chunk, &String.match?(&1, ~r/^\s*wildcard\s*=\s*false\s*$/))

              _ ->
                false
            end
        end)
      end)

    if ok?, do: :ok, else: {:error, :wildcard_not_cleared}
  end

  # An existing [[cert]] keeps its host but must point at the PEMs just written.
  # A hand-installed dir (certs/zine) and the slug dir (certs/zine.identikey.io)
  # are not the same path; leaving the old one in place keeps serving the
  # expired file.
  defp ensure_cert_block(content, fqdn, cert_path, key_path) do
    chunks = chunks(content)

    case Enum.find_index(chunks, &cert_chunk_for?(&1, fqdn)) do
      nil ->
        append_block(content, render_cert_block(fqdn, cert_path, key_path))

      i ->
        updated = retarget_cert_chunk(Enum.at(chunks, i), cert_path, key_path)

        if updated == Enum.at(chunks, i) do
          content
        else
          chunks |> List.replace_at(i, updated) |> flatten_chunks()
        end
    end
  end

  defp retarget_cert_chunk(lines, cert_path, key_path) do
    lines
    |> replace_kv("cert", cert_path)
    |> replace_kv("key", key_path)
  end

  defp replace_kv(lines, key, value) do
    rendered = "#{key} = #{quote_str(value)}"

    case Enum.find_index(lines, &String.match?(&1, ~r/^\s*#{key}\s*=/)) do
      nil ->
        lines ++ [rendered]

      i ->
        indent = lines |> Enum.at(i) |> String.replace(~r/\S.*\z/s, "")
        List.replace_at(lines, i, indent <> rendered)
    end
  end

  defp toml_cert_paths(content, host) do
    case Enum.find(toml_list_certs(content), &(&1.host == host)) do
      %{cert_path: cert_path, key_path: key_path} -> {cert_path, key_path}
      _ -> nil
    end
  end

  # A certificate install never adds a [[domain]]. Apexes come from the
  # gateway's own config, reloaded by the operator.
  defp maybe_ensure_domain(content, _fqdn, _opts), do: content

  defp maybe_remove_domain(content, fqdn, opts) do
    if Keyword.get(opts, :remove_domain, false) do
      toml_remove_domain(content, apex_of(fqdn, opts))
    else
      content
    end
  end

  defp cert_details(eff, cert_path) do
    with {:ok, pem} <- eff.read_file.(cert_path),
         {:ok, info} <- eff.cert_info.(pem) do
      info
    else
      _ -> %{}
    end
  end

  defp read_matches?(eff, path, expected) do
    case eff.read_file.(path) do
      {:ok, ^expected} -> true
      _ -> false
    end
  end

  defp fetch_pem(opts, key) do
    case Keyword.get(opts, key) do
      pem when is_binary(pem) and pem != "" -> {:ok, pem}
      _ -> {:error, {:missing_pem, key}}
    end
  end

  defp read_toml(eff) do
    case eff.read_file.(eff.gateway_toml_path) do
      {:ok, content} -> {:ok, content}
      {:error, :enoent} -> {:ok, ""}
      {:error, _} = err -> err
    end
  end

  defp normalize_fqdn(fqdn) do
    fqdn |> String.trim() |> String.trim_trailing(".") |> String.downcase()
  end

  # ==========================================================================
  # TOML block manipulation
  #
  # gateway.toml is hand-maintained flat array-of-tables. We do header-aware
  # chunking (not a full TOML parse): every line starting with `[` begins a new
  # chunk; a chunk owns its header + following lines up to the next header. This
  # preserves formatting/comments on rewrite and is sufficient for the flat
  # `[[cert]]`/`[[domain]]`/`[acme]` shapes the gateway uses.
  # ==========================================================================

  @doc false
  def toml_has_cert?(content, host) do
    Enum.any?(chunks(content), &cert_chunk_for?(&1, host))
  end

  @doc false
  def toml_has_domain?(content, suffix) do
    Enum.any?(chunks(content), &domain_chunk_for?(&1, suffix))
  end

  @doc false
  def toml_list_certs(content) do
    for chunk <- chunks(content), match?({"cert", true}, chunk_type(chunk)) do
      %{
        host: chunk_get(chunk, "host"),
        cert_path: chunk_get(chunk, "cert"),
        key_path: chunk_get(chunk, "key")
      }
    end
  end

  defp toml_remove_cert(content, host) do
    content
    |> chunks()
    |> Enum.reject(&cert_chunk_for?(&1, host))
    |> flatten_chunks()
  end

  defp toml_remove_domain(content, suffix) do
    content
    |> chunks()
    |> Enum.reject(&domain_chunk_for?(&1, suffix))
    |> flatten_chunks()
  end

  defp cert_chunk_for?(chunk, host) do
    match?({"cert", true}, chunk_type(chunk)) and chunk_get(chunk, "host") == host
  end

  defp domain_chunk_for?(chunk, suffix) do
    match?({"domain", true}, chunk_type(chunk)) and chunk_get(chunk, "suffix") == suffix
  end

  # Split content into chunks; each chunk is a list of raw lines.
  defp chunks(content) do
    content
    |> String.split("\n")
    |> Enum.reduce([], fn line, acc ->
      if header_line?(line) do
        [[line] | acc]
      else
        case acc do
          [] -> [[line]]
          [cur | rest] -> [[line | cur] | rest]
        end
      end
    end)
    |> Enum.map(&Enum.reverse/1)
    |> Enum.reverse()
  end

  defp flatten_chunks(chunks), do: chunks |> List.flatten() |> Enum.join("\n")

  defp header_line?(line), do: String.match?(line, ~r/^\s*\[/)

  defp chunk_type([first | _]) do
    case Regex.run(~r/^\s*\[(\[?)\s*([A-Za-z0-9_.\-]+)\s*\]?\]/, first) do
      [_, dbl, name] -> {name, dbl == "["}
      _ -> nil
    end
  end

  defp chunk_type([]), do: nil

  defp chunk_get(chunk, key) do
    Enum.find_value(chunk, fn line ->
      case Regex.run(~r/^\s*#{Regex.escape(key)}\s*=\s*"([^"]*)"/, line) do
        [_, v] -> v
        _ -> nil
      end
    end)
  end

  defp append_block(content, block) do
    base = String.trim_trailing(content, "\n")
    prefix = if base == "", do: "", else: base <> "\n\n"
    prefix <> block <> "\n"
  end

  # TOML basic string (our values contain no quotes/backslashes; escape anyway).
  defp quote_str(s) do
    escaped = s |> String.replace("\\", "\\\\") |> String.replace("\"", "\\\"")
    "\"" <> escaped <> "\""
  end

  # ==========================================================================
  # Effects seam
  # ==========================================================================

  @doc """
  Resolve the injectable effects/config from `opts`, defaulting to the real
  system. Every entry is overridable in tests.

    * File: `:read_file/1`, `:stat/1`, `:write_file/2`, `:mkdir_p/1`, `:chmod/2`,
      `:chown/3`, `:rm_rf/1`
    * Gateway: `:reload/0`
    * Cert inspection (openssl-backed by default): `:validate_pair/2`,
      `:cert_covers/2`, `:cert_info/1`
    * Config: `:gateway_toml_path`, `:certs_dir`, `:owner` (`{uid, gid}`),
      `:acme_zones`
  """
  @spec effects(keyword()) :: map()
  def effects(opts \\ []) do
    %{
      read_file: Keyword.get(opts, :read_file, &default_read_file/1),
      write_file: Keyword.get(opts, :write_file, &default_write_file/2),
      stat: Keyword.get(opts, :stat, &File.stat/1),
      mkdir_p: Keyword.get(opts, :mkdir_p, &File.mkdir_p/1),
      chmod: Keyword.get(opts, :chmod, &File.chmod/2),
      chown: Keyword.get(opts, :chown, &default_chown/3),
      place: Keyword.get(opts, :place) || place_for(opts),
      rm_rf: Keyword.get(opts, :rm_rf, &default_rm_rf/1),
      reload: Keyword.get(opts, :reload, &default_reload/0),
      validate_pair: Keyword.get(opts, :validate_pair, &default_validate_pair/2),
      cert_covers: Keyword.get(opts, :cert_covers, &default_cert_covers/2),
      cert_info: Keyword.get(opts, :cert_info, &default_cert_info/1),
      gateway_toml_path:
        Keyword.get(
          opts,
          :gateway_toml_path,
          Application.get_env(:mjolnir, :gateway_toml_path, @default_gateway_toml)
        ),
      certs_dir:
        Keyword.get(
          opts,
          :certs_dir,
          Application.get_env(:mjolnir, :gateway_certs_dir, @default_certs_dir)
        ),
      owner: Keyword.get(opts, :owner, {@uid, @gid}),
      acme_zones:
        Keyword.get(
          opts,
          :acme_zones,
          Application.get_env(:mjolnir, :gateway_acme_zones, @default_acme_zones)
        )
    }
  end

  # ---- Default (real) effect impls -----------------------------------------

  defp default_read_file(path), do: File.read(path)

  defp default_write_file(path, contents) do
    Mjolnir.Gateway.BaseFile.write_private(path, contents)
  end

  # Mode and owner are applied to the temporary file before rename. A stub
  # write_file is the whole writer, and still receives the mode and owner.
  defp place_for(opts) do
    chmod = Keyword.get(opts, :chmod, &File.chmod/2)
    chown = Keyword.get(opts, :chown, &default_chown/3)

    case Keyword.get(opts, :write_file) do
      write when is_function(write, 2) ->
        fn path, contents, mode, uid, gid ->
          with :ok <- write.(path, contents),
               :ok <- chmod.(path, mode),
               :ok <- chown.(path, uid, gid) do
            :ok
          end
        end

      _ ->
        fn path, contents, mode, uid, gid ->
          Mjolnir.Gateway.BaseFile.write_prepared(path, contents, fn tmp ->
            with :ok <- chmod.(tmp, mode),
                 :ok <- chown.(tmp, uid, gid) do
              :ok
            end
          end)
        end
    end
  end

  defp default_chown(path, uid, gid), do: :file.change_owner(path, uid, gid)

  defp default_rm_rf(path) do
    case File.rm_rf(path) do
      {:ok, _} -> :ok
      err -> err
    end
  end

  defp default_reload do
    case System.cmd("systemctl", ["reload", "mjolnir-gateway"], stderr_to_stdout: true) do
      {_out, 0} ->
        :ok

      {out, code} ->
        Logger.warning("Gateway.Certs: 'systemctl reload mjolnir-gateway' exited #{code}: #{out}")
        :ok
    end
  rescue
    e ->
      Logger.warning("Gateway.Certs: reload command failed: #{Exception.message(e)}")
      :ok
  end

  # openssl-backed cert inspection. Never exercised by the test suite (fakes are
  # injected); runs on the real Linux gateway host.
  defp default_validate_pair(cert_pem, key_pem) do
    with {:ok, cert_pub} <-
           with_tmp(cert_pem, &openssl(["x509", "-in", &1, "-noout", "-pubkey"])),
         {:ok, key_pub} <- with_tmp(key_pem, &openssl(["pkey", "-in", &1, "-pubout"])) do
      if String.trim(cert_pub) == String.trim(key_pub),
        do: :ok,
        else: {:error, :key_pair_mismatch}
    end
  end

  defp default_cert_covers(cert_pem, fqdn) do
    with {:ok, sans} <- cert_sans(cert_pem) do
      if Enum.any?(sans, &san_matches?(&1, fqdn)),
        do: :ok,
        else: {:error, {:san_not_covered, fqdn, sans}}
    end
  end

  defp default_cert_info(cert_pem) do
    with {:ok, enddate} <-
           with_tmp(cert_pem, &openssl(["x509", "-in", &1, "-noout", "-enddate"])),
         {:ok, issuer} <- with_tmp(cert_pem, &openssl(["x509", "-in", &1, "-noout", "-issuer"])),
         {:ok, sans} <- cert_sans(cert_pem) do
      {:ok,
       %{
         not_after: enddate |> String.replace_prefix("notAfter=", "") |> String.trim(),
         issuer: issuer |> String.replace_prefix("issuer=", "") |> String.trim(),
         sans: sans
       }}
    end
  end

  defp cert_sans(cert_pem) do
    with {:ok, out} <-
           with_tmp(cert_pem, &openssl(["x509", "-in", &1, "-noout", "-ext", "subjectAltName"])) do
      sans =
        ~r/DNS:([^,\s]+)/
        |> Regex.scan(out)
        |> Enum.map(fn [_, dns] -> String.downcase(dns) end)

      {:ok, sans}
    end
  end

  defp san_matches?(san, fqdn) do
    cond do
      san == fqdn -> true
      String.starts_with?(san, "*.") -> String.ends_with?(fqdn, String.trim_leading(san, "*"))
      true -> false
    end
  end

  defp with_tmp(contents, fun) do
    # ProtectSystem=strict makes ordinary /tmp unwritable. The unit allowlists
    # /tmp/mjolnir. The file is created 0600 before any key bytes are written.
    tmp =
      (File.dir?("/tmp/mjolnir") && "/tmp/mjolnir") ||
        System.tmp_dir() ||
        "/var/lib/mjolnir/tmp"

    path = Path.join(tmp, "mjolnir-cert-#{System.unique_integer([:positive])}.pem")

    try do
      case Mjolnir.Gateway.BaseFile.write_private(path, contents) do
        :ok -> fun.(path)
        {:error, _} = err -> err
      end
    after
      _ = File.rm(path)
    end
  end

  defp openssl(args) do
    case System.cmd("openssl", args, stderr_to_stdout: true) do
      {out, 0} -> {:ok, out}
      {out, code} -> {:error, {:openssl_exit, code, out}}
    end
  rescue
    e -> {:error, {:openssl_failed, Exception.message(e)}}
  end
end
