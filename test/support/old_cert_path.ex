defmodule Mjolnir.Test.OldCertPath do
  @moduledoc """
  The certificate and domain endpoints as they are called without a certificate
  store: each case with its status, its body, the calls that reached the effects,
  and what was written.

  `test/fixtures/certs/old_path.json` was recorded by running `run/0` in a tree of
  980bce60, the release before the certificate store. The module uses nothing
  that release lacks, so it can be recorded again there:

      File.write!(path, Jason.encode!(Mjolnir.Test.OldCertPath.run(), pretty: true))

  One field of it is the text of the host's `openssl`; see `block_issuer/1`.
  """

  import Plug.Conn
  import Plug.Test

  alias Mjolnir.API.{Certs, Router}
  alias Mjolnir.Auth.{JwksCache, JwksStrategy}
  alias Mjolnir.Deploy.Registry
  alias Mjolnir.Gateway.Certs, as: GatewayCerts

  @app "oldpath-app"
  @domain "shop.example.com"
  @alias_name "blog.example.com"
  @base ~s([[domain]]\nsuffix = "example.com"\nfallthrough = "parked"\n)
  @now ~U[2027-03-01 00:00:00Z]
  @fixture "test/fixtures/certs/old_path.json"
  @block "test/fixtures/certs/block.pem"

  @doc "The recorded answers, with the issuer of the listed block as this host prints it."
  def recorded do
    @fixture
    |> File.read!()
    |> Jason.decode!()
    |> update_in(["list", "body", "certs", Access.at!(0), "issuer"], &block_issuer/1)
  end

  @doc """
  The issuer of the block's certificate as the `openssl` of this host prints it,
  which is what the release answers on this host. OpenSSL 3.0 prints `C = US` where
  a later one prints `C=US`, as in the fixtures. But for those spaces it has to be
  `recorded`.
  """
  def block_issuer(recorded) do
    {"issuer=" <> text, 0} = System.cmd("openssl", ~w(x509 -in #{@block} -noout -issuer))
    text = String.trim(text)
    ^recorded = String.replace(text, " = ", "=")
    text
  end

  def request(method, path, body \\ nil) do
    conn(method, path, body && Jason.encode!(body))
    |> Map.put(:remote_ip, {127, 0, 0, 1})
    |> put_req_header("content-type", "application/json")
    |> Router.call(Router.init([]))
  end

  @doc "Every case, by name, in the form in which it is recorded."
  def run, do: Map.new(cases(), fn {name, fun} -> {name, isolated(fun)} end)

  def cases do
    issue = fn host -> fn dir -> http(dir, :post, "/api/certs/issue", %{fqdn: host}) end end

    %{
      "issue app" => issue.(@domain),
      "issue app, written otherwise" => issue.(" Shop.Example.com. "),
      "issue alias" => issue.(@alias_name),
      "issue without a name" => fn dir -> http(dir, :post, "/api/certs/issue", %{}) end,
      "issue wildcard" => issue.("*.example.com"),
      "issue unknown name" => issue.("nobody.example.com"),
      "issue alias, index unreadable" => fn dir ->
        File.write!(alias_path(@alias_name), "not json")
        issue.(@alias_name).(dir)
      end,
      "issue alias, routed elsewhere" => fn dir ->
        File.write!(toml(dir), ~s([[domain]]\nsuffix = "example.com"\n))
        classified({:ok, :iroh})
        issue.(@alias_name).(dir)
      end,
      "issue alias, configuration unreadable" => fn dir ->
        File.rm!(toml(dir))
        File.mkdir!(toml(dir))
        classified({:error, :gateway_config_unreadable})
        issue.(@alias_name).(dir)
      end,
      "issue app of somebody else" => fn dir ->
        own!(person(7))
        signed_in(dir, fn -> seen(dir, answer(issue_as(user_token(person(8)), @domain))) end)
      end,
      "issue with a token for sites" => fn dir ->
        signed_in(dir, fn -> seen(dir, answer(issue_as(sites_token(dir), @domain))) end)
      end,
      "issue fails" => fn dir ->
        ops(dir, %{issue_cmd: fn _ -> {:error, {:issue_failed, 1, "the CA said"}} end})
        issue.(@domain).(dir)
      end,
      "install fails" => fn dir ->
        ops(dir, %{ensure: fn _, _, _, _ -> {:error, :eacces} end})
        issue.(@domain).(dir)
      end,
      "list" => fn dir ->
        block!(dir, "www.block.example.com")
        http(dir, :get, "/api/certs")
      end,
      "set domain" => fn dir ->
        http(dir, :put, "/api/apps/#{@app}/domain", %{fqdn: @domain})
      end,
      "set domain with a block" => fn dir ->
        block!(dir, @domain)
        http(dir, :put, "/api/apps/#{@app}/domain", %{fqdn: @domain})
      end,
      "apps" => fn dir -> http(dir, :get, "/api/apps") end,
      "apps with a block" => fn dir ->
        block!(dir, @domain)
        http(dir, :get, "/api/apps")
      end,
      "renew the block that is due" => fn dir ->
        block!(dir, "www.block.example.com")
        renew(dir)
      end,
      "renew nothing" => &renew/1
    }
  end

  defp renew(dir) do
    {word, result} = Certs.renew_due(now: @now)
    seen(dir, %{"result" => inspect({word, result}, custom_options: [sort_maps: true])})
  end

  defp http(dir, method, path, body \\ nil) do
    seen(dir, answer(request(method, path, body)))
  end

  defp answer(conn), do: %{"status" => conn.status, "body" => conn.resp_body}

  defp seen(dir, result) do
    base =
      case File.read(toml(dir)) do
        {:ok, text} -> String.replace(text, dir, "<dir>")
        _ -> nil
      end

    result
    |> Map.update("body", nil, &only_our_app/1)
    |> Map.merge(%{
      "calls" => Enum.reverse(Process.get(:old_path_calls)),
      "base" => base,
      "files" => dir |> Path.join("**") |> Path.wildcard() |> Enum.map(&Path.relative_to(&1, dir))
    })
  end

  # Another test may have left an app in the registry.
  defp only_our_app(nil), do: nil

  defp only_our_app(body) do
    case Jason.decode!(body) do
      %{"apps" => apps} -> %{"apps" => Enum.filter(apps, &(&1["app_name"] == @app))}
      decoded -> decoded
    end
  end

  # ── Callers from elsewhere ─────────────────────────────────────────────────

  def person(n), do: Mjolnir.Deploy.Owner.encode(<<n, n>> <> :binary.copy(<<9>>, 30))

  @doc "Make `owner` the owner of the app."
  def own!(owner) do
    {:ok, entry} = Registry.get(@app)
    fields = Map.take(entry, ~w(release_snapshot service_vm_id url port custom_domain)a)
    {:ok, _} = Registry.put(@app, Map.put(fields, :owner_id, owner))
  end

  @doc "Run `fun` with an issuer of its own, and no bypass."
  def signed_in(dir, fun) do
    issuer = "https://certs.example"
    auth = Application.get_env(:mjolnir, :auth)
    operator = Application.get_env(:mjolnir, :test_operator)
    Application.put_env(:mjolnir, :auth, issuer: issuer, bypass_localhost: false)
    Application.put_env(:mjolnir, :test_operator, false)
    auth_dir = auth_dir(dir)
    File.mkdir_p!(auth_dir)
    File.chmod!(auth_dir, 0o700)

    private = JOSE.JWK.generate_key({:ec, "P-256"})
    {_, public} = private |> JOSE.JWK.to_public() |> JOSE.JWK.to_map()
    public = Map.merge(public, %{"kid" => "A", "alg" => "ES256", "use" => "sig"})
    opts = JwksStrategy.init_opts(issuer: issuer, auth_dir: auth_dir)
    {:ok, _} = JwksCache.persist(%{"keys" => [public]}, opts)

    if Process.whereis(JwksStrategy),
      do: Supervisor.terminate_child(Mjolnir.Supervisor, JwksStrategy)

    offline = [time_interval: 60_000, http_adapter: fn _ -> {:error, :econnrefused} end]
    {:ok, keys} = JwksStrategy.start_link(Keyword.merge(opts, offline))
    Process.put(:old_path_signer, {issuer, elem(JOSE.JWK.to_map(private), 1)})

    try do
      fun.()
    after
      Process.unlink(keys)
      GenServer.stop(keys)
      File.rm_rf!(auth_dir)
      Application.put_env(:mjolnir, :auth, auth)
      Application.put_env(:mjolnir, :test_operator, operator)
      Supervisor.restart_child(Mjolnir.Supervisor, JwksStrategy)
    end
  end

  # Beside `dir`, so that no key is among the files a case has written.
  defp auth_dir(dir), do: dir <> "-auth"

  def user_token(user) do
    {issuer, key} = Process.get(:old_path_signer)
    claims = %{"iss" => issuer, "sub" => user, "exp" => Joken.current_time() + 600}
    Joken.generate_and_sign!(%{}, claims, Joken.Signer.create("ES256", key, %{"kid" => "A"}))
  end

  @doc "A credential that publishes sites and has no other scope."
  def sites_token(dir) do
    before = Application.get_env(:mjolnir, :sites_token_dir)
    Application.put_env(:mjolnir, :sites_token_dir, auth_dir(dir))

    try do
      fp = Mjolnir.Sites.IdentiKey.fingerprint(Mjolnir.Sites.IdentiKey.gen_keypair())
      {:ok, _, text} = Mjolnir.Sites.TokenStore.create(fp)
      text
    after
      Application.put_env(:mjolnir, :sites_token_dir, before)
    end
  end

  def issue_as(token, host) do
    conn(:post, "/api/certs/issue", Jason.encode!(%{fqdn: host}))
    |> Map.put(:remote_ip, {203, 0, 113, 9})
    |> put_req_header("content-type", "application/json")
    |> put_req_header("authorization", "Bearer " <> token)
    |> Router.call(Router.init([]))
  end

  # ── What each case stands on ───────────────────────────────────────────────

  defp toml(dir), do: Path.join(dir, "gateway.toml")

  # What the gateway says of the configuration a case stands on: that release read
  # the file itself, and no gateway runs here.
  defp classified(answer), do: Process.put(:mjolnir_gateway_classify, fn _ -> answer end)

  def alias_path(fqdn), do: Path.join([Mjolnir.SecretStore.root(), "_index", "aliases", fqdn])

  @doc "A `[[cert]]` block for `host` whose certificate ends on 5 March 2027."
  def block!(dir, host) do
    pem = Path.join(dir, "block.pem")
    File.cp!(@block, pem)
    File.write!(toml(dir), GatewayCerts.render_cert_block(host, pem, pem) <> "\n", [:append])
  end

  @doc "Run `fun` with an app, an alias, a base file and recorded effects."
  def isolated(fun) do
    dir = Path.join(System.tmp_dir!(), "mj-old-path-#{Mjolnir.VmId.generate()}")
    File.mkdir_p!(dir)
    File.write!(toml(dir), @base)
    env = [auth: [bypass_localhost: true], gateway_toml_path: toml(dir)]
    env = env ++ [gateway_apexes: ["example.com"], gateway_certs_dir: Path.join(dir, "certs")]
    before = for {key, _} <- env, do: {key, Application.fetch_env(:mjolnir, key)}
    for {key, value} <- env, do: Application.put_env(:mjolnir, key, value)

    {:ok, _} =
      Registry.put(@app, %{
        release_snapshot: "deploy-x",
        service_vm_id: "svc-x",
        url: "https://x",
        port: 3000,
        custom_domain: @domain
      })

    File.mkdir_p!(Path.dirname(alias_path(@alias_name)))
    File.write!(alias_path(@alias_name), ~s({"fp":"abc","site":"blog"}))
    Process.put(:mjolnir_gateway_toml_path, toml(dir))
    classified({:ok, :parked})
    ops(dir, %{})

    try do
      fun.(dir)
    after
      for {key, value} <- before do
        case value do
          {:ok, value} -> Application.put_env(:mjolnir, key, value)
          :error -> Application.delete_env(:mjolnir, key)
        end
      end

      Registry.delete(@app)
      File.rm(alias_path(@alias_name))
      File.rm_rf!(dir)

      for key <- ~w(mjolnir_gateway_toml_path mjolnir_gateway_classify mjolnir_cert_ops)a,
          do: Process.delete(key)
    end
  end

  defp ops(dir, more) do
    Process.put(:old_path_calls, [])

    ops =
      Map.merge(
        %{
          issue_cmd: fn _ ->
            {:ok, %{cert: "CERT", key: "KEY", not_after: "2027-03-20T12:00:00Z"}}
          end,
          ensure: fn fqdn, cert, key, opts ->
            GatewayCerts.ensure(
              fqdn,
              [cert: cert, key: key] ++ opts ++ install(dir)
            )
          end
        },
        more
      )

    Process.put(:mjolnir_cert_ops, %{
      issue_cmd: fn fqdn ->
        call(["issue_cmd", fqdn])
        ops.issue_cmd.(fqdn)
      end,
      ensure: fn fqdn, cert, key, opts ->
        call(["ensure", fqdn, cert, key, inspect(opts)])
        ops.ensure.(fqdn, cert, key, opts)
      end
    })
  end

  defp install(dir) do
    [
      gateway_toml_path: toml(dir),
      certs_dir: Path.join(dir, "certs"),
      chown: fn _, _, _ -> :ok end,
      reload: fn -> call(["gateway reload"]) && :ok end,
      validate_pair: fn _, _ -> :ok end,
      cert_covers: fn _, _ -> :ok end
    ]
  end

  defp call(what),
    do: Process.put(:old_path_calls, [what | Process.get(:old_path_calls)]) && true
end
