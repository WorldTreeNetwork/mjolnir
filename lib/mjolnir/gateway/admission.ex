defmodule Mjolnir.Gateway.Admission do
  @moduledoc false

  alias Mjolnir.Deploy.Registry
  alias Mjolnir.Gateway.Config
  alias Mjolnir.Gateway.Names

  @doc """
  Before a deploy response is committed. A domainless app skips the gateway
  check. Two or more retiring VMs refuse the deploy.
  """
  @spec for_deploy(String.t(), String.t() | nil, keyword()) :: :ok | {:error, atom()}
  def for_deploy(app_name, explicit_domain, opts \\ []) do
    entry =
      case registry_get(opts).(app_name) do
        {:ok, entry} -> entry
        _ -> nil
      end

    cond do
      retiring_count(entry) >= 2 ->
        {:error, :cutover_pending}

      domain = effective_domain(explicit_domain, entry) ->
        screen_name(domain, opts)

      true ->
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

  defp retiring_count(nil), do: 0

  defp retiring_count(entry) do
    case Map.get(entry, :retiring) do
      list when is_list(list) -> length(list)
      _ -> 0
    end
  end

  defp registry_get(opts) do
    Keyword.get(opts, :registry_get, &Registry.get/1)
  end
end
