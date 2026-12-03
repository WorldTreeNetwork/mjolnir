defmodule Mix.Tasks.Mjolnir.Sites.Reindex do
  @shortdoc "Rebuild the Postgres sites indexes from on-disk state"

  @moduledoc """
  Scan SecretStore HEAD records and the manifest store, and upsert
  `sites.head_index` and `sites.manifest_index`.

  Safe to re-run. Requires `:pg_enabled`. Unparseable files are counted
  under `skipped` and do not stop the scan.

      mix mjolnir.sites.reindex
  """

  use Mix.Task

  alias Mjolnir.Sites.IndexBackfill

  @impl Mix.Task
  def run(_argv) do
    Mix.Task.run("app.start")

    case IndexBackfill.run() do
      {:ok, counts} ->
        Mix.shell().info("sites reindex #{inspect(counts)}")

      {:error, :pg_disabled} ->
        Mix.raise("sites reindex needs Postgres (:pg_enabled / MJOLNIR_PG_ENABLED)")
    end
  end
end
