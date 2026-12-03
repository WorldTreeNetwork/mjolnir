defmodule Mjolnir.Sites.IndexBackfillPostgresTest do
  use ExUnit.Case, async: false
  @moduletag :postgres

  alias Mjolnir.Sites.{HeadIndex, HeadRecord, IndexBackfill, Manifest, ManifestIndex}

  setup do
    base = Path.join(System.tmp_dir!(), "mj-reindex-pg-#{:erlang.unique_integer([:positive])}")
    secret = Path.join(base, "secret")
    sites = Path.join(base, "sites")
    File.mkdir_p!(Path.join(sites, "manifests"))

    keys = [
      :pg_enabled,
      :pg_managed,
      :pg_data_dir,
      :pg_socket_dir,
      :pg_log_dir,
      :pg_bin_dir,
      :pg_run_as,
      :pg_bootstrap_role,
      :pg_roles,
      :pg_ident_users,
      :pg_database,
      :secret_store_root,
      :sites_root
    ]

    prev = Map.new(keys, &{&1, Application.get_env(:mjolnir, &1)})

    Application.put_env(:mjolnir, :pg_enabled, true)
    Application.put_env(:mjolnir, :pg_managed, true)
    Application.put_env(:mjolnir, :pg_data_dir, Path.join(base, "data"))

    Application.put_env(
      :mjolnir,
      :pg_socket_dir,
      Path.join(base, "sock") |> tap(&File.mkdir_p!/1)
    )

    Application.put_env(:mjolnir, :pg_log_dir, Path.join(base, "log") |> tap(&File.mkdir_p!/1))
    Application.put_env(:mjolnir, :pg_bin_dir, "/opt/homebrew/bin")
    Application.put_env(:mjolnir, :pg_run_as, nil)
    Application.put_env(:mjolnir, :pg_bootstrap_role, "mjolnir_admin")
    Application.put_env(:mjolnir, :pg_roles, ["mjolnir_admin", "mjolnir_sites"])
    Application.put_env(:mjolnir, :pg_ident_users, [System.get_env("USER")])
    Application.put_env(:mjolnir, :pg_database, "mjolnir")
    Application.put_env(:mjolnir, :secret_store_root, secret)
    Application.put_env(:mjolnir, :sites_root, sites)

    start_supervised!(Mjolnir.Postgres.Supervisor)

    on_exit(fn ->
      Enum.each(prev, fn
        {k, nil} -> Application.delete_env(:mjolnir, k)
        {k, v} -> Application.put_env(:mjolnir, k, v)
      end)

      File.rm_rf!(base)
    end)

    %{secret: secret, sites: sites}
  end

  test "re-running the backfill keeps one row per key", %{secret: secret, sites: sites} do
    head = %HeadRecord{
      version: 1,
      identikey_fp: "fpPg",
      site_name: "blog",
      snapshot_hash: "snap-pg",
      sequence: 2,
      created_at: ~U[2026-05-13 12:00:00Z],
      signature: nil
    }

    dir = Path.join([secret, "fpPg", "sites", "blog"])
    File.mkdir_p!(dir)
    File.write!(Path.join(dir, "HEAD"), HeadRecord.serialize(head))

    manifest = %Manifest{
      version: 1,
      identikey_fp: "fpPg",
      site_name: "blog",
      mode: :public,
      created_at: ~U[2026-05-13 12:00:00.000000Z],
      sym_seed: :crypto.strong_rand_bytes(32),
      entries: [],
      signatures: nil
    }

    bytes = Manifest.serialize(manifest)
    hash = Manifest.snapshot_hash(bytes)
    File.write!(Path.join([sites, "manifests", hash]), bytes)

    assert {:ok, first} = IndexBackfill.run()
    assert {:ok, second} = IndexBackfill.run()
    assert first.heads.upserted == 1
    assert second.heads.upserted == 1
    assert first.manifests.upserted == 1
    assert {:ok, %{snapshot_hash: "snap-pg", sequence: 2}} = HeadIndex.get("fpPg", "blog")
    assert {:ok, %{snapshot_hash: ^hash}} = ManifestIndex.get(hash)
  end
end
