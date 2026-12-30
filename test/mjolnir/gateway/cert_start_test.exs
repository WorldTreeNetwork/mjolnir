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
  defp value(peer), do: call(peer, Mjolnir.Test.CertSim, :value, [])

  # A reader that is there already is waited for, so this one holds the look. The
  # look is suspended when it begins, so that its bound says nothing about how
  # fast this machine is. `let_go/2` ends that.
  defp hold(peer) do
    reader = call(peer, :erlang, :spawn, [:timer, :sleep, [:infinity]])
    true = call(peer, :erlang, :register, [CertRequests.Reader, reader])

    held = """
    spawn(fn ->
      look = fn look ->
        case Process.info(reader, :monitored_by) do
          {:monitored_by, [pid]} -> pid
          _ -> Process.sleep(1) && look.(look)
        end
      end

      look = look.(look)
      :erlang.suspend_process(look)
      receive do: ({:look, from} -> send(from, {:look, look}))
      receive do: (:go -> :erlang.resume_process(look))
    end)
    """

    {holder, _} = call(peer, Code, :eval_string, [held, [reader: reader]])
    {reader, holder}
  end

  # The look, once it is held.
  defp held(peer, holder) do
    ask = """
    send(holder, {:look, self()})
    receive do: ({:look, look} -> look)
    """

    {look, _} = call(peer, Code, :eval_string, [ask, [holder: holder]])
    look
  end

  defp let_go(peer, holder), do: call(peer, :erlang, :send, [holder, :go])

  # The application asks the name server before its first child, and so do some of
  # the later ones. This holds it from the last step before the first child.
  defp hold_names(peer) do
    code = """
    defmodule Mjolnir.CallPage do
      def require_page!, do: :sys.suspend(:global_name_server)
    end
    """

    {:ok, _} = call(peer, :application, :ensure_all_started, [:elixir])
    call(peer, Code, :eval_string, [code])
  end

  defp names_back(peer) do
    call(peer, :code, :purge, [Mjolnir.CallPage])
    {:module, _} = call(peer, :code, :load_file, [Mjolnir.CallPage])
    :ok = call(peer, :sys, :resume, [:global_name_server])
  end

  defp dormant!(peer), do: wait_until(fn -> match?(%{state: :dormant}, value(peer)) end)

  defp wait_until(fun, left \\ 1_200)
  defp wait_until(_, 0), do: flunk("it did not happen")

  defp wait_until(fun, left) do
    unless fun.() do
      Process.sleep(25)
      wait_until(fun, left - 1)
    end
  end

  defp post(port, name) do
    url = "http://127.0.0.1:#{port}/api/certs/issue"
    answer = Req.post!(url, json: %{fqdn: name}, retry: false)
    {answer.status, answer.body}
  end

  test "the registry and the API are up while the look is held [TC45]", context do
    %{peer: peer, port: port} = context
    {reader, holder} = hold(peer)
    # The children up to the one that needs the name server come up without it.
    hold_names(peer)
    start = Task.async(fn -> call(peer, :application, :ensure_all_started, [:mjolnir]) end)
    wait_until(fn -> call(peer, :erlang, :whereis, [Mjolnir.SecretStore]) != :undefined end)
    assert value(peer) == nil
    names_back(peer)
    # It returns, and the look is still out.
    assert {:ok, _} = Task.await(start, 60_000)
    held(peer, holder)
    assert value(peer) == nil
    assert call(peer, :erlang, :whereis, [CertRequests.Reader]) == reader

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
    let_go(peer, holder)
    dormant!(peer)
  end

  # What the application leaves behind when it is stopped is ended with it. This
  # look is not, and it still waits for its reader when the next one is over.
  test "a look of a run that was stopped says nothing to the next [TC62]", %{peer: peer} do
    {_, holder} = hold(peer)
    assert {:ok, _} = call(peer, :application, :ensure_all_started, [:mjolnir])
    look = held(peer, holder)
    call(peer, :erlang, :group_leader, [call(peer, :erlang, :whereis, [:init]), look])
    :ok = call(peer, :application, :stop, [:mjolnir])
    assert value(peer) == nil
    # The next look does not wait for the same one.
    true = call(peer, :erlang, :unregister, [CertRequests.Reader])
    assert {:ok, _} = call(peer, :application, :ensure_all_started, [:mjolnir])
    dormant!(peer)
    wait_until(fn -> call(peer, :erlang, :whereis, [CertRequests]) != :undefined end)
    assert %{state: :dormant, value: :dormant} = call(peer, CertRequests, :status, [])

    assert call(peer, :erlang, :is_process_alive, [look])
    # Its reader never answers, and its time is over: unresolved.
    let_go(peer, holder)
    wait_until(fn -> not call(peer, :erlang, :is_process_alive, [look]) end)
    assert %{state: :dormant, value: :dormant} = call(peer, CertRequests, :status, [])
    assert call(peer, CertRequests, :unresolved, []) == nil
  end
end
