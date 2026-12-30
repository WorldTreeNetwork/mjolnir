defmodule Mjolnir.Test.OldCertPath do
  @moduledoc """
  The certificate and domain endpoints as they are called without a certificate
  store: each case with its status, its body, the calls that reached the effects,
  and what was written.

  `test/fixtures/certs/old_path.json` was recorded by running `run/0` in a tree of
  980bce60, the release before the certificate store. The module uses nothing
  that release lacks, so it can be recorded again there:

      File.write!(path, Jason.encode!(Mjolnir.Test.OldCertPath.run(), pretty: true))
  """

  import Plug.Conn
  import Plug.Test

  alias Mjolnir.API.{Certs, Router}
  alias Mjolnir.Deploy.Registry
  alias Mjolnir.Gateway.Certs, as: GatewayCerts

  @app "oldpath-app"
  @domain "shop.example.com"
  @alias_name "blog.example.com"
  @base ~s([[domain]]\nsuffix = "example.com"\nfallthrough = "parked"\n)
  @now ~U[2027-03-01 00:00:00Z]
  @fixture "test/fixtures/certs/old_path.json"

  def recorded, do: @fixture |> File.read!() |> Jason.decode!()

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
        issue.(@alias_name).(dir)
      end,
      "issue alias, configuration unreadable" => fn dir ->
        File.rm!(toml(dir))
        File.mkdir!(toml(dir))
        issue.(@alias_name).(dir)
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
    conn = request(method, path, body)
    seen(dir, %{"status" => conn.status, "body" => conn.resp_body})
  end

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

  # ── What each case stands on ───────────────────────────────────────────────

  defp toml(dir), do: Path.join(dir, "gateway.toml")

  def alias_path(fqdn), do: Path.join([Mjolnir.SecretStore.root(), "_index", "aliases", fqdn])

  @doc "A `[[cert]]` block for `host` whose certificate ends on 5 March 2027."
  def block!(dir, host) do
    pem = Path.join(dir, "block.pem")
    File.cp!("test/fixtures/certs/block.pem", pem)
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
      for key <- ~w(mjolnir_gateway_toml_path mjolnir_cert_ops)a, do: Process.delete(key)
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
