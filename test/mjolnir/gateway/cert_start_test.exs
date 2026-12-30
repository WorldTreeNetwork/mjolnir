defmodule Mjolnir.Gateway.CertStartTest do
  @moduledoc """
  The start of the whole application while the first look at the certificate
  requests is out (`add-one-certificate-store`, steer 45), in a virtual machine of
  its own.
  """

  use ExUnit.Case, async: false

  alias Mjolnir.Gateway.CertRequests

  @moduletag timeout: 120_000

  setup do
    dir = Path.join(System.tmp_dir!(), "mj-start-#{Mjolnir.VmId.generate()}")
    File.mkdir_p!(dir)
    on_exit(fn -> File.rm_rf!(dir) end)
    {:ok, socket} = :gen_tcp.listen(0, [])
    {:ok, port} = :inet.port(socket)
    :gen_tcp.close(socket)
    {:ok, peer, _} = :peer.start_link(%{connection: :standard_io})
    call(peer, :code, :add_paths, [:code.get_path()])

    for {app, _, _} <- Application.loaded_applications() do
      call(peer, :application, :load, [app])

      for {key, value} <- Application.get_all_env(app) do
        value = if app == :mjolnir, do: own(key, value, dir, port), else: value
        call(peer, :application, :set_env, [app, key, value, [persistent: true]])
      end
    end

    {:ok, peer: peer, port: port}
  end

  # The seed of the mint root is read alone. Everything else is written to.
  defp own(:api_port, _, _, port), do: port
  defp own(:state_dir, _, dir, _), do: Path.join(dir, "state")
  defp own(:biscuit_root_path, path, _, _), do: path
  defp own(:socket_dir, _, dir, _), do: dir

  defp own(_, "/tmp/mjolnir-test" <> _ = path, dir, _),
    do: Path.join([dir | path |> Path.split() |> Enum.drop(3)])

  defp own(_, value, _, _), do: value

  defp call(peer, m, f, a), do: :peer.call(peer, m, f, a, 60_000)
  defp value(peer), do: call(peer, :persistent_term, :get, [{CertRequests, :published}, nil])

  # A reader that is there already is waited for, so this one holds the look.
  defp hold(peer) do
    pid = call(peer, :erlang, :spawn, [:timer, :sleep, [:infinity]])
    true = call(peer, :erlang, :register, [CertRequests.Reader, pid])
    pid
  end

  defp post(port, name) do
    url = "http://127.0.0.1:#{port}/api/certs/issue"
    answer = Req.post!(url, json: %{fqdn: name}, retry: false)
    {answer.status, answer.body}
  end

  test "the registry and the API are up while the look is held [TC45]", context do
    %{peer: peer, port: port} = context
    reader = hold(peer)

    {micros, result} =
      :timer.tc(fn -> call(peer, :application, :ensure_all_started, [:mjolnir]) end)

    assert {:ok, _} = result
    # The look has its five seconds, and is still out.
    assert value(peer) == nil
    assert call(peer, :erlang, :whereis, [CertRequests.Reader]) == reader
    assert micros < 5_000_000

    app = %{release_snapshot: "s", service_vm_id: "v", url: "u", port: 1}
    app = Map.put(app, :custom_domain, "shop.example.com")
    # Its state is its own.
    assert call(peer, Mjolnir.Deploy.Registry, :list, []) == []
    assert {:ok, _} = call(peer, Mjolnir.Deploy.Registry, :put, ["shop", app])
    assert [_] = call(peer, Mjolnir.Deploy.Registry, :list, [])
    assert Req.get!("http://127.0.0.1:#{port}/api/health", retry: false).status == 200

    assert {503, %{"error" => "certificate_requests_unresolved", "reason" => "not_read"}} =
             post(port, "shop.example.com")

    assert {404, %{"error" => "name_not_found"}} = post(port, "nobody.example.com")
    assert value(peer) == nil

    call(peer, :erlang, :exit, [reader, :kill])
    assert call(peer, CertRequests, :claims, [5_000]) == %{}
    assert value(peer).state == :dormant
  end
end
