defmodule Mjolnir.API.Domains do
  @moduledoc """
  Custom-domain management for deployed apps (gge.12.2, API half).

  Backs the `PUT/DELETE /api/apps/:app/domain` and `GET /api/apps` endpoints in
  `Mjolnir.API.Router`. All registry mutations are **merge-aware**: the gateway
  route for an app is dropped the moment its registry entry loses `custom_domain`
  + `port` (see `Mjolnir.Gateway.Routes.desired_specs/2`), and `Registry.put`
  builds a *fresh* `Entry` from the attrs it is given — so a naive put that omits
  `release_snapshot`/`service_vm_id`/`url`/`port` would silently strip the app's
  routing. Every write here therefore reads the current entry, merges the change,
  and writes back the full attr set.

  ## Apex validation

  A drop-in route can only name an apex the gateway already declares in a
  `[[domain]]` block. `set_domain/3` rejects a name that is not canonical DNS,
  a name already used by a `[[route]]` outside the generated file, an
  unreadable gateway config, and a name that matches no declared apex.

  ## Cert reporting only

  Certificate provisioning is a separate lane (gge.12.4, `Mjolnir.Gateway.Certs`).
  This module never provisions — it only *reports* `cert_present` by checking
  whether a cert file for the fqdn exists.

  ## The ops seam (macOS-testable)

  Registry, reconcile, apex, VM-liveness, IP-resolution, and cert-check effects
  all go through an injectable `ops` map; tests pass a fake registry + fake
  reconcile so the merge/validate/reconcile behaviour is verified without a live
  server.
  """

  require Logger

  alias Mjolnir.Deploy.Registry
  alias Mjolnir.Gateway.Routes

  @typedoc "Injectable effect seam; defaults capture the real modules."
  @type ops :: %{
          registry_get: (String.t() -> {:ok, Registry.Entry.t()} | {:error, :not_found}),
          registry_put: (String.t(), map() -> {:ok, Registry.Entry.t()} | {:error, term()}),
          registry_list: (-> [Registry.Entry.t()]),
          reconcile: (-> any()),
          apexes: (-> [String.t()] | {:ok, [String.t()]} | {:error, :gateway_config_unreadable}),
          reserved_hosts: (-> {:ok, MapSet.t()} | {:error, :gateway_config_unreadable}),
          running_vm_ids: (-> [String.t()] | MapSet.t()),
          ip_resolver: (String.t() -> String.t()),
          cert_present: (String.t() -> boolean()),
          http01_ready: (String.t() -> boolean())
        }

  @doc """
  Set (or change) an app's custom domain.

  Reads the current registry entry, validates the fqdn's apex is configured,
  merges `custom_domain: fqdn` in, writes the full attr set back, and triggers a
  gateway reconcile.

  Returns:
    - `{:ok, %{app, fqdn, backend, apex_registered: true, cert_present}}`
    - `{:error, :not_found}` — no deployed app by that name
    - `{:error, :invalid_fqdn}`
    - `{:error, :host_reserved}`
    - `{:error, :gateway_config_unreadable}`
    - `{:error, {:apex_not_registered, fqdn, apexes}}` — fqdn matches no apex
    - `{:error, {:registry_failed, reason}}`
  """
  @spec set_domain(String.t(), String.t(), keyword()) ::
          {:ok, map()} | {:error, term()}
  def set_domain(app_name, fqdn, opts \\ []) when is_binary(app_name) and is_binary(fqdn) do
    ops = merged_ops(opts)

    with :ok <- Mjolnir.Gateway.Names.check(fqdn) do
      ops = share_check(ops)

      with {:ok, apexes} <- load_apexes(ops) do
        commit_domain(app_name, fqdn, apexes, ops)
      end
    end
  end

  defp commit_domain(app_name, fqdn, apexes, ops) do
    with :ok <- reserved?(fqdn, ops),
         {:ok, entry} <- ops.registry_get.(app_name),
         {:ok, {_sub, _apex}} <- validate_apex(fqdn, apexes),
         {:ok, updated} <-
           ops.registry_put.(app_name, merge_attrs(entry, %{custom_domain: fqdn})) do
      ops.reconcile.()

      {:ok,
       %{
         app: app_name,
         fqdn: fqdn,
         backend: backend(updated, ops),
         apex_registered: true,
         cert_present: ops.cert_present.(fqdn)
       }}
    else
      {:error, :not_found} ->
        {:error, :not_found}

      {:error, :invalid_fqdn} ->
        {:error, :invalid_fqdn}

      {:error, :host_reserved} ->
        {:error, :host_reserved}

      {:error, :gateway_config_unreadable} ->
        {:error, :gateway_config_unreadable}

      {:error, :no_apex} ->
        {:error, {:apex_not_registered, fqdn, apexes}}

      {:error, reason} ->
        {:error, {:registry_failed, reason}}
    end
  end

  @doc """
  Clear an app's custom domain (merge-aware) and reconcile.

  Returns `{:ok, %{app, removed: true}}` or `{:error, :not_found}`.
  """
  @spec remove_domain(String.t(), keyword()) :: {:ok, map()} | {:error, term()}
  def remove_domain(app_name, opts \\ []) when is_binary(app_name) do
    ops = merged_ops(opts)

    with {:ok, entry} <- ops.registry_get.(app_name),
         {:ok, _updated} <-
           ops.registry_put.(app_name, merge_attrs(entry, %{custom_domain: nil})) do
      ops.reconcile.()
      {:ok, %{app: app_name, removed: true}}
    else
      {:error, :not_found} -> {:error, :not_found}
      {:error, reason} -> {:error, {:registry_failed, reason}}
    end
  end

  @doc """
  List all deployed apps joined with their live gateway backend.

  Each entry is `%{app_name, url, custom_domain, service_vm_id, backend, port,
  apex_registered, cert_present, http01_ready}` where `backend` is
  `"<guest_ip>:<port>"` when the app's service VM is currently running/local
  (and a port is known), else `nil`.

  `apex_registered` / `cert_present` / `http01_ready` are `nil` when the app
  has no `custom_domain`. Otherwise:

    * `apex_registered` — `true` when `custom_domain`'s apex is currently in
      `:gateway_apexes` (so the reconciler can emit a route), `false` when it
      is not (the app is silently 400ing — mjolnir-1pk). Computed live against
      the *current* config, so it catches the case that bit us on 2026-08-07:
      the domain was valid when set, but the apex it needs was later dropped
      from `:gateway_apexes`.
    * `cert_present` — a serving `[[cert]]` exists for the fqdn.
    * `http01_ready` — HTTP-01 can issue for this name (exact name, not `*.`).
  """
  @spec list_apps(keyword()) :: [map()]
  def list_apps(opts \\ []) do
    ops = merged_ops(opts)
    running = running_set(ops.running_vm_ids.())
    apexes = load_apexes(ops)

    for entry <- ops.registry_list.() do
      %{
        app_name: entry.app_name,
        url: entry.url,
        custom_domain: entry.custom_domain,
        service_vm_id: entry.service_vm_id,
        port: entry.port,
        backend: live_backend(entry, running, ops),
        apex_registered: apex_registered?(entry.custom_domain, apexes),
        cert_present: cert_present?(entry.custom_domain, ops),
        http01_ready: http01_ready?(entry.custom_domain, ops),
        # Carried for Mjolnir.Policy.App.filter_readable/2 (mjolnir-xuv). The
        # router strips it before rendering so the documented GET /api/apps
        # response shape is unchanged.
        owner_id: entry.owner_id
      }
    end
  end

  # --- internals -------------------------------------------------------------

  defp validate_apex(fqdn, apexes) do
    case Routes.split_fqdn(fqdn, apexes) do
      {:ok, _} = ok -> ok
      {:error, :no_apex} = err -> err
    end
  end

  # Reserved hosts and apexes come from one checked document when the
  # caller did not supply either read.
  defp share_check(%{apexes: apexes, reserved_hosts: reserved} = ops) do
    defaults? =
      apexes == (&Mjolnir.Gateway.Config.apex_suffixes/0) and
        reserved == (&Mjolnir.Gateway.Config.reserved_hosts/0)

    if defaults? do
      case Mjolnir.Gateway.Config.admission_snapshot(ops.check_opts) do
        {:ok, %{reserved: set, apexes: list}} ->
          %{ops | apexes: fn -> {:ok, list} end, reserved_hosts: fn -> {:ok, set} end}

        _ ->
          %{
            ops
            | apexes: fn -> {:error, :gateway_config_unreadable} end,
              reserved_hosts: fn -> {:error, :gateway_config_unreadable} end
          }
      end
    else
      ops
    end
  end

  defp load_apexes(ops) do
    case ops.apexes.() do
      {:ok, list} when is_list(list) -> {:ok, list}
      {:error, :gateway_config_unreadable} -> {:error, :gateway_config_unreadable}
      list when is_list(list) -> {:ok, list}
      _ -> {:error, :gateway_config_unreadable}
    end
  end

  defp reserved?(fqdn, ops) do
    case ops.reserved_hosts.() do
      {:ok, %MapSet{} = set} ->
        if MapSet.member?(set, fqdn), do: {:error, :host_reserved}, else: :ok

      _ ->
        {:error, :gateway_config_unreadable}
    end
  end

  defp apex_registered?(nil, _apexes), do: nil
  defp apex_registered?("", _apexes), do: nil
  defp apex_registered?(_fqdn, {:error, _}), do: nil

  defp apex_registered?(fqdn, {:ok, apexes}) do
    case Routes.split_fqdn(fqdn, apexes) do
      {:ok, _} -> true
      {:error, :no_apex} -> false
    end
  end

  defp cert_present?(nil, _ops), do: nil
  defp cert_present?("", _ops), do: nil
  defp cert_present?(fqdn, ops), do: ops.cert_present.(fqdn)

  defp http01_ready?(nil, _ops), do: nil
  defp http01_ready?("", _ops), do: nil
  defp http01_ready?(fqdn, ops), do: ops.http01_ready.(fqdn)

  # Rebuild the full settable attr set from the current entry, then apply the
  # override. Every Registry.Entry field the reconciler/route generator relies on
  # must be re-supplied or Registry.put wipes it.
  defp merge_attrs(%Registry.Entry{} = e, override) do
    %{
      release_snapshot: e.release_snapshot,
      service_vm_id: e.service_vm_id,
      url: e.url,
      port: e.port,
      custom_domain: e.custom_domain,
      owner_id: e.owner_id,
      stateful: e.stateful
    }
    |> Map.merge(override)
  end

  # Backend for the just-written entry (used in the set_domain response). Unlike
  # list_apps this does not gate on VM liveness — the caller just set the domain
  # and wants to see the intended backend.
  defp backend(%Registry.Entry{service_vm_id: vm_id, port: port}, ops)
       when is_binary(vm_id) and is_integer(port) do
    "#{ops.ip_resolver.(vm_id)}:#{port}"
  end

  defp backend(_entry, _ops), do: nil

  defp live_backend(%Registry.Entry{service_vm_id: vm_id, port: port}, running, ops)
       when is_binary(vm_id) and is_integer(port) do
    if MapSet.member?(running, vm_id), do: "#{ops.ip_resolver.(vm_id)}:#{port}", else: nil
  end

  defp live_backend(_entry, _running, _ops), do: nil

  defp running_set(%MapSet{} = set), do: set
  defp running_set(list) when is_list(list), do: MapSet.new(list)

  defp merged_ops(opts), do: Map.merge(default_ops(), Map.new(Keyword.get(opts, :ops, [])))

  defp default_ops do
    %{
      registry_get: &Registry.get/1,
      registry_put: &Registry.put/2,
      registry_list: &Registry.list/0,
      reconcile: &Mjolnir.Gateway.RouteReconciler.trigger/0,
      apexes: &Mjolnir.Gateway.Config.apex_suffixes/0,
      reserved_hosts: &Mjolnir.Gateway.Config.reserved_hosts/0,
      running_vm_ids: &default_running_vm_ids/0,
      ip_resolver: &Mjolnir.Network.allocate_ip/1,
      check_opts: [],
      cert_present: &default_cert_present/1,
      http01_ready: &default_http01_ready/1
    }
  end

  defp default_running_vm_ids do
    Mjolnir.VM.list()
    |> Enum.filter(&(Map.get(&1, :state) == :running))
    |> Enum.map(& &1.id)
  rescue
    _ -> []
  catch
    :exit, _ -> []
  end

  # Reports whether TLS is wired for the fqdn by checking the authoritative
  # gateway `[[cert]]` config (via the cert lane). Reporting only — never
  # provisions; use Mjolnir.Gateway.Certs.ensure/2 for that.
  defp default_cert_present(fqdn) do
    Mjolnir.Gateway.Certs.present?(fqdn)
  end

  # Exact names are HTTP-01-issuable. Wildcards are not (v1 has no DNS-01
  # `--wildcard` path on this surface).
  defp default_http01_ready(fqdn) do
    is_binary(fqdn) and fqdn != "" and not String.starts_with?(fqdn, "*.")
  end
end
