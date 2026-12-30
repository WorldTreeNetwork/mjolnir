defmodule Mjolnir.API.Certs do
  @moduledoc """
  On-demand ACME HTTP-01 issuance for CNAME'd custom domains (mjolnir-r7b3.3).

  Backs `POST /api/certs/issue` and `GET /api/certs`. The Mac client only POSTs
  an fqdn — issuance runs on the host. Challenge files are planted in
  `/var/lib/mjolnir-gateway/http-01` by a `systemd-run` one-shot as the
  `mjolnir` user (the BEAM's `ProtectSystem=strict` cannot write that dir, and
  we must not add `ReadWritePaths` — that would restart `mjolnir.service` and
  kill VMs). The **running** gateway already serves the challenges.

  After Let's Encrypt returns a cert, `Mjolnir.Gateway.Certs.ensure/2` installs
  a `[[cert]]` entry. PEMs never leave the host.

  `renew_due/1` is the daily pass (`systemd/mjolnir-cert-renew.timer`). It
  re-issues at most one `[[cert]]` whose `not_after` is inside 30 days, the
  soonest first. The gateway's own 12-hour loop only renews the worldtree
  DNS-01 certificate and does not look at these files.

  Wildcards (`*.`) are refused — HTTP-01 cannot prove them. v1 has no
  `--wildcard` flag.

  ## The ops seam (never hits LE in tests)

  `issue_cmd`, `ensure`, and `list_certs` are injectable. Tests pass a fake
  `issue_cmd` that returns canned PEMs and a fake `ensure` that records the
  install without touching `/etc` or talking to Let's Encrypt. `ensure` is
  4-arity `(fqdn, cert, key, opts)` so the `domain:` flag is visible.
  `app_for_domain`, `read_alias`, and `classify` are optional ops used by
  `resolve/2` and `renew_due/1`.
  """

  require Logger

  alias Mjolnir.Gateway.CertRequests
  alias Mjolnir.Gateway.Certs, as: GatewayCerts

  @default_http01_dir "/var/lib/mjolnir-gateway/http-01"
  @default_issued_dir "/var/lib/mjolnir-gateway/issued"
  @gateway_bin "/usr/local/bin/mjolnir-gateway"
  @default_email "duke@worldtree.io"
  # Same window as the gateway's primary ACME loop (`renew_before_secs`).
  @renew_before_seconds 30 * 24 * 60 * 60

  @typedoc "Injectable effect seam; defaults capture the real host commands."
  @type ops :: %{
          issue_cmd: (String.t() -> {:ok, map()} | {:error, term()}),
          ensure: (String.t(), String.t(), String.t(), keyword() ->
                     {:ok, atom()} | {:error, term()}),
          list_certs: (-> {:ok, [map()]} | {:error, term()})
        }

  @doc """
  Issue a public cert for `fqdn` via HTTP-01 and install it as `[[cert]]`.

  Returns:
    - `{:ok, %{fqdn, status, not_after}}` — PEMs are never included
    - `{:error, :wildcard_not_supported}` — `*.` names are refused
    - `{:error, {:name_has_certificate_request, state}}` — the gateway's own
      issuer has the name (`Mjolnir.Gateway.CertRequests`); nothing was started
    - `{:error, {:refused, 503, body}}` — it is not known which names the
      gateway's issuer has; nothing was started
    - `{:error, {:issue_failed, code, output}}` — the one-shot failed
    - `{:error, {:ensure_failed, reason}}` — issued but `[[cert]]` install failed
  """
  @spec issue(String.t(), keyword()) :: {:ok, map()} | {:error, term()}
  def issue(fqdn, opts \\ []) when is_binary(fqdn) do
    fqdn = normalize_fqdn(fqdn)
    ops = merged_ops(opts)
    domain? = Keyword.get(opts, :domain, true)

    cond do
      fqdn == "" ->
        {:error, :fqdn_required}

      wildcard?(fqdn) ->
        {:error, :wildcard_not_supported}

      claim = CertRequests.claim(fqdn) ->
        refuse(claim)

      true ->
        do_issue(fqdn, ops, domain?)
    end
  end

  @unresolved "certificate_requests_unresolved"

  @doc false
  # The refusal of a claim. An unresolved value has one for listed names as well.
  def refuse({:unresolved, reason}) do
    detail =
      case reason do
        :not_read -> "the requests file has not been read, or cannot be"
        :unreadable -> "the requests file is no valid list"
        :not_durable -> "the requests file could not be synced to the disk"
        :lost -> "the record of the requested names was lost while the controller ran"
      end

    {:error, {:refused, 503, %{error: @unresolved, reason: reason, detail: detail}}}
  end

  def refuse(claim), do: {:error, {:name_has_certificate_request, claim}}

  @doc """
  Resolve an fqdn to an app custom domain, a live site alias, or an error.

  Order: empty and wildcard first, then `Deploy.Registry`, then the alias
  index. A live alias is classified before HTTP-01. `Local` and `Iroh` are
  `:host_routed_elsewhere`. An unreadable index is `:alias_index_unreadable`.
  An unclassifiable base gateway config is `:gateway_config_unreadable`.
  """
  @spec resolve(String.t(), keyword()) ::
          {:app, map()}
          | {:site, String.t()}
          | {:error, atom()}
  def resolve(fqdn, opts \\ []) when is_binary(fqdn) do
    fqdn = normalize_fqdn(fqdn)
    ops = merged_ops(opts)
    app_for = Map.get(ops, :app_for_domain, &app_for_domain/1)
    read_alias = Map.get(ops, :read_alias, &Mjolnir.SecretStore.read_alias/1)
    classify = Map.get(ops, :classify, &Mjolnir.Gateway.Classify.for_host/1)

    cond do
      fqdn == "" ->
        {:error, :fqdn_required}

      wildcard?(fqdn) ->
        {:error, :wildcard_not_supported}

      entry = app_for.(fqdn) ->
        {:app, entry}

      true ->
        resolve_alias(fqdn, read_alias, classify)
    end
  end

  @doc """
  Find the registry entry whose custom domain is `fqdn`, or `nil`.

  Normalization matches `issue/2`: trim, strip one trailing dot, downcase.
  """
  @spec app_for_domain(String.t()) :: map() | nil
  def app_for_domain(fqdn) when is_binary(fqdn) do
    want = normalize_fqdn(fqdn)

    if want == "" do
      nil
    else
      Enum.find(Mjolnir.Deploy.Registry.list(), fn entry ->
        is_binary(entry.custom_domain) and normalize_fqdn(entry.custom_domain) == want
      end)
    end
  end

  @doc """
  Whether a non-operator list should include this certificate.

  The operator (`user_id` `"localhost"`) sees every cert. Anyone else sees an
  owned app domain, or a host whose alias index is a hit. An unreadable index
  omits that host. It does not raise.
  """
  @spec include_cert?(map(), map(), MapSet.t()) :: boolean()
  def include_cert?(cert, user, owned_hosts) when is_map(cert) and is_map(user) do
    host = cert_host(cert) || ""
    down = normalize_fqdn(host)

    user.user_id == "localhost" or
      (down != "" and MapSet.member?(owned_hosts, down)) or
      alias_hit?(host)
  end

  @doc """
  Re-issue at most one installed `[[cert]]` that expires within 30 days.

  Already-expired certificates count. An unreadable `not_after` counts, so a
  certificate we cannot date does not sit there forever. Wildcards are skipped.
  When several are due, the soonest (or undated) one is the only one issued
  this call — the timer runs daily, so the rest drain one per day instead of
  hitting Let's Encrypt all at once. A host with a certificate request is left
  out, so that it cannot stand at the head of the queue. While it is not known
  which hosts have one, nothing is renewed: the run logs one error and returns
  `{:error, {:unresolved, reason}}`, with a reason of `CertRequests.unresolved/0`.
  With `:unreadable` and `:lost` every run ends so until the controller is started
  anew.

  A run that comes while the controller starts lists the blocks at once. Before it
  chooses one, it waits for the first word on the requests, and decides once. If it
  has a host to renew and the deploy registry has no name yet, it waits for that
  too, and calls it once. The two can come in either order. All its waiting
  together is `:first_wait` milliseconds at most. Listing and choosing do not count.
  It goes by `:clock`, as `CertRequests.clock/0` returns it.

  Returns `{:ok, :none}` when no block is due, or the same map as `issue/2`.
  """
  @spec renew_due(keyword()) :: {:ok, :none | map()} | {:error, term()}
  def renew_due(opts \\ []), do: logged_here(fn -> renew_soonest(opts) end)

  # The timer calls by `rpc`. A log event then goes to the node of the caller's group
  # leader, which can halt before it writes it. With a `gl` of this node, every line
  # that this process logs in `fun` is logged here.
  defp logged_here(fun) do
    before = Logger.metadata()[:gl]
    Logger.metadata(gl: self())

    try do
      fun.()
    after
      # Without one before, this takes the key out.
      Logger.metadata(gl: before)
    end
  end

  defp renew_soonest(opts) do
    now = Keyword.get(opts, :now, DateTime.utc_now())
    within = Keyword.get(opts, :within_seconds, @renew_before_seconds)
    ops = merged_ops(opts)

    with {:ok, certs} <- ops.list_certs.() do
      wait = Keyword.get(opts, :first_wait, CertRequests.first_wait())
      {time, _} = clock = Keyword.get_lazy(opts, :clock, &CertRequests.clock/0)
      began = time.()
      claims = CertRequests.claims(wait, clock)
      left = wait - (time.() - began)

      with {:unresolved, reason} <- claims,
           do: none_renewed(reason),
           else: (claims ->
                    renew_next(next_due(certs, claims, now, within), left, clock, ops, opts))
    end
  end

  defp none_renewed(reason) do
    Logger.error(
      "cert renew: nothing is renewed, the certificate requests are unresolved: #{reason}"
    )

    {:error, {:unresolved, reason}}
  end

  defp renew_next(nil, _left, _clock, _ops, _opts) do
    Logger.info("cert renew: none due")
    {:ok, :none}
  end

  defp renew_next(host, left, clock, ops, opts) do
    case renew_allowed?(host, left, clock, ops) do
      :ok ->
        Logger.info("cert renew: issuing #{host}")

        # The value can have changed since the host was chosen.
        case issue(host, Keyword.put(opts, :domain, false)) do
          {:error, {:refused, _, %{error: @unresolved, reason: reason}}} -> none_renewed(reason)
          result -> result
        end

      {:error, :alias_index_unreadable} = err ->
        Logger.error("cert renew: alias index unreadable for #{host}")
        err
    end
  end

  @doc "Like `renew_due/1`, but raises on `{:error, _}` so a systemd oneshot fails."
  @spec renew_due!(keyword()) :: :none | map()
  def renew_due!(opts \\ []) do
    case renew_due(opts) do
      {:ok, result} -> result
      {:error, reason} -> raise "cert renewal failed: #{inspect(reason)}"
    end
  end

  @doc """
  List installed `[[cert]]` entries. Paths and PEMs are stripped — the public
  shape is `%{host, not_after, issuer, sans}` per cert.
  """
  @spec list(keyword()) :: {:ok, [map()]} | {:error, term()}
  def list(opts \\ []) do
    ops = merged_ops(opts)

    case ops.list_certs.() do
      {:ok, certs} -> {:ok, Enum.map(certs, &public_cert/1)}
      {:error, _} = err -> err
    end
  end

  # --- internals -------------------------------------------------------------

  defp do_issue(fqdn, ops, domain?) do
    case ops.issue_cmd.(fqdn) do
      {:ok, issued} ->
        case ops.ensure.(fqdn, issued.cert, issued.key, domain: domain?) do
          {:ok, status} ->
            {:ok,
             %{
               fqdn: fqdn,
               status: status,
               not_after: Map.get(issued, :not_after)
             }}

          {:error, reason} ->
            {:error, {:ensure_failed, reason}}
        end

      {:error, _} = err ->
        err
    end
  end

  defp public_cert(c) when is_map(c) do
    %{
      host: Map.get(c, :host) || Map.get(c, "host"),
      not_after: Map.get(c, :not_after) || Map.get(c, "not_after"),
      issuer: Map.get(c, :issuer) || Map.get(c, "issuer"),
      sans: Map.get(c, :sans) || Map.get(c, "sans")
    }
  end

  defp merged_ops(opts) do
    from_proc = Process.get(:mjolnir_cert_ops) || %{}
    from_env = Application.get_env(:mjolnir, :cert_ops, %{})

    default_ops()
    |> Map.merge(Map.new(from_env))
    |> Map.merge(Map.new(from_proc))
    |> Map.merge(Map.new(Keyword.get(opts, :ops, [])))
  end

  defp default_ops do
    %{
      issue_cmd: &default_issue_cmd/1,
      ensure: &default_ensure/4,
      list_certs: &default_list_certs/0
    }
  end

  defp default_ensure(fqdn, cert, key, opts) do
    gateway_opts = [cert: cert, key: key]

    gateway_opts =
      if Keyword.get(opts, :domain, true) do
        gateway_opts
      else
        Keyword.put(gateway_opts, :domain, false)
      end

    GatewayCerts.ensure(fqdn, gateway_opts)
  end

  defp resolve_alias(fqdn, read_alias, classify) do
    case read_alias.(fqdn) do
      {:ok, _} ->
        case classify.(fqdn) do
          {:ok, kind} when kind in [:local, :iroh] ->
            {:error, :host_routed_elsewhere}

          {:ok, _} ->
            {:site, fqdn}

          {:error, _} ->
            {:error, :gateway_config_unreadable}
        end

      :not_found ->
        {:error, :name_not_found}

      {:error, _} ->
        {:error, :alias_index_unreadable}
    end
  end

  # An app host does not consult the alias index. Any other host must be
  # readable (hit or missing file) before Let's Encrypt runs. Renewal does
  # not re-classify Local/Iroh.
  defp renew_allowed?(host, left, {time, _} = clock, ops) do
    app_for =
      Map.get_lazy(ops, :app_for_domain, fn ->
        await_registry(time.() + left, clock)
        &app_for_domain/1
      end)

    read_alias = Map.get(ops, :read_alias, &Mjolnir.SecretStore.read_alias/1)

    if app_for.(host) do
      :ok
    else
      case read_alias.(host) do
        {:error, _} -> {:error, :alias_index_unreadable}
        _ -> :ok
      end
    end
  end

  # The run can come before the application has started the registry. If it does
  # not come, the call to it fails as it does without this.
  defp await_registry(until, {now, sleep} = clock) do
    left = until - now.()

    if left > 0 and Process.whereis(Mjolnir.Deploy.Registry) == nil do
      sleep.(1)
      await_registry(until, clock)
    end
  end

  defp alias_hit?(host) do
    case Mjolnir.SecretStore.read_alias(normalize_fqdn(host)) do
      {:ok, _} -> true
      _ -> false
    end
  end

  defp default_list_certs, do: GatewayCerts.list()

  # One-shot as the mjolnir user so ProtectSystem=strict on mjolnir.service
  # does not block the http-01 webroot. The running gateway serves it.
  defp default_issue_cmd(fqdn) do
    slug = GatewayCerts.slugify(fqdn)
    out = Path.join(issued_dir(), slug)
    email = acme_email()
    http01_dir = http01_dir()

    args = [
      "--wait",
      "--collect",
      "--uid=mjolnir",
      "--gid=mjolnir",
      @gateway_bin,
      "cert",
      "issue",
      "--domain",
      fqdn,
      "--email",
      email,
      "--out",
      out,
      "--http01-dir",
      http01_dir
    ]

    case System.cmd("systemd-run", args, stderr_to_stdout: true) do
      {_output, 0} ->
        read_issued(out)

      {output, code} ->
        Logger.error("cert issue failed for #{fqdn} (exit #{code})")
        {:error, {:issue_failed, code, output}}
    end
  rescue
    e ->
      {:error, {:issue_failed, :spawn, Exception.message(e)}}
  end

  defp read_issued(out) do
    cert_path = Path.join(out, "fullchain.pem")
    key_path = Path.join(out, "privkey.pem")

    with {:ok, cert} <- File.read(cert_path),
         {:ok, key} <- File.read(key_path) do
      {:ok, %{cert: cert, key: key, not_after: read_not_after(out)}}
    else
      {:error, reason} -> {:error, {:issue_failed, :missing_pem, reason}}
    end
  end

  defp read_not_after(out) do
    case File.read(Path.join(out, "metadata.json")) do
      {:ok, json} ->
        case Jason.decode(json) do
          {:ok, %{"not_after_unix" => secs}} when is_integer(secs) ->
            secs |> DateTime.from_unix!() |> DateTime.to_iso8601()

          _ ->
            nil
        end

      _ ->
        nil
    end
  end

  defp next_due(certs, claims, now, within) do
    certs
    |> Enum.map(&cert_host/1)
    |> Enum.reject(&is_nil/1)
    |> Enum.reject(&wildcard?/1)
    |> Enum.reject(&claimed?(&1, claims))
    |> Enum.filter(&due?(&1, cert_not_after(certs, &1), now, within))
    |> Enum.sort_by(&expiry_unix(cert_not_after(certs, &1)))
    |> List.first()
  end

  defp claimed?(host, claims) do
    if claims != %{} and is_map_key(claims, CertRequests.normalize(host)) do
      Logger.error("cert renew: #{host} has a certificate request, its [[cert]] is not renewed")
      true
    else
      false
    end
  end

  defp cert_host(c), do: Map.get(c, :host) || Map.get(c, "host")

  defp cert_not_after(certs, host) do
    certs
    |> Enum.find(fn c -> cert_host(c) == host end)
    |> then(fn c -> Map.get(c, :not_after) || Map.get(c, "not_after") end)
  end

  defp due?(_host, not_after, now, within) do
    case expiry(not_after) do
      {:ok, dt} -> DateTime.diff(dt, now, :second) <= within
      :error -> true
    end
  end

  defp expiry_unix(not_after) do
    case expiry(not_after) do
      {:ok, dt} -> DateTime.to_unix(dt)
      :error -> 0
    end
  end

  defp expiry(%DateTime{} = dt), do: {:ok, dt}

  defp expiry(secs) when is_integer(secs) do
    case DateTime.from_unix(secs) do
      {:ok, dt} -> {:ok, dt}
      _ -> :error
    end
  end

  defp expiry(stamp) when is_binary(stamp) do
    stamp = stamp |> String.trim() |> String.replace_prefix("notAfter=", "")

    case DateTime.from_iso8601(stamp) do
      {:ok, dt, _} ->
        {:ok, dt}

      _ ->
        openssl_time(stamp)
    end
  end

  defp expiry(_), do: :error

  # `openssl x509 -enddate`: "Sep 22 22:42:17 2026 GMT" (day may be space-padded).
  defp openssl_time(stamp) do
    case Regex.run(
           ~r/\A([A-Z][a-z]{2})\s+(\d{1,2})\s+(\d{2}):(\d{2}):(\d{2})\s+(\d{4})\s+GMT\z/,
           stamp
         ) do
      [_, mon, day, hour, min, sec, year] ->
        with {:ok, month} <- month_number(mon),
             {:ok, naive} <-
               NaiveDateTime.new(
                 String.to_integer(year),
                 month,
                 String.to_integer(day),
                 String.to_integer(hour),
                 String.to_integer(min),
                 String.to_integer(sec)
               ) do
          DateTime.from_naive(naive, "Etc/UTC")
        else
          _ -> :error
        end

      _ ->
        :error
    end
  end

  defp month_number(mon) do
    months = ~w(Jan Feb Mar Apr May Jun Jul Aug Sep Oct Nov Dec)

    case Enum.find_index(months, &(&1 == mon)) do
      nil -> :error
      idx -> {:ok, idx + 1}
    end
  end

  defp normalize_fqdn(fqdn) do
    fqdn |> String.trim() |> String.trim_trailing(".") |> String.downcase()
  end

  defp wildcard?(fqdn), do: String.starts_with?(fqdn, "*.")

  defp http01_dir do
    Application.get_env(:mjolnir, :http01_dir, @default_http01_dir)
  end

  defp issued_dir do
    Application.get_env(:mjolnir, :cert_issue_out_dir, @default_issued_dir)
  end

  defp acme_email do
    Application.get_env(:mjolnir, :acme_email, @default_email)
  end
end
