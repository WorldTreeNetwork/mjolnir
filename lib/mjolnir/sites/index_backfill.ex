defmodule Mjolnir.Sites.IndexBackfill do
  @moduledoc """
  Rebuild `sites.head_index` and `sites.manifest_index` from the on-disk
  SecretStore and manifest store.

  The filesystem stays the source of truth. Each row is written through the
  same upsert the publish path uses, so a second run refreshes the same keys
  and cannot regress a newer HEAD sequence. Unreadable or unparseable files
  are counted and left alone.
  """

  require Logger

  alias Mjolnir.SecretStore
  alias Mjolnir.Sites.{HeadIndex, HeadRecord, Manifest, ManifestIndex, Store}

  @spec run() :: {:ok, map()} | {:error, :pg_disabled}
  def run do
    apply_collected(collect(SecretStore.root(), Store.root()))
  end

  @doc false
  @spec collect(String.t(), String.t()) :: map()
  def collect(secret_root, sites_root) do
    %{
      heads: collect_heads(secret_root),
      manifests: collect_manifests(sites_root),
      skipped: skipped_heads(secret_root) + skipped_manifests(sites_root)
    }
  end

  @doc false
  def apply_collected(%{heads: heads, manifests: manifests, skipped: skipped}) do
    if Application.get_env(:mjolnir, :pg_enabled, false) do
      {:ok,
       %{
         heads: write(heads, &HeadIndex.upsert/1),
         manifests:
           write(manifests, fn {hash, manifest} -> ManifestIndex.upsert(hash, manifest) end),
         skipped: skipped
       }}
    else
      {:error, :pg_disabled}
    end
  end

  defp write(rows, fun) do
    Enum.reduce(rows, %{upserted: 0, failed: 0}, fn row, acc ->
      case fun.(row) do
        :ok ->
          %{acc | upserted: acc.upserted + 1}

        {:error, reason} ->
          Logger.warning("sites index backfill skipped a row: #{inspect(reason)}")
          %{acc | failed: acc.failed + 1}
      end
    end)
  end

  defp collect_heads(secret_root) do
    for fp <- fingerprint_dirs(secret_root),
        key <- safe_list(fp),
        match?("sites/" <> _, key),
        String.ends_with?(key, "/HEAD"),
        length(String.split(key, "/")) == 3,
        {:ok, bytes} <- [SecretStore.get(fp, key)],
        {:ok, %HeadRecord{} = record} <- [HeadRecord.parse(bytes)],
        do: record
  end

  defp skipped_heads(secret_root) do
    present =
      for fp <- fingerprint_dirs(secret_root),
          key <- safe_list(fp),
          String.ends_with?(key, "/HEAD"),
          do: key

    length(present) - length(collect_heads(secret_root))
  end

  defp safe_list(fp) do
    try do
      SecretStore.list(fp, "sites")
    catch
      _, _ -> []
    end
  end

  defp collect_manifests(sites_root) do
    dir = Path.join(sites_root, "manifests")

    case File.ls(dir) do
      {:ok, names} ->
        for name <- names,
            manifest_file?(name),
            path = Path.join(dir, name),
            {:ok, bytes} <- [File.read(path)],
            {:ok, manifest} <- [Manifest.parse(bytes)],
            do: {name, manifest}

      _ ->
        []
    end
  end

  defp skipped_manifests(sites_root) do
    dir = Path.join(sites_root, "manifests")

    case File.ls(dir) do
      {:ok, names} ->
        candidates = Enum.count(names, &manifest_file?/1)
        candidates - length(collect_manifests(sites_root))

      _ ->
        0
    end
  end

  defp manifest_file?(name) do
    name != "" and not String.starts_with?(name, ".") and not String.ends_with?(name, ".ots")
  end

  defp fingerprint_dirs(secret_root) do
    case File.ls(secret_root) do
      {:ok, names} ->
        names
        |> Enum.reject(&(String.starts_with?(&1, "_") or String.starts_with?(&1, ".")))
        |> Enum.filter(&File.dir?(Path.join(secret_root, &1)))
        |> Enum.sort()

      _ ->
        []
    end
  end
end
