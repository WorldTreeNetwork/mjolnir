defmodule Mjolnir.Sites.IndexBackfillTest do
  use ExUnit.Case, async: false

  alias Mjolnir.Sites.{HeadRecord, IndexBackfill, Manifest}

  setup do
    base = Path.join(System.tmp_dir!(), "mj-reindex-#{:erlang.unique_integer([:positive])}")
    secret = Path.join(base, "secret")
    sites = Path.join(base, "sites")
    File.mkdir_p!(secret)
    File.mkdir_p!(Path.join(sites, "manifests"))

    prev_secret = Application.get_env(:mjolnir, :secret_store_root)
    prev_sites = Application.get_env(:mjolnir, :sites_root)
    prev_pg = Application.get_env(:mjolnir, :pg_enabled)
    Application.put_env(:mjolnir, :secret_store_root, secret)
    Application.put_env(:mjolnir, :sites_root, sites)
    Application.put_env(:mjolnir, :pg_enabled, false)

    on_exit(fn ->
      if prev_secret, do: Application.put_env(:mjolnir, :secret_store_root, prev_secret)
      if prev_sites, do: Application.put_env(:mjolnir, :sites_root, prev_sites)
      Application.put_env(:mjolnir, :pg_enabled, prev_pg)
      File.rm_rf!(base)
    end)

    %{secret: secret, sites: sites}
  end

  test "collect reads HEAD and manifest files, and a second pass is identical", %{
    secret: secret,
    sites: sites
  } do
    head = %HeadRecord{
      version: 1,
      identikey_fp: "fpAlpha",
      site_name: "blog",
      snapshot_hash: "snap1",
      sequence: 3,
      created_at: ~U[2026-05-13 12:00:00Z],
      signature: <<1>>
    }

    dir = Path.join([secret, "fpAlpha", "sites", "blog"])
    File.mkdir_p!(dir)
    File.write!(Path.join(dir, "HEAD"), HeadRecord.serialize(head))
    File.write!(Path.join(dir, "junk"), "nope")
    File.mkdir_p!(Path.join(secret, "_index"))

    manifest = %Manifest{
      version: 1,
      identikey_fp: "fpAlpha",
      site_name: "blog",
      mode: :public,
      created_at: ~U[2026-05-13 12:00:00Z],
      sym_seed: :crypto.strong_rand_bytes(32),
      entries: [],
      signatures: nil
    }

    bytes = Manifest.serialize(manifest)
    hash = Manifest.snapshot_hash(bytes)
    File.write!(Path.join([sites, "manifests", hash]), bytes)
    File.write!(Path.join([sites, "manifests", hash <> ".ots"]), <<0>>)
    File.write!(Path.join([sites, "manifests", "not-json"]), "{")

    first = IndexBackfill.collect(secret, sites)
    second = IndexBackfill.collect(secret, sites)

    assert [%{site_name: "blog", sequence: 3}] = first.heads
    assert [{^hash, %{site_name: "blog"}}] = first.manifests
    assert first.skipped == 1
    assert first == second
    assert {:error, :pg_disabled} = IndexBackfill.apply_collected(first)
  end
end
