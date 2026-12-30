defmodule Mjolnir.API.CertStore do
  @moduledoc """
  Certificates of names on the store allow-list, as the API answers for them.

  For such a name `POST /api/certs/issue` orders nothing itself. It adds a
  certificate request (`Mjolnir.Gateway.CertRequests`) and waits for the running
  gateway to serve the certificate. What is served is read from the gateway's
  query socket and from nowhere else; without an answer nothing positive is said.

  Every function first tests the name against the published allow-list. A name
  that is not on it goes no further, so for it the router does what it did before
  this module existed.

  Tests replace the effects with `Process.put(:mjolnir_cert_store_ops, map)`, or
  with the application key `:cert_store_ops` where the caller is another process.
  """

  require Logger

  alias Mjolnir.API.Certs
  alias Mjolnir.Gateway.{CertRequests, Config, Serving}

  @wait_ms 120_000
  @poll_ms 1_000
  @ask_ms 1_000

  @type subject :: {:app, String.t()} | {:site, String.t()}
  @type refusal :: {:refused, pos_integer(), map()}

  @doc """
  What bound a listed name: an app, or else a live site alias. Nil for a name
  that is not on the list. The order and the errors are those of
  `Mjolnir.API.Certs.resolve/2`; the class of the host is looked up in `issue/3`.

  Only the list decides, and it does not change while the controller runs. So a
  listed name never gets to the one-shot issue, whatever becomes of the requests
  during the call.
  """
  @spec subject(String.t()) :: nil | {:store, subject()} | {:error, atom()}
  def subject(fqdn) do
    if CertRequests.listed?(fqdn), do: find(CertRequests.normalize(fqdn), ops())
  end

  defp find(name, ops) do
    if entry = ops.app_for_domain.(name) do
      {:store, {:app, entry.app_name}}
    else
      case ops.read_alias.(name) do
        {:ok, {_owner, site}} -> if site?(site), do: {:store, {:site, site}}, else: unreadable()
        :not_found -> {:error, :name_not_found}
        {:error, _} -> unreadable()
      end
    end
  end

  # The index is read as it is, and the site becomes part of the request.
  defp site?(site), do: is_binary(site) and site != "" and String.valid?(site)
  defp unreadable, do: {:error, :alias_index_unreadable}

  # ── Issue ──────────────────────────────────────────────────────────────────

  @doc """
  Obtain a certificate for a listed name through the gateway. The caller has
  been authorized for `subject`.

  `{:ok, %{fqdn, status, not_after}}` with `:unchanged`, `:installed`, or
  `:pending` when the gateway does not serve one within 120 seconds. A request
  stays in force whatever this returns. While the certificate requests are
  unresolved the name is refused as every other is, and nothing is asked.
  """
  @spec issue(String.t(), subject(), String.t() | nil) :: {:ok, map()} | {:error, refusal()}
  def issue(fqdn, subject, user_id) do
    if reason = CertRequests.unresolved(),
      do: Certs.refuse({:unresolved, reason}),
      else: obtain(fqdn, subject, user_id)
  end

  defp obtain(fqdn, subject, user_id) do
    name = CertRequests.normalize(fqdn)
    ops = ops()

    with {:ok, declared} <- declaration(ops.classify.(name), subject) do
      before = look(name, ops, @ask_ms)

      with :ok <- admit(declared, name, subject, user_id, ops) do
        if served_exactly?(before),
          do: done(name, :unchanged, before),
          else: await(name, before, ops, ops.now.() + ops.wait_ms, nil)
      end
    end
  end

  # One answer of the loader decides everything that is decided before a write.
  # A host that is routed elsewhere is refused as such also when this gateway
  # orders nothing.
  defp declaration({:ok, %{class: class}}, {:site, _}) when class in ~w(local iroh),
    do: refuse(409, "host_routed_elsewhere")

  defp declaration({:error, :gateway_config_unreadable}, _),
    do: refuse(503, "gateway_config_unreadable")

  defp declaration({:error, :unsupported}, _), do: unsupported()
  defp declaration({:ok, %{http01: false}}, _), do: unsupported()
  defp declaration({:ok, %{declared: nil}}, _), do: {:ok, :request}
  defp declaration({:ok, %{declared: %{declared_by: "request"}}}, _), do: {:ok, :request}

  defp declaration({:ok, %{declared: %{issuer: issuer}}}, _) when issuer in ~w(dns-01 http-01),
    do: {:ok, :base}

  defp declaration({:ok, %{declared: declared}}, _) do
    refuse(409, "name_managed_by_gateway", %{
      detail:
        "the gateway configuration declares this name: issuer #{declared.issuer || "none"}, " <>
          "by #{declared.declared_by}" <> if(r = declared.reason, do: " (#{r})", else: "")
    })
  end

  defp unsupported do
    refuse(503, "certificate_requests_unsupported", %{
      detail: "this gateway does not order requested names"
    })
  end

  defp admit(:base, _name, _subject, _user_id, _ops), do: :ok

  defp admit(:request, name, {binding, ref}, user_id, ops) do
    info = %{binding: Atom.to_string(binding), binding_ref: ref, requested_by: user_id}

    case ops.request.(name, info) do
      {:ok, _} -> :ok
      {:error, reason} -> admission_error(reason)
    end
  end

  defp admission_error(:withdrawal_in_progress),
    do: refuse(409, "certificate_withdrawal_in_progress")

  defp admission_error(:stored_directory) do
    refuse(409, "name_has_stored_directory", %{
      detail: "an operator removes the name's directory from the gateway's store first"
    })
  end

  defp admission_error({:old_path_files, dir}) do
    refuse(409, "name_has_old_path_files", %{detail: "certificate files exist at #{dir}"})
  end

  defp admission_error(:full), do: refuse(503, "certificate_requests_full")
  defp admission_error(:unreadable), do: refuse(503, "certificate_requests_unreadable")

  defp admission_error(:unwritable) do
    refuse(503, "certificate_requests_unwritable", %{detail: "the request is not written"})
  end

  # Of a request that was there before, a failed write does not say that it is
  # gone: the gateway may go on ordering it.
  defp admission_error(:unconfirmed) do
    refuse(503, "certificate_requests_unwritable", %{
      detail:
        "a request for this name was recorded, and the requests file could not be written " <>
          "again to confirm it; it may be in force; send it again"
    })
  end

  defp admission_error(:not_updated) do
    refuse(503, "certificate_requests_unwritable", %{
      detail:
        "a request for this name was recorded, and the change to it could not be written; " <>
          "the earlier one may be in force; send it again"
    })
  end

  # The state can have changed since `issue/3` looked at it.
  defp admission_error(:unresolved), do: Certs.refuse({:unresolved, :not_durable})

  defp admission_error(:uncertain) do
    refuse(503, "certificate_requests_uncertain", %{
      detail: "the request is written and may not survive a crash of the host; send it again"
    })
  end

  defp admission_error(:unknown) do
    refuse(503, "certificate_requests_uncertain", %{
      detail: "it is not known whether the request is written; send it again"
    })
  end

  defp admission_error(:store_unobserved) do
    refuse(503, "certificate_store_unobserved", %{
      detail: "the gateway did not answer about this name; send the request again"
    })
  end

  # The list of the process that answers is not the one this call was tested with.
  defp admission_error(:not_listed), do: refuse(503, "certificate_requests_unsupported")

  defp refuse(status, error, more \\ %{}),
    do: {:error, {:refused, status, Map.put(more, :error, error)}}

  defp await(name, before, ops, deadline, logged) do
    left = deadline - ops.now.()

    if left <= 0 do
      pending(name)
    else
      answer = look(name, ops, min(@ask_ms, left), logged)

      cond do
        # Whatever it says, it came when the wait was over.
        ops.now.() >= deadline ->
          pending(name)

        served_exactly?(answer) ->
          done(name, :installed, answer)

        kind = new_failure(before, answer) ->
          Logger.error("Cert issue failed for #{name}: #{kind}")
          refuse(500, "cert_issue_failed", %{reason: kind})

        true ->
          ops.sleep.(max(min(ops.poll_ms, deadline - ops.now.()), 0))
          await(name, before, ops, deadline, if(is_map(answer), do: nil, else: answer))
      end
    end
  end

  defp pending(name), do: {:ok, %{fqdn: name, status: :pending, not_after: nil}}

  defp done(name, status, answer) do
    not_after = answer.served.not_after |> DateTime.from_unix!() |> DateTime.to_iso8601()
    {:ok, %{fqdn: name, status: status, not_after: not_after}}
  end

  # From the catalog part of an answer alone. An attempt that is reported as
  # stored may not have reached the listener yet.
  defp served_exactly?(%{covered: true, exact: true}), do: true
  defp served_exactly?(_), do: false

  # Only an attempt that started after the look before the write is this call's.
  defp new_failure(%{instance: instance, attempt_seq: seen}, %{
         instance: now_instance,
         last_attempt: %{state: "failed", seq: seq, kind: kind}
       })
       when is_integer(seq) and (now_instance != instance or seq > seen),
       do: kind

  defp new_failure(_, _), do: nil

  # ── The gateway's answer ───────────────────────────────────────────────────

  # The host's part of an answer, or the word that says why there is none. The
  # word is logged when it is not the one logged last.
  defp look(name, ops, deadline_ms, logged \\ nil) do
    case ask([host: name], ops, host: name, deadline_ms: deadline_ms) do
      {:ok, %{host: host}} ->
        host

      {:none, word} ->
        if word != logged, do: unobserved(word)
        word
    end
  end

  defp ask(questions, ops, opts) do
    case ops.ask.(questions, [op: :certificates] ++ opts) do
      {:ok, %{answers: answers}} -> {:ok, answers}
      :absent -> {:none, "absent"}
      :bad_request -> {:none, "bad_request"}
      {:unavailable, word} -> {:none, word}
    end
  end

  defp unobserved(word), do: Logger.warning("Cert store: the gateway gave no answer: #{word}")

  # ── Projections ────────────────────────────────────────────────────────────

  @doc "The answer to setting a domain, with the gateway's word for a listed name."
  @spec domain(map()) :: map()
  def domain(%{fqdn: fqdn} = result) do
    if CertRequests.listed?(fqdn) do
      state =
        case look(CertRequests.normalize(fqdn), ops(), @ask_ms) do
          %{covered: true} -> "served"
          %{} -> "absent"
          _ -> "unknown"
        end

      put_state(result, state)
    else
      result
    end
  end

  @doc "The app list. One question to the gateway covers every listed domain in it."
  @spec apps([map()]) :: [map()]
  def apps(apps) do
    case for(%{custom_domain: fqdn} <- apps, CertRequests.listed?(fqdn), do: fqdn) do
      [] ->
        apps

      domains ->
        states = states(Enum.map(domains, &CertRequests.normalize/1))

        Enum.map(apps, fn app ->
          if app.custom_domain in domains,
            do: put_state(app, states.(CertRequests.normalize(app.custom_domain))),
            else: app
        end)
    end
  end

  defp states(names) do
    case ask([names: names], ops(), []) do
      {:ok, %{names: answers}} ->
        &answers[&1].cert_state

      {:none, word} ->
        unobserved(word)
        fn _ -> "unknown" end
    end
  end

  defp put_state(map, state),
    do: Map.merge(map, %{cert_present: state == "served", cert_state: state})

  @doc """
  The certificate list with an entry from the store for each listed name that has
  no `[[cert]]` block, and the fields that go beside it.
  """
  @spec extend([map()]) :: {[map()], map()}
  def extend(certs) do
    case CertRequests.allow_list() do
      [] ->
        {certs, %{}}

      names ->
        blocks = for %{host: host} when is_binary(host) <- certs, do: CertRequests.normalize(host)

        case ask([names: names], ops(), []) do
          {:ok, %{names: answers}} ->
            stored =
              for name <- names, name not in blocks, stored = answers[name].stored do
                %{
                  host: name,
                  not_after: openssl_text(stored.not_after),
                  issuer: stored.issuer_dn,
                  sans: stored.names
                }
              end

            {certs ++ stored, %{}}

          {:none, word} ->
            unobserved(word)
            {certs, %{partial: true}}
        end
    end
  end

  # As `openssl x509 -enddate` prints it: "Mar  5 12:00:00 2027 GMT".
  defp openssl_text(unix),
    do: unix |> DateTime.from_unix!() |> Calendar.strftime("%b %_d %H:%M:%S %Y GMT")

  @doc "The refusal of the one-shot issue for a name that has a request."
  @spec claimed(String.t(), :requested | :withdrawing) :: map()
  def claimed(fqdn, state) do
    %{
      error: "name_has_certificate_request",
      fqdn: CertRequests.normalize(fqdn),
      state: state,
      detail:
        "the gateway's issuer has this name until an operator's " <>
          "Mjolnir.Gateway.CertRequests.withdraw/1 is complete"
    }
  end

  # ── Effects ────────────────────────────────────────────────────────────────

  defp ops do
    %{
      app_for_domain: &Certs.app_for_domain/1,
      read_alias: &Mjolnir.SecretStore.read_alias/1,
      classify: &Config.classify_declared/1,
      request: &CertRequests.request/2,
      ask: &Serving.ask/2,
      now: fn -> System.monotonic_time(:millisecond) end,
      sleep: &Process.sleep/1,
      wait_ms: @wait_ms,
      poll_ms: @poll_ms
    }
    |> Map.merge(Application.get_env(:mjolnir, :cert_store_ops, %{}))
    |> Map.merge(Process.get(:mjolnir_cert_store_ops) || %{})
  end
end
