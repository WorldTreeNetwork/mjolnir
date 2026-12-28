defmodule Mjolnir.Sites.DefaultHost do
  @moduledoc """
  Hosts under `sites.worldtree.network`.

  Every published site has an automatic name, `<site>-<fp8>.<apex>`. `fp8` is
  the first 8 characters of the lowercase base32 form of the fingerprint
  bytes. The gateway serves it when exactly one known fingerprint has that
  prefix.

  A short name, `<label>.<apex>`, is a separate alias. It is a one-year
  lease dated from the alias record's `created_at`. Renewing is a new signed
  record. After the lease, the name is dark for 90 days, then another key
  may claim it. A lost key cannot renew, so the name comes back on its own.
  """

  alias Mjolnir.Base58
  alias Mjolnir.SecretStore
  alias Mjolnir.Sites.AliasRecord

  @fp_chars 8
  @lease_days 365
  @quarantine_days 90
  @base32 ~c"abcdefghijklmnopqrstuvwxyz234567"

  @reserved MapSet.new(~w(
    www api mail ns ns1 ns2 admin auth login status abuse postmaster
    wpad autodiscover identikey worldtree mjolnir call edge park mimir
    vm media-relay sites
  ))

  @spec apex() :: String.t()
  def apex do
    Application.get_env(:mjolnir, :sites_apex, "sites.worldtree.network")
  end

  @spec lease_days() :: pos_integer()
  def lease_days, do: @lease_days

  @spec quarantine_days() :: pos_integer()
  def quarantine_days, do: @quarantine_days

  @doc "Lowercase base32 prefix of a base58 fingerprint, or `:error`."
  @spec prefix(String.t()) :: {:ok, String.t()} | :error
  def prefix(fp) when is_binary(fp) do
    case Base58.decode(fp) do
      {:ok, bytes} -> {:ok, bytes |> base32() |> String.slice(0, @fp_chars)}
      :error -> :error
    end
  end

  @doc "Automatic hostname for a site. Assumes `fp` decodes."
  @spec automatic_host(String.t(), String.t()) :: String.t()
  def automatic_host(site, fp) do
    {:ok, pre} = prefix(fp)
    "#{site}-#{pre}.#{apex()}"
  end

  @doc """
  Resolve a Host to `{fp, site}`, `:gone` during quarantine, or `:not_found`.
  """
  @spec resolve(String.t()) :: {:ok, {String.t(), String.t()}} | :gone | :not_found
  def resolve(host) when is_binary(host) do
    host = host |> String.downcase() |> String.trim()

    case label_of(host) do
      {:ok, label} -> resolve_label(label, host)
      :other -> plain_alias(host)
    end
  end

  @doc """
  Refuse a sites-apex label that is reserved, the wrong shape, or would hide
  an automatic URL. Names outside the apex are unchanged.
  """
  @spec check_claim(String.t()) :: :ok | {:error, atom()}
  def check_claim(fqdn) when is_binary(fqdn) do
    case label_of(String.downcase(fqdn)) do
      :other ->
        :ok

      {:ok, label} ->
        cond do
          not vanity_shape?(label) -> {:error, :bad_sites_name}
          MapSet.member?(@reserved, label) -> {:error, :reserved_name}
          fingerprint_form(label) != :not_automatic -> {:error, :shadows_fingerprint_url}
          true -> :ok
        end
    end
  end

  @doc """
  True when a different key may take a sites-apex name because the lease and
  the quarantine are both over. Other apexes stay claimed.
  """
  @spec reclaimable?(String.t(), String.t(), String.t()) :: boolean()
  def reclaimable?(fqdn, fp, site) do
    case label_of(String.downcase(fqdn)) do
      :other ->
        false

      {:ok, _} ->
        case alias_created_at(fp, site, fqdn) do
          %DateTime{} = at -> phase(at, DateTime.utc_now()) == :free
          _ -> true
        end
    end
  end

  @doc "`:live`, `:quarantine`, or `:free` for a lease dated at `created_at`."
  @spec phase(DateTime.t(), DateTime.t()) :: :live | :quarantine | :free
  def phase(%DateTime{} = created_at, %DateTime{} = now) do
    lease_end = DateTime.add(created_at, @lease_days, :day)
    free_at = DateTime.add(lease_end, @quarantine_days, :day)

    cond do
      DateTime.compare(now, lease_end) == :lt -> :live
      DateTime.compare(now, free_at) == :lt -> :quarantine
      true -> :free
    end
  end

  ## Internals

  defp resolve_label(label, host) do
    case fingerprint_form(label) do
      {:ok, pair} -> {:ok, pair}
      :ambiguous -> :not_found
      :not_automatic -> leased_alias(host)
    end
  end

  defp fingerprint_form(label) do
    case Regex.run(~r/^(.+)-([a-z2-7]{#{@fp_chars}})$/, label) do
      [_, site, pre] ->
        case Enum.filter(fingerprints(), fn fp -> prefix(fp) == {:ok, pre} end) do
          [fp] -> {:ok, {fp, site}}
          [] -> :not_automatic
          _ -> :ambiguous
        end

      _ ->
        :not_automatic
    end
  end

  defp leased_alias(host) do
    case SecretStore.lookup_alias(host) do
      {:ok, {fp, site}} ->
        case alias_created_at(fp, site, host) do
          %DateTime{} = at ->
            case phase(at, DateTime.utc_now()) do
              :live -> {:ok, {fp, site}}
              :quarantine -> :gone
              :free -> :not_found
            end

          _ ->
            {:ok, {fp, site}}
        end

      :not_found ->
        :not_found
    end
  end

  defp plain_alias(host) do
    case SecretStore.lookup_alias(host) do
      {:ok, pair} -> {:ok, pair}
      :not_found -> :not_found
    end
  end

  defp alias_created_at(fp, site, fqdn) do
    key = "sites/#{site}/aliases/#{String.downcase(fqdn)}"

    case SecretStore.get(fp, key) do
      {:ok, bytes} ->
        case AliasRecord.parse(bytes) do
          {:ok, %{created_at: at}} -> at
          _ -> nil
        end

      _ ->
        nil
    end
  end

  defp fingerprints do
    root = Application.get_env(:mjolnir, :secret_store_root, "priv/secret_store")

    case File.ls(root) do
      {:ok, names} ->
        Enum.filter(names, fn name ->
          name != "_index" and match?({:ok, _}, Base58.decode(name))
        end)

      _ ->
        []
    end
  end

  defp label_of(host) do
    suffix = "." <> apex()

    cond do
      host == apex() ->
        :other

      String.ends_with?(host, suffix) ->
        label = String.replace_suffix(host, suffix, "")
        if label != "" and not String.contains?(label, "."), do: {:ok, label}, else: :other

      true ->
        :other
    end
  end

  defp vanity_shape?(label) do
    byte_size(label) in 4..32 and
      not String.starts_with?(label, "xn--") and
      String.match?(label, ~r/^[a-z0-9]([a-z0-9-]*[a-z0-9])$/) and
      not String.contains?(label, "--")
  end

  defp base32(bytes) do
    bits = for <<bit::1 <- bytes>>, do: bit
    # Zero-pad so the last group is 5 bits.
    pad = rem(5 - rem(length(bits), 5), 5)
    bits = bits ++ List.duplicate(0, pad)

    bits
    |> Enum.chunk_every(5)
    |> Enum.map(fn group ->
      n = Enum.reduce(group, 0, fn b, acc -> acc * 2 + b end)
      Enum.at(@base32, n)
    end)
    |> to_string()
  end
end
