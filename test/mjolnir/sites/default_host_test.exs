defmodule Mjolnir.Sites.DefaultHostTest do
  use ExUnit.Case, async: false

  alias Mjolnir.Sites.DefaultHost

  test "prefix is 8 lowercase base32 characters" do
    fp = Mjolnir.Base58.encode(:crypto.strong_rand_bytes(32))
    assert {:ok, pre} = DefaultHost.prefix(fp)
    assert byte_size(pre) == 8
    assert String.match?(pre, ~r/^[a-z2-7]{8}$/)
  end

  test "automatic host is one label under the sites apex" do
    fp = Mjolnir.Base58.encode(:crypto.strong_rand_bytes(32))
    host = DefaultHost.automatic_host("my-blog", fp)
    assert host == "my-blog-#{elem(DefaultHost.prefix(fp), 1)}.sites.worldtree.network"
    assert {:ok, {^fp, "my-blog"}} = with_fps([fp], fn -> DefaultHost.resolve(host) end)
  end

  test "two fingerprints sharing a prefix do not resolve" do
    a = <<0::40, 1::216>>
    b = <<0::40, 2::216>>
    fa = Mjolnir.Base58.encode(a)
    fb = Mjolnir.Base58.encode(b)
    assert DefaultHost.prefix(fa) == DefaultHost.prefix(fb)
    host = DefaultHost.automatic_host("blog", fa)

    assert :not_found = with_fps([fa, fb], fn -> DefaultHost.resolve(host) end)
  end

  test "reserved and short vanity names are refused" do
    assert {:error, :reserved_name} = DefaultHost.check_claim("admin.sites.worldtree.network")
    assert {:error, :bad_sites_name} = DefaultHost.check_claim("ab.sites.worldtree.network")
    assert :ok = DefaultHost.check_claim("blog.example.com")
    assert :ok = DefaultHost.check_claim("garden.sites.worldtree.network")
  end

  test "a lease is live, then dark, then free" do
    at = ~U[2020-01-01 00:00:00Z]
    assert DefaultHost.phase(at, ~U[2020-06-01 00:00:00Z]) == :live
    assert DefaultHost.phase(at, ~U[2021-01-01 00:00:00Z]) == :quarantine
    assert DefaultHost.phase(at, ~U[2021-04-02 00:00:00Z]) == :free
  end

  defp with_fps(fps, fun) do
    root =
      Path.join(
        System.tmp_dir!(),
        "mjolnir-default-host-#{System.unique_integer([:positive])}"
      )

    Enum.each(fps, &File.mkdir_p!(Path.join(root, &1)))
    previous = Application.get_env(:mjolnir, :secret_store_root)
    Application.put_env(:mjolnir, :secret_store_root, root)

    try do
      fun.()
    after
      if previous, do: Application.put_env(:mjolnir, :secret_store_root, previous)
      File.rm_rf!(root)
    end
  end
end
