defmodule Mjolnir.CallPagePreflightTest do
  # Call delivery review 2026-12-26, findings 1, 4 and 5: the release answers "would I start with
  # these settings?" before anything is restarted. The answer has to agree with what
  # Mjolnir.Application.start/2 really does, so both are run here.
  use ExUnit.Case, async: false

  import ExUnit.CaptureIO

  alias Mjolnir.CallPage
  alias Mjolnir.CallPage.Preflight
  alias Mjolnir.CallPageFixture, as: Fixture

  @vars %{
    call_origin: "MJOLNIR_CALL_ORIGIN",
    call_relays: "MJOLNIR_CALL_RELAYS",
    call_tls_ingress_socket: "MJOLNIR_CALL_TLS_INGRESS_SOCKET",
    call_tls_ingress_owner: "MJOLNIR_CALL_TLS_INGRESS_OWNER",
    call_tls_ingress_group: "MJOLNIR_CALL_TLS_INGRESS_GROUP",
    call_ingress_peers: "MJOLNIR_CALL_INGRESS_PEERS"
  }
  @good [
    call_origin: "https://call.example.test",
    call_relays: "https://r.example.test:443",
    call_tls_ingress_socket: "/run/mjolnir-call/ingress.sock",
    call_tls_ingress_owner: "0",
    call_tls_ingress_group: "991"
  ]

  setup do
    base = Path.join(System.tmp_dir!(), "preflight-#{System.unique_integer([:positive])}")
    File.mkdir_p!(base)
    keys = [:call_page_dir | Map.keys(@vars)]
    saved_app = Map.new(keys, &{&1, Application.get_env(:mjolnir, &1)})
    saved_env = Map.new(Map.values(@vars), &{&1, System.get_env(&1)})

    on_exit(fn ->
      for {k, v} <- saved_app do
        if v == nil,
          do: Application.delete_env(:mjolnir, k),
          else: Application.put_env(:mjolnir, k, v)
      end

      for {k, v} <- saved_env do
        if v == nil, do: System.delete_env(k), else: System.put_env(k, v)
      end

      File.rm_rf!(base)
    end)

    clear()
    dir = Path.join(base, "page")
    Fixture.write!(dir)
    CallPage.forget(dir)
    {:ok, dir: dir}
  end

  defp clear do
    for {key, var} <- @vars do
      Application.delete_env(:mjolnir, key)
      System.delete_env(var)
    end

    Application.delete_env(:mjolnir, :call_page_dir)
  end

  # What a release does: the environment, and the config runtime.exs derives from it.
  defp configure(settings) do
    clear()

    for {key, value} <- settings do
      System.put_env(Map.fetch!(@vars, key), value)
      if value != "", do: Application.put_env(:mjolnir, key, value)
    end
  end

  defp digest(settings) do
    text =
      settings
      |> Enum.reject(fn {_, v} -> v == "" end)
      |> Enum.map(fn {k, v} -> "#{Map.fetch!(@vars, k)}=#{v}\n" end)
      |> Enum.sort()
      |> Enum.join()

    Base.encode16(:crypto.hash(:sha256, text), case: :lower)
  end

  # The real entry point. The supervisor name is taken in the test VM, so a start that gets past
  # the call checks returns {:error, {:already_started, _}} instead of raising.
  defp starts? do
    try do
      {:error, {:already_started, _}} = Mjolnir.Application.start(:normal, [])
      true
    rescue
      e in [RuntimeError, ArgumentError] ->
        assert e.message =~ ~r/call page|call ingress/
        false
    end
  end

  test "off: startable, not enabled, and the digest of no settings" do
    r = Preflight.report()
    assert r.contract == 1
    assert r.enabled == false and r.startable == true and r.complete == false
    assert r.applied == true
    assert r.settings_sha256 == Base.encode16(:crypto.hash(:sha256, ""), case: :lower)
    assert r.page == "absent" and r.relays == "unset" and r.ingress == "disabled"
    assert starts?()
  end

  test "a complete configuration is startable and complete", %{dir: dir} do
    configure(@good)
    Application.put_env(:mjolnir, :call_page_dir, dir)
    r = Preflight.report()
    {:ok, page} = CallPage.page()

    assert %{enabled: true, startable: true, complete: true, applied: true} = r
    assert r.build_id == page.build_id
    assert {r.origin, r.host, r.port} == {"ok", "call.example.test", 443}
    assert {r.page, r.relays, r.relay_count, r.peers} == {"ok", "ok", 1, "unset"}

    assert {r.ingress, r.socket, r.owner, r.group} ==
             {"ok", "/run/mjolnir-call/ingress.sock", 0, 991}

    assert r.settings_sha256 == digest(@good)
    assert starts?()
  end

  test "startable is exactly whether the application gets past its call checks", %{dir: dir} do
    cases = [
      {"the review's finding 1: relays emptied", Keyword.put(@good, :call_relays, ""), true},
      {"relays broken", Keyword.put(@good, :call_relays, "https://r.example.test"), true},
      {"finding 7: a relay the browser refuses",
       Keyword.put(@good, :call_relays, "https://127.1:443"), true},
      {"no page in the release", @good, false},
      {"ingress owner not numeric", Keyword.put(@good, :call_tls_ingress_owner, "root"), true},
      {"ingress group missing", Keyword.delete(@good, :call_tls_ingress_group), true},
      {"socket path not normalized",
       Keyword.put(@good, :call_tls_ingress_socket, "/run/../x.sock"), true},
      {"socket with a local http origin", Keyword.put(@good, :call_origin, "http://localhost"),
       true},
      {"socket alone", Keyword.delete(@good, :call_origin), true},
      {"origin alone, valid relays", Keyword.take(@good, [:call_origin, :call_relays]), true},
      {"origin alone, no relays", Keyword.take(@good, [:call_origin]), true},
      {"everything empty", Enum.map(@good, fn {k, _} -> {k, ""} end), true}
    ]

    results =
      for {name, settings, paged} <- cases do
        configure(settings)
        if paged, do: Application.put_env(:mjolnir, :call_page_dir, dir)
        r = Preflight.report()
        assert r.startable == starts?(), name
        assert r.applied, name
        assert r.settings_sha256 == digest(settings), name
        {name, r}
      end

    report = Map.new(results)
    assert report["the review's finding 1: relays emptied"].startable == false
    assert report["the review's finding 1: relays emptied"].relays == "unset"
    assert report["relays broken"].relays == "invalid"
    assert report["finding 7: a relay the browser refuses"].startable == false
    assert report["no page in the release"].page == "absent"
    assert report["ingress owner not numeric"].ingress == "error:owner_invalid"
    assert report["socket with a local http origin"].ingress == "error:origin_invalid"
    assert report["origin alone, valid relays"].startable == true
    assert report["everything empty"].enabled == false
    # Startable is not the same as usable: only the full configuration is complete.
    refute Enum.any?(results, fn {_, r} -> r.complete end)
  end

  test "trusted-proxy peers make a configuration incomplete", %{dir: dir} do
    configure(@good ++ [call_ingress_peers: "127.0.0.1"])
    Application.put_env(:mjolnir, :call_page_dir, dir)
    assert %{peers: "set", complete: false, startable: true} = Preflight.report()
  end

  test "applied is false when the config provider did not run" do
    System.put_env("MJOLNIR_CALL_ORIGIN", "https://call.example.test")
    assert %{applied: false, enabled: false} = Preflight.report()
  end

  test "print/0 writes one marked line that carries no setting but the public ones", %{dir: dir} do
    configure(@good)
    Application.put_env(:mjolnir, :call_page_dir, dir)
    out = capture_io(fn -> Preflight.print() end)
    assert [line] = String.split(out, "\n", trim: true)
    assert String.starts_with?(line, "MJOLNIR_CALL_PREFLIGHT ")
    json = line |> String.replace_prefix("MJOLNIR_CALL_PREFLIGHT ", "") |> Jason.decode!()
    assert json["startable"] == true and json["contract"] == 1
    # The relay list and the ingress ids are reported as states and numbers only.
    refute out =~ "r.example.test"
  end
end
