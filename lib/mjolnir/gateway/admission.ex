defmodule Mjolnir.Gateway.Admission do
  @moduledoc false

  alias Mjolnir.Deploy.Registry
  alias Mjolnir.Gateway.Config
  alias Mjolnir.Gateway.Names
  alias Mjolnir.Gateway.Routes

  @doc """
  Before a deploy replaces a running VM. A domainless app skips the gateway
  check. An effective domain, given or inherited, takes the same host and
  declared-apex rules as setting the domain.
  """
  @spec for_deploy(String.t(), String.t() | nil, keyword()) :: :ok | {:error, term()}
  def for_deploy(app_name, explicit_domain, opts \\ []) do
    entry =
      case registry_get(opts).(app_name) do
        {:ok, entry} -> entry
        _ -> nil
      end

    if domain = effective_domain(explicit_domain, entry) do
      with :ok <- screen_name(domain, opts) do
        if Keyword.get(opts, :routes_enabled, false), do: declared_apex(domain, opts), else: :ok
      end
    else
      :ok
    end
  end

  @doc "Host rules for a name the caller is binding. Does not require an apex match."
  @spec screen_name(String.t(), keyword()) :: :ok | {:error, atom()}
  def screen_name(fqdn, opts \\ []) do
    with :ok <- Names.check(fqdn) do
      reserved(fqdn, opts)
    end
  end

  defp reserved(fqdn, opts) do
    case Keyword.get(opts, :reserved_hosts, &Config.reserved_hosts/0).() do
      {:ok, %MapSet{} = set} ->
        if MapSet.member?(set, fqdn), do: {:error, :host_reserved}, else: :ok

      _ ->
        {:error, :gateway_config_unreadable}
    end
  end

  defp effective_domain(explicit, _entry) when is_binary(explicit) and explicit != "",
    do: explicit

  defp effective_domain(_explicit, entry) do
    domain = entry && Map.get(entry, :custom_domain)
    if is_binary(domain) and domain != "", do: domain, else: nil
  end

  defp declared_apex(fqdn, opts) do
    case Keyword.get(opts, :apexes, &Config.apex_suffixes/0).() do
      {:ok, list} when is_list(list) -> match_apex(fqdn, list)
      list when is_list(list) -> match_apex(fqdn, list)
      _ -> {:error, :gateway_config_unreadable}
    end
  end

  defp match_apex(fqdn, apexes) do
    case Routes.split_fqdn(fqdn, apexes) do
      {:ok, _} -> :ok
      {:error, :no_apex} -> {:error, {:apex_not_registered, fqdn, apexes}}
    end
  end

  defp registry_get(opts) do
    Keyword.get(opts, :registry_get, &Registry.get/1)
  end
end
