defmodule Mjolnir.Gateway.ServingBinaryTest do
  @moduledoc """
  The controller against the gateway binary of this change. Excluded until
  `mix test --include gateway_binary`. The binary is that of
  `Mjolnir.Test.GatewayBinary.bin/0`; these tests do not build it.

  The bytes are the wire format the binary sends. `Serving.ask` decodes that
  line through the seam, which is the same decoder a live socket uses. A direct
  connection's peer check is Linux `SO_PEERCRED`; on this Mac that read is not
  a pass or a fail of the decoder.
  """

  use ExUnit.Case, async: false

  @moduletag :gateway_binary

  defp bin, do: Mjolnir.Test.GatewayBinary.bin()

  setup do
    dir = Path.join(System.tmp_dir!(), "mj-serving-bin-#{System.unique_integer([:positive])}")
    File.mkdir_p!(dir)
    on_exit(fn -> File.rm_rf(dir) end)
    {:ok, dir: dir}
  end

  test "C6 without a runtime directory the binary creates no socket and the marker confirms", %{
    dir: dir
  } do
    assert File.regular?(bin())
    gw = start_gateway(dir, %{})
    assert log_has?(gw, "serving socket was not created")
    refute File.exists?(Path.join(dir, "serving.sock"))

    assert {:ok, _, {:confirmed, body}} = publish_by_marker(gw, dir)

    assert body["digest"] == String.trim(File.read!(Path.join(gw.state, "applied-config")))
    stop(gw)
  end

  test "C6 off confirms by the marker and never connects to the socket", %{dir: dir} do
    gw = start_gateway(dir, %{"MJOLNIR_GATEWAY_SERVING_SOCKET" => sock(dir)})
    assert log_has?(gw, "serving socket is listening")
    connects = :counters.new(1, [])

    assert {:ok, _, {:confirmed, _}} =
             publish_by_marker(gw, dir,
               gateway_serving_query: :off,
               serving: fn _ ->
                 :counters.add(connects, 1, 1)
                 flunk("off connected")
               end
             )

    assert :counters.get(connects, 1) == 0
    stop(gw)
  end

  test "the binary's answer is the nested object D1 names, and Serving accepts it", %{dir: dir} do
    gw = start_gateway(dir, %{"MJOLNIR_GATEWAY_SERVING_SOCKET" => sock(dir)})
    assert log_has?(gw, "serving socket is listening")

    {line, pid} = cli(sock(dir), nil)
    assert pid == gw.pid
    answer = Jason.decode!(line)

    assert answer["v"] == 1
    assert answer["instance"] =~ ~r/^[0-9a-f]{32}$/
    assert answer["reload"]["started"] == answer["reload"]["finished"]
    assert answer["reload"]["rejected"] == nil
    assert is_integer(answer["applied"]["generation"])
    assert answer["applied"]["digest"] =~ ~r/^[0-9a-f]{64}$/
    assert [%{"suffix" => "example.com", "fallthrough" => "none"}] = answer["applied"]["apexes"]

    assert [
             %{
               "fqdn" => "app.example.com",
               "kind" => "route",
               "source" => "gateway.toml",
               "backend" => "10.1.2.3:3000",
               "serving" => true,
               "tcp" => %{"ip" => "10.1.2.3", "port" => 3000}
             }
           ] = answer["applied"]["hosts"]

    refute Map.has_key?(answer, "host")

    {hosted, _} = cli(sock(dir), "app.example.com")
    hosted = Jason.decode!(hosted)
    assert hosted["host"]["name"] == "app.example.com"
    assert hosted["host"]["class"] == "local"
    assert hosted["host"]["apex"] == "example.com"
    assert hosted["host"]["serving"]["fqdn"] == "app.example.com"

    assert {:ok, %{head: head, answers: answers}} =
             Mjolnir.Gateway.Serving.ask(
               [served_alone: {"app.example.com", "10.1.2.3", 3000}],
               serving: fn
                 :lstat -> :socket
                 {:request, _} -> {:ok, line, 4242}
               end,
               unit_pids: fn -> {:ok, [4242]} end
             )

    assert head.instance == answer["instance"]
    assert head.digest == answer["applied"]["digest"]
    assert answers.served_alone == true

    # An unchanged reload advances the generation and does not rewrite the marker.
    before = File.stat!(Path.join(gw.state, "applied-config"))
    Process.sleep(1_100)
    :os.cmd(:"kill -HUP #{gw.pid}")
    assert log_has?(gw, "route table swapped")
    {again, _} = cli(sock(dir), nil)
    again = Jason.decode!(again)
    assert again["applied"]["generation"] > answer["applied"]["generation"]
    assert again["applied"]["digest"] == answer["applied"]["digest"]
    after_stat = File.stat!(Path.join(gw.state, "applied-config"))
    assert after_stat.mtime == before.mtime

    checked = Mjolnir.Gateway.Config.check(bin: bin(), config: gw.config, routes_enabled: true)
    assert {:ok, %{"hosts" => [host]}} = checked
    assert host == answer["applied"]["hosts"] |> hd() |> Map.delete("serving")

    stop(gw)
  end

  test "config check --json has the typed endpoint and no serving mark", %{dir: dir} do
    base = write_config(dir)

    assert {:ok, %{"hosts" => [host]}} =
             Mjolnir.Gateway.Config.check(bin: bin(), config: base, routes_enabled: true)

    assert host["tcp"] == %{"ip" => "10.1.2.3", "port" => 3000}
    refute Map.has_key?(host, "unix")
    refute Map.has_key?(host, "serving")
  end

  defp publish_by_marker(gw, dir, extra \\ []) do
    File.mkdir_p!(Path.join(dir, "gateway.d"))
    path = Path.join(dir, "gateway.d/apps.toml")

    Mjolnir.Gateway.Publisher.render(
      Keyword.merge(
        [
          path: path,
          running_vm_ids: [],
          registry_entries: [],
          check: fn _ ->
            Mjolnir.Gateway.Config.check(
              bin: bin(),
              config: gw.config,
              routes_enabled: true
            )
          end,
          reload: fn ->
            :os.cmd(:"kill -HUP #{gw.pid}")
            :ok
          end,
          read_applied: fn -> File.read(Path.join(gw.state, "applied-config")) end,
          serving: fn
            :lstat -> :absent
            _ -> flunk("a missing socket was connected to")
          end,
          budget: 8_000,
          confirm_timeout: 6_000
        ],
        extra
      )
    )
  end

  defp start_gateway(dir, extra_env) do
    state = Path.join(dir, "state")
    File.mkdir_p!(state)
    config = write_config(dir)
    log = Path.join(dir, "gateway.log")
    sock = Map.get(extra_env, "MJOLNIR_GATEWAY_SERVING_SOCKET")

    env =
      [
        {~c"PATH", ~c"/usr/bin:/bin:/opt/homebrew/bin"},
        {~c"NO_COLOR", ~c"1"},
        {~c"STATE_DIRECTORY", String.to_charlist(state)},
        {~c"GATEWAY_CONFIG", String.to_charlist(config)},
        {~c"MJOLNIR_TEST_RELAY", ~c"off"},
        {~c"MJOLNIR_TEST_EXIT_WITH_STDIN", ~c"1"}
      ] ++
        Enum.map(extra_env, fn {key, value} ->
          {String.to_charlist(key), String.to_charlist(value)}
        end)

    port =
      Port.open({:spawn_executable, bin()}, [
        :binary,
        :exit_status,
        :stderr_to_stdout,
        {:args, []},
        {:env, env},
        {:cd, dir}
      ])

    File.write!(log, "")
    wait_log(port, log, sock)
    %{port: port, log: log, state: state, config: config, pid: port_os_pid(port)}
  end

  defp write_config(dir) do
    cert = Path.join(dir, "static.crt")
    key = Path.join(dir, "static.key")

    {_, 0} =
      System.cmd("openssl", [
        "req",
        "-x509",
        "-newkey",
        "rsa:2048",
        "-keyout",
        key,
        "-out",
        cert,
        "-days",
        "2",
        "-nodes",
        "-subj",
        "/CN=localhost"
      ])

    path = Path.join(dir, "gateway.toml")

    File.write!(path, """
    listen = "127.0.0.1:0"
    listen_tls = "127.0.0.1:0"
    connect_timeout_secs = 2

    [tls]
    cert = "#{cert}"
    key = "#{key}"

    [[domain]]
    suffix = "example.com"
    fallthrough = "none"

    [[route]]
    apex = "example.com"
    subdomain = "app"
    backend = "10.1.2.3:3000"
    """)

    path
  end

  defp wait_log(port, log, sock) do
    deadline = System.monotonic_time(:millisecond) + 20_000

    Stream.repeatedly(fn ->
      receive do
        {^port, {:data, data}} -> File.write!(log, data, [:append])
        {^port, {:exit_status, status}} -> File.write!(log, "\nexit #{status}\n", [:append])
      after
        50 -> :ok
      end

      text = File.read!(log)

      ready =
        String.contains?(text, "serving socket is listening") or
          String.contains?(text, "serving socket was not created")

      cond do
        ready ->
          :ok

        System.monotonic_time(:millisecond) > deadline ->
          flunk("gateway did not report its socket\n#{text}")

        true ->
          Process.sleep(50)
          :wait
      end
    end)
    |> Enum.find(&(&1 == :ok))

    if sock, do: wait_sock(sock)
  end

  defp wait_sock(sock) do
    deadline = System.monotonic_time(:millisecond) + 5_000

    unless File.exists?(sock) or System.monotonic_time(:millisecond) > deadline do
      Process.sleep(20)
      wait_sock(sock)
    end

    assert File.exists?(sock)
  end

  defp cli(sock, host) do
    args =
      ["serving"] ++
        if(host, do: [host], else: []) ++
        ["--socket", sock]

    out = Path.join(Path.dirname(sock), "cli.out")
    err = Path.join(Path.dirname(sock), "cli.err")

    {_, 0} =
      System.cmd("sh", [
        "-c",
        ~s("#{String.replace(bin(), "\"", "")}" #{Enum.join(args, " ")} >"#{out}" 2>"#{err}")
      ])

    line = File.read!(out)
    assert String.ends_with?(line, "\n")

    pid =
      err |> File.read!() |> String.split("\n", trim: true) |> List.last() |> String.to_integer()

    {line, pid}
  end

  defp log_has?(gw, needle) do
    Enum.any?(1..40, fn _ ->
      receive do
        {port, {:data, data}} when port == gw.port -> File.write!(gw.log, data, [:append])
      after
        0 -> :ok
      end

      if String.contains?(File.read!(gw.log), needle), do: true, else: Process.sleep(50) && false
    end)
  end

  defp stop(gw) do
    Port.close(gw.port)
    :os.cmd(:"kill -TERM #{gw.pid}")
  end

  defp port_os_pid(port) do
    {:os_pid, pid} = Port.info(port, :os_pid)
    pid
  end

  defp sock(dir), do: Path.join(dir, "s.sock")
end
