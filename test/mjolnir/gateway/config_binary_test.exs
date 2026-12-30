defmodule Mjolnir.Gateway.ConfigBinaryTest do
  use ExUnit.Case, async: false

  alias Mjolnir.Gateway.Hosts

  @moduletag :gateway_binary

  defp bin, do: Mjolnir.Test.GatewayBinary.bin()

  setup do
    dir = Path.join(System.tmp_dir!(), "mj-gw-bin-#{System.unique_integer([:positive])}")
    File.mkdir_p!(Path.join(dir, "gateway.d"))
    on_exit(fn -> File.rm_rf(dir) end)
    {:ok, dir: dir}
  end

  # The words are the gateway's own, so nothing here says what a class should be
  # but the table beside each name.
  test "for_host gives the word that config classify prints [TC6]", %{dir: dir} do
    base = Path.join(dir, "gateway.toml")
    node = String.duplicate("y", 52)

    File.write!(base, """
    listen = "127.0.0.1:8080"

    [[domain]]
    suffix = "example.com"

    [[domain]]
    suffix = "team.example.com"
    fallthrough = "parked"

    [[domain]]
    suffix = "none.dev"
    fallthrough = "none"

    [[alias]]
    apex = "none.dev"
    subdomain = "node"
    node = "#{node}"

    [[route]]
    apex = "none.dev"
    subdomain = "app"
    backend = "10.0.0.2:3000"

    [[route]]
    apex = "none.dev"
    subdomain = "page"
    backend = "unix:/run/page.sock"
    require_tls = true
    """)

    File.write!(Path.join(dir, "gateway.d/apps.toml"), """
    [[route]]
    apex = "example.com"
    subdomain = "shop.team"
    backend = "10.0.0.3:3000"
    """)

    saved =
      for key <- [:gateway_routes_enabled, :gateway_bin],
          do: {key, Application.fetch_env(:mjolnir, key)}

    on_exit(fn ->
      for {key, was} <- saved do
        case was do
          {:ok, value} -> Application.put_env(:mjolnir, key, value)
          :error -> Application.delete_env(:mjolnir, key)
        end
      end
    end)

    Application.put_env(:mjolnir, :gateway_routes_enabled, true)
    Application.put_env(:mjolnir, :gateway_bin, bin())
    Process.put(:mjolnir_gateway_toml_path, base)

    word = fn host ->
      {out, 0} =
        System.cmd(bin(), ["config", "classify", host, "--config", base],
          env: [
            {"GATEWAY_CONFIG", base},
            {"GATEWAY_CONFIG_D", Path.join(dir, "gateway.d")},
            {"RUST_LOG", "off"}
          ]
        )

      String.trim(out)
    end

    for {host, class} <- [
          {"app.none.dev", :local},
          {"node.none.dev", :iroh},
          {"anything.example.com", :iroh},
          {"other.team.example.com", :parked},
          {"other.none.dev", :reject},
          {"elsewhere.org", :reject},
          # Declared under the outer apex, while the nested one has the name.
          {"shop.team.example.com", :local},
          {"page.none.dev", :local}
        ] do
      assert {host, Mjolnir.Gateway.Classify.for_host(host)} == {host, {:ok, class}}
      assert word.(host) == Atom.to_string(class)
    end

    # A file that is not there is an answer; one that cannot be read is none.
    File.rm!(base)
    assert Mjolnir.Gateway.Classify.for_host("app.none.dev") == {:ok, :reject}
    assert word.("app.none.dev") == "reject"
    File.write!(base, "[[route")

    assert Mjolnir.Gateway.Classify.for_host("app.none.dev") ==
             {:error, :gateway_config_unreadable}
  end

  test "the real binary reports apexes, a unix collision, a missing file, and classify", %{
    dir: dir
  } do
    base = Path.join(dir, "gateway.toml")

    File.write!(base, """
    listen = "127.0.0.1:8080"

    [[domain]]
    suffix = "example.com"
    fallthrough = "parked"

    [[route]]
    apex = "example.com"
    subdomain = "app"
    backend = "10.1.2.3:3000"
    """)

    opts = [routes_enabled: true, bin: bin(), config: base]

    assert {:ok, %{"digest" => digest, "apexes" => apexes}} =
             Mjolnir.Gateway.Config.check(opts)

    assert digest =~ ~r/^[0-9a-f]{64}$/
    assert Enum.any?(apexes, &(&1["suffix"] == "example.com"))
    assert {:ok, :local} = Mjolnir.Gateway.Config.classify_host("app.example.com", opts)

    unix = Path.join(dir, "unix.toml")

    File.write!(unix, """
    listen = "127.0.0.1:8080"

    [[domain]]
    suffix = "example.com"
    fallthrough = "parked"

    [[route]]
    apex = "example.com"
    subdomain = "app"
    backend = "unix:/tmp/mj-gw-sock"
    require_tls = true
    """)

    File.mkdir_p!(Path.join(Path.dirname(unix), "gateway.d"))
    candidate = Path.join(dir, "apps.toml.candidate")

    File.write!(candidate, """
    [[route]]
    apex = "example.com"
    subdomain = "app"
    backend = "10.1.2.3:3000"
    """)

    assert {:error, :gateway_config_unreadable} =
             Mjolnir.Gateway.Config.check(
               routes_enabled: true,
               bin: bin(),
               config: unix,
               replace: {"apps.toml", candidate}
             )

    assert {:error, :gateway_config_unreadable} =
             Mjolnir.Gateway.Config.check(
               routes_enabled: true,
               bin: bin(),
               config: Path.join(dir, "missing.toml")
             )

    assert {:ok, :reject} =
             Mjolnir.Gateway.Config.classify_host("app.example.com",
               routes_enabled: true,
               bin: bin(),
               config: Path.join(dir, "missing.toml")
             )
  end

  test "a losing declaration for the same name is not an unambiguous backend", %{dir: dir} do
    base = Path.join(dir, "gateway.toml")

    File.write!(base, """
    listen = "127.0.0.1:8080"

    [[domain]]
    suffix = "example.com"
    fallthrough = "parked"

    [[route]]
    apex = "example.com"
    subdomain = "app"
    backend = "10.9.9.9:3000"
    """)

    early = Path.join(dir, "gateway.d/00-early.toml")

    File.write!(early, """
    [[route]]
    apex = "example.com"
    subdomain = "other"
    backend = "10.8.8.8:3000"
    """)

    candidate = Path.join(dir, "apps.toml.candidate")

    File.write!(candidate, """
    [[route]]
    apex = "example.com"
    subdomain = "app"
    backend = "10.0.0.2:3000"

    [[route]]
    apex = "example.com"
    subdomain = "other"
    backend = "10.0.0.3:3000"
    """)

    assert {:ok, body} =
             Mjolnir.Gateway.Config.check(
               routes_enabled: true,
               bin: bin(),
               config: base,
               replace: {"apps.toml", candidate}
             )

    refute Hosts.served_alone?(Hosts.from_check(body), {"app.example.com", "10.0.0.2", 3000})

    assert Hosts.rival_source(Hosts.from_check(body), {"app.example.com", "10.0.0.2", 3000}) ==
             "gateway.toml"

    refute Hosts.served_alone?(Hosts.from_check(body), {"other.example.com", "10.0.0.3", 3000})

    assert Hosts.rival_source(Hosts.from_check(body), {"other.example.com", "10.0.0.3", 3000}) ==
             "gateway.d/00-early.toml"

    File.write!(base, """
    listen = "127.0.0.1:8080"

    [[domain]]
    suffix = "example.com"
    fallthrough = "parked"
    """)

    File.rm!(early)

    File.write!(candidate, """
    [[route]]
    apex = "example.com"
    subdomain = "app"
    backend = "10.0.0.2:3000"

    [[route]]
    apex = "example.com"
    subdomain = "app"
    backend = "10.0.0.2:3000"
    """)

    assert {:ok, alone} =
             Mjolnir.Gateway.Config.check(
               routes_enabled: true,
               bin: bin(),
               config: base,
               replace: {"apps.toml", candidate}
             )

    assert Hosts.served_alone?(Hosts.from_check(alone), {"app.example.com", "10.0.0.2", 3000})
  end

  test "a new apex is visible to a bind only after the fixture gains it", %{dir: dir} do
    base = Path.join(dir, "gateway.toml")

    File.write!(base, """
    listen = "127.0.0.1:8080"

    [[domain]]
    suffix = "example.com"
    fallthrough = "parked"
    """)

    opts = [routes_enabled: true, bin: bin(), config: base]
    assert {:ok, suffixes} = Mjolnir.Gateway.Config.apex_suffixes(opts)
    refute "fresh.dev" in suffixes

    File.write!(
      base,
      File.read!(base) <>
        """
        [[domain]]
        suffix = "fresh.dev"
        fallthrough = "parked"
        """
    )

    assert {:ok, suffixes} = Mjolnir.Gateway.Config.apex_suffixes(opts)
    assert "fresh.dev" in suffixes
    assert "example.com" in suffixes
  end

  test "a drop-in route reserves the host and a free name does not", %{dir: dir} do
    base = Path.join(dir, "gateway.toml")

    File.write!(base, """
    listen = "127.0.0.1:8080"

    [[domain]]
    suffix = "example.com"
    fallthrough = "parked"
    """)

    File.write!(Path.join(dir, "gateway.d/taken.toml"), """
    [[route]]
    apex = "example.com"
    subdomain = "taken"
    backend = "10.0.0.9:3000"
    """)

    opts = [routes_enabled: true, bin: bin(), config: base]
    assert {:ok, reserved} = Mjolnir.Gateway.Config.reserved_hosts(opts)
    assert MapSet.member?(reserved, "taken.example.com")

    assert {:error, :host_reserved} =
             Mjolnir.Gateway.Admission.for_deploy("app", "taken.example.com",
               registry_get: fn _ -> {:error, :not_found} end,
               reserved_hosts: fn -> {:ok, reserved} end
             )

    assert :ok =
             Mjolnir.Gateway.Admission.for_deploy("app", "free.example.com",
               registry_get: fn _ -> {:error, :not_found} end,
               reserved_hosts: fn -> {:ok, reserved} end
             )
  end

  test "a malformed drop-in fails a strict check and still allows a site install", %{dir: dir} do
    base = Path.join(dir, "gateway.toml")

    File.write!(base, """
    listen = "127.0.0.1:8080"

    [[domain]]
    suffix = "example.com"
    fallthrough = "parked"
    """)

    File.write!(Path.join(dir, "gateway.d/broken.toml"), "[[route]\n")
    opts = [routes_enabled: true, bin: bin(), config: base]
    assert {:error, :gateway_config_unreadable} = Mjolnir.Gateway.Config.check(opts)

    assert {:ok, :installed} =
             Mjolnir.Gateway.Certs.ensure("blog.example.com",
               routes_enabled: true,
               bin: bin(),
               gateway_toml_path: base,
               config: base,
               domain: false,
               cert: "-----BEGIN CERTIFICATE-----\nFAKE\n-----END CERTIFICATE-----\n",
               key: "-----BEGIN PRIVATE KEY-----\nFAKE\n-----END PRIVATE KEY-----\n",
               certs_dir: Path.join(dir, "certs"),
               validate_pair: fn _, _ -> :ok end,
               cert_covers: fn _, _ -> :ok end,
               reload: fn -> :ok end,
               chown: fn _, _, _ -> :ok end
             )

    assert File.read!(base) =~ "blog.example.com"
    refute File.read!(base) =~ "[[domain]]\nsuffix = \"blog.example.com\""
  end

  # `add-one-certificate-store`, TC61. The routes are disabled in this suite, and
  # the binary is asked nevertheless.
  test "an automatic owner is removed only when the gateway takes the file", %{dir: dir} do
    refute Mjolnir.Gateway.Config.routes_enabled?()
    toml = Path.join(dir, "gateway.toml")

    good = """
    listen = "127.0.0.1:8080"
    [acme]
    enabled = true
    email = "ops@example.com"
    domains = ["example.com", "p.example.com"]
    [[domain]]
    suffix = "example.com" # one
    fallthrough = "parked"
    """

    bad = good <> "[[domain]]\nsuffix = \"*.example.org\"\n"

    for {content, result} <- [
          {good, {:ok, :removed}},
          {bad, {:error, :gateway_config_unreadable}}
        ],
        owner <- [:pin, {:apex, "example.com"}] do
      File.write!(toml, content)
      test = self()

      assert Mjolnir.Gateway.Certs.remove_automatic_owner("p.example.com", owner,
               gateway_toml_path: toml,
               bin: bin(),
               reload: fn -> send(test, :reloaded) end
             ) == result

      if content == good do
        assert_received :reloaded
        refute File.read!(toml) == content
      else
        refute_received :reloaded
        assert File.read!(toml) == content
      end

      assert Enum.sort(File.ls!(dir)) == ["gateway.d", "gateway.toml"]
    end
  end
end
