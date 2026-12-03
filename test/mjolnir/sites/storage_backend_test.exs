defmodule Mjolnir.Sites.StorageBackendTest do
  use ExUnit.Case, async: true

  alias Mjolnir.Sites.{Crypto, Storage, Store}
  alias Mjolnir.Sites.Storage.Local

  test "a storage URL selects the blob door backend" do
    assert Storage.config_from_env(nil) == []
    assert Storage.config_from_env("  ") == []

    assert Storage.config_from_env("http://10.200.0.1:7222") == [
             sites_storage_backend: Mjolnir.Sites.Storage.Recrypt,
             recrypt_storage_url: "http://10.200.0.1:7222"
           ]
  end

  test "the local put path reads the outboard back and a tampered chunk does not serve" do
    tmp = Path.join(System.tmp_dir!(), "mj-local-obao-#{System.unique_integer([:positive])}")
    File.mkdir_p!(tmp)
    prev = Application.get_env(:mjolnir, :sites_root)
    Application.put_env(:mjolnir, :sites_root, tmp)

    on_exit(fn ->
      if prev,
        do: Application.put_env(:mjolnir, :sites_root, prev),
        else: Application.delete_env(:mjolnir, :sites_root)

      File.rm_rf!(tmp)
    end)

    ct = "ciphertext-bytes"
    ob = "outboard-bytes"
    hash = Crypto.blake3_hash_base58(ct)
    assert :ok = Local.put_chunk(hash, ct, ob)
    assert File.read!(Store.outboard_path(hash)) == ob

    File.write!(Store.chunk_path(hash), "tampered")
    assert {:error, {:bao_mismatch, _}} = Local.get_chunk(hash)
  end
end
