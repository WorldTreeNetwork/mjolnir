defmodule Mjolnir.Gateway.CertStoreRealTest do
  @moduledoc """
  The controller's side of `add-one-certificate-store` against the gateway binary:
  the requests file, the `certificates` operation and `config classify --json`.

      mix test --include gateway_binary test/mjolnir/gateway/cert_store_real_test.exs

  The binary is not built here. One without the operation fails each test with
  that word. No certificate authority is asked: the configured directory is a
  closed port of this machine.
  """

  use ExUnit.Case, async: false

  import ExUnit.CaptureLog

  alias Mjolnir.API.CertStore
  alias Mjolnir.Gateway.{CertRequests, Config, Serving}
  alias Mjolnir.Test.CertSim
  alias Mjolnir.Test.GatewayBinary, as: Binary
  alias Mjolnir.Test.OldCertPath

  @moduletag :gateway_binary
  @moduletag timeout: 120_000

  @shop "shop.example.com"
  @acme """
  [acme]
  enabled = true
  email = "test@example.com"
  directory = "https://127.0.0.1:9/directory"
  domains = []
  """
  @parked ~s([[domain]]\nsuffix = "example.com"\nfallthrough = "parked"\nwildcard = false\n)

  setup do
    CertSim.take_over!()
    dir = Binary.files!(@acme <> @parked)
    {:ok, dir: dir}
  end

  defp gateway!(dir) do
    gw = Binary.start!(dir)

    case ask(gw, requests: true) do
      {:ok, _} -> gw
      :bad_request -> flunk("#{Binary.bin()} does not have the `certificates` operation")
      other -> flunk("no usable answer: #{inspect(other)}")
    end
  end

  defp ask(gw, questions, opts \\ []),
    do: Serving.ask(questions, [op: :certificates] ++ opts ++ Binary.asking(gw))

  defp requests!(gw, allow) do
    start_supervised!(
      {CertRequests,
       allow: allow,
       path: Path.join(gw.dir, "cert-requests.json"),
       serving: Binary.asking(gw),
       reload: fn -> Binary.hangup(gw) end,
       fs: [chown: fn _, _, _ -> :ok end],
       intervals: [poll: 50, again: 50, period: 200, reload_gap: 100]}
    )
  end

  defp acknowledged? do
    status = CertRequests.status()
    match?({:yes, _}, status.acknowledged)
  end

  @info %{binding: "app", binding_ref: "shop", requested_by: "localhost"}

  test "a request comes into force and a withdrawal completes", %{dir: dir} do
    gw = gateway!(dir)
    requests!(gw, [@shop])
    Binary.eventually(&acknowledged?/0)
    refute File.exists?(Path.join(dir, "cert-requests.json"))

    assert CertRequests.request(@shop, @info) == {:ok, :added}
    Binary.eventually(&acknowledged?/0)

    assert {:ok, %{answers: %{host: host, names: names, outranked: []}}} =
             ask(gw, [host: @shop, names: [@shop], outranked: [@shop]], host: @shop)

    assert host.declared == %{issuer: "http-01", declared_by: "request"}
    refute host.covered

    assert %{declared: %{declared_by: "request"}, stored: nil, cert_state: "absent"} =
             names[@shop]

    # The attempt against the closed port ends, and with it the turn.
    assert CertRequests.withdraw(@shop, 60_000) == :complete
    assert CertRequests.status().claimed == []

    assert {:ok, %{answers: %{names: names}}} = ask(gw, names: [@shop])
    assert %{declared: nil, running: false} = names[@shop]
  end

  test "a name that a block declares is reported as outranked", %{dir: dir} do
    File.write!(
      Path.join(dir, "gateway.toml"),
      ~s([[cert]]\nhost = "#{@shop}"\ncert = "#{dir}/static.crt"\nkey = "#{dir}/static.key"\n),
      [:append]
    )

    gw = gateway!(dir)
    requests!(gw, [@shop])
    assert CertRequests.request(@shop, @info) == {:ok, :added}
    Binary.eventually(fn -> acknowledged?() and CertRequests.status().outranked == [@shop] end)

    assert {:ok, %{declared: %{issuer: "manual", declared_by: "cert"}}} = classify(dir, @shop)
  end

  test "bytes the gateway does not understand are reported as refused", %{dir: dir} do
    gw = gateway!(dir)
    File.write!(Path.join(dir, "cert-requests.json"), ~s({"version":2}))
    Binary.hangup(gw)

    Binary.eventually(fn ->
      {:ok, %{answers: %{requests: report}}} = ask(gw, requests: true)
      match?(%{last_read: "refused", last_kind: "version"}, report)
    end)
  end

  defp classify(dir, host) do
    Config.classify_declared(host,
      routes_enabled: true,
      bin: Binary.bin(),
      config: Path.join(dir, "gateway.toml")
    )
  end

  test "a live alias through the router, with a drop-in that does not parse [TC20]", %{dir: dir} do
    blog = "blog.example.com"
    File.write!(Path.join(dir, "gateway.d/broken.toml"), "[[route")
    sim = CertSim.start!()
    CertSim.start_requests!(sim, [blog])
    CertRequests.observe()
    post = fn -> OldCertPath.request(:post, "/api/certs/issue", %{fqdn: blog}) end

    OldCertPath.isolated(fn _ ->
      Process.put(:mjolnir_cert_store_ops, %{
        classify: &classify(dir, &1),
        ask: &Serving.ask(&1, &2 ++ CertSim.serving(sim)),
        sleep: fn _ -> CertSim.store(sim, blog) end
      })

      conn = post.()
      assert {200, %{"status" => "installed"}} = {conn.status, Jason.decode!(conn.resp_body)}

      assert [%{"name" => ^blog, "binding" => "site", "binding_ref" => "blog"}] =
               CertRequests.list()

      # It is the alias that lets it in.
      File.rm!(OldCertPath.alias_path(blog))
      assert post.().status == 404
    end)
  end

  test "the loader's answer for a host [TC21]", %{dir: dir} do
    assert {:ok, %{class: "parked", http01: true, declared: nil}} = classify(dir, @shop)

    # A drop-in that does not parse stops nothing.
    File.write!(Path.join(dir, "gateway.d/broken.toml"), "[[route")
    assert {:ok, %{class: "parked", http01: true}} = classify(dir, @shop)

    sim = CertSim.start!()
    CertSim.start_requests!(sim, [@shop])
    CertRequests.observe()

    Process.put(:mjolnir_cert_store_ops, %{
      classify: &classify(dir, &1),
      ask: &Serving.ask(&1, &2 ++ CertSim.serving(sim)),
      sleep: fn _ -> CertSim.store(sim, @shop) end
    })

    issue = fn -> CertStore.issue(@shop, {:site, "blog"}, "localhost") end
    assert {:ok, %{status: :installed}} = issue.()
    assert CertSim.on_disk(sim) == [@shop]

    base = Path.join(dir, "gateway.toml")
    File.write!(base, "[[route")

    capture_log(fn ->
      assert {:error, {:refused, 503, %{error: "gateway_config_unreadable"}}} = issue.()
      File.rm!(base)
      assert {:error, {:refused, 503, %{error: "certificate_requests_unsupported"}}} = issue.()
    end)
  end
end
