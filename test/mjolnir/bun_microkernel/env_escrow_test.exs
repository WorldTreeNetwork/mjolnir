defmodule Mjolnir.BunMicrokernel.EnvEscrowTest do
  use ExUnit.Case, async: false

  alias Mjolnir.BunMicrokernel.EnvEscrow

  @owner "7Yj3qZ1oPqQkXc9mZ8WbF2tX5nLrA4sD6eG8hJ1kM2N"

  setup do
    tmp = Path.join(System.tmp_dir!(), "mj-escrow-#{System.unique_integer([:positive])}")
    secrets = Path.join(tmp, "secrets")
    old_dir = Application.get_env(:mjolnir, :bun_env_escrow_dir)
    old_secrets = Application.get_env(:mjolnir, :deploy_secrets_dir)
    Application.put_env(:mjolnir, :bun_env_escrow_dir, Path.join(tmp, "escrow"))
    Application.put_env(:mjolnir, :deploy_secrets_dir, secrets)

    on_exit(fn ->
      restore(:bun_env_escrow_dir, old_dir)
      restore(:deploy_secrets_dir, old_secrets)
      File.rm_rf(tmp)
    end)

    {:ok, tmp: tmp, secrets: secrets}
  end

  defp restore(key, nil), do: Application.delete_env(:mjolnir, key)
  defp restore(key, v), do: Application.put_env(:mjolnir, key, v)

  defp mode(path), do: Bitwise.band(File.stat!(path).mode, 0o777)

  defp no_owner_check, do: [app_owner: fn _ -> :not_found end]

  test "records are 0600 in 0700 directories and hold no value in their name" do
    {:ok, src} = EnvEscrow.store_source({:static, @owner, %{"K" => "secret-v"}})
    path = EnvEscrow.record_path(@owner, src["source"])
    assert mode(path) == 0o600
    assert mode(Path.dirname(path)) == 0o700
    assert mode(EnvEscrow.dir()) == 0o700
    refute inspect(src) =~ "secret-v"
    assert src == %{"type" => "static", "owner" => @owner, "source" => src["source"]}
  end

  test "static: the stored map alone; empty is a real record" do
    {:ok, src} = EnvEscrow.store_source({:static, @owner, %{}})
    assert {:ok, %{}} = EnvEscrow.resolve(src)
    {:ok, ref} = EnvEscrow.write_snapshot(@owner, %{})
    assert {:ok, %{}} = EnvEscrow.read_record(@owner, ref)
  end

  test "deploy: target env keys override the app's current secrets", ctx do
    File.mkdir_p!(ctx.secrets)
    File.write!(Path.join(ctx.secrets, "my-app.json"), ~s({"A":"from-secrets","B":"keep"}))
    {:ok, src} = EnvEscrow.store_source({:deploy, @owner, "my-app", %{"A" => "target"}})
    assert {:ok, %{"A" => "target", "B" => "keep"}} = EnvEscrow.resolve(src, no_owner_check())

    # A new boot sees rotated secrets.
    File.write!(Path.join(ctx.secrets, "my-app.json"), ~s({"B":"rotated"}))
    assert {:ok, %{"A" => "target", "B" => "rotated"}} = EnvEscrow.resolve(src, no_owner_check())
  end

  test "deploy: no secrets file is an empty map; a corrupt one fails closed", ctx do
    {:ok, src} = EnvEscrow.store_source({:deploy, @owner, "none", %{}})
    assert {:ok, %{}} = EnvEscrow.resolve(src, no_owner_check())

    File.mkdir_p!(ctx.secrets)
    File.write!(Path.join(ctx.secrets, "none.json"), "{not json")
    assert {:error, :deploy_secrets_invalid} = EnvEscrow.resolve(src, no_owner_check())
  end

  test "deploy: an app registered to another owner is refused" do
    {:ok, src} = EnvEscrow.store_source({:deploy, @owner, "app", %{}})

    assert {:error, :escrow_wrong_owner} =
             EnvEscrow.resolve(src, app_owner: fn "app" -> {:ok, "someone-else"} end)

    assert {:ok, _} = EnvEscrow.resolve(src, app_owner: fn "app" -> {:ok, @owner} end)
  end

  test "snapshots: a retry reads the recorded map even after the source rotates", ctx do
    File.mkdir_p!(ctx.secrets)
    File.write!(Path.join(ctx.secrets, "rot.json"), ~s({"S":"A"}))
    {:ok, src} = EnvEscrow.store_source({:deploy, @owner, "rot", %{}})
    {:ok, env} = EnvEscrow.resolve(src, no_owner_check())
    {:ok, ref} = EnvEscrow.write_snapshot(@owner, env)

    File.write!(Path.join(ctx.secrets, "rot.json"), ~s({"S":"B"}))
    assert {:ok, %{"S" => "A"}} = EnvEscrow.read_record(@owner, ref)
    assert {:ok, %{"S" => "B"}} = EnvEscrow.resolve(src, no_owner_check())
  end

  test "missing, unreadable, wrong-owner and malformed records fail closed" do
    {:ok, ref} = EnvEscrow.write_snapshot(@owner, %{"K" => "v"})

    assert {:error, :escrow_missing} =
             EnvEscrow.read_record(@owner, "snap-" <> String.duplicate("0", 32))

    # Another owner asking for this owner's id finds nothing in its own dir.
    assert {:error, :escrow_missing} = EnvEscrow.read_record("other-owner", ref)

    # A record moved into another owner's directory still names its owner.
    other = EnvEscrow.record_path("other-owner", ref)
    File.mkdir_p!(Path.dirname(other))
    File.cp!(EnvEscrow.record_path(@owner, ref), other)
    assert {:error, :escrow_wrong_owner} = EnvEscrow.read_record("other-owner", ref)

    File.write!(EnvEscrow.record_path(@owner, ref), "garbage")
    assert {:error, :escrow_malformed} = EnvEscrow.read_record(@owner, ref)

    assert {:error, :escrow_bad_reference} = EnvEscrow.read_record(@owner, "../x")
  end

  test "an unreadable record is an error, not an empty map" do
    {uid, 0} = System.cmd("id", ["-u"])

    if String.trim(uid) == "0" do
      :ok
    else
      {:ok, ref} = EnvEscrow.write_snapshot(@owner, %{})
      File.chmod!(EnvEscrow.record_path(@owner, ref), 0o000)

      assert {:error, {:escrow_unreadable, :eacces}} = EnvEscrow.read_record(@owner, ref)
    end
  end

  test "invalid maps are refused before anything is stored" do
    assert {:error, {:reserved_key, "PATH"}} =
             EnvEscrow.store_source({:static, @owner, %{"PATH" => "/x"}})

    assert {:error, :invalid_env_source} = EnvEscrow.store_source({:other, @owner, %{}})
  end

  test "owners are separated; odd owner strings are hashed into a safe name" do
    assert EnvEscrow.owner_dir(nil) == "_host"
    assert EnvEscrow.owner_dir(@owner) == @owner
    assert "x-" <> _ = EnvEscrow.owner_dir("../../etc")
    assert "x-" <> _ = EnvEscrow.owner_dir("_host")
  end

  test "delete removes a record; missing is fine" do
    {:ok, ref} = EnvEscrow.write_snapshot(@owner, %{})
    assert :ok = EnvEscrow.delete(@owner, ref)
    assert {:error, :escrow_missing} = EnvEscrow.read_record(@owner, ref)
    assert :ok = EnvEscrow.delete(@owner, ref)
  end
end
