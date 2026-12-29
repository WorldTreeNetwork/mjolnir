defmodule Mjolnir.Gateway.ClassifyTest do
  use ExUnit.Case, async: false

  alias Mjolnir.Gateway.Classify

  setup do
    on_exit(fn -> Process.delete(:mjolnir_gateway_classify) end)
    :ok
  end

  test "for_host delegates to the injected classifier" do
    Process.put(:mjolnir_gateway_classify, fn host ->
      send(self(), {:classified, host})
      {:ok, :local}
    end)

    assert {:ok, :local} = Classify.for_host("blog.example.com")
    assert_received {:classified, "blog.example.com"}
  end

  test "classify/3 delegates and does not parse the documents" do
    Process.put(:mjolnir_gateway_classify, fn "git.apps.example.com" -> {:ok, :parked} end)

    assert {:ok, :parked} =
             Classify.classify("git.apps.example.com", "this is not toml", ["also not"])
  end

  test "classify/3 answers for its documents, not for the files on disk, with routes enabled" do
    was = Application.fetch_env(:mjolnir, :gateway_routes_enabled)
    Application.put_env(:mjolnir, :gateway_routes_enabled, true)

    on_exit(fn ->
      case was do
        {:ok, value} -> Application.put_env(:mjolnir, :gateway_routes_enabled, value)
        :error -> Application.delete_env(:mjolnir, :gateway_routes_enabled)
      end
    end)

    assert Mjolnir.Gateway.Config.routes_enabled?()
    base = "[[domain]]\nsuffix = \"example.com\"\nfallthrough = \"parked\"\n"

    route =
      "[[route]]\napex = \"example.com\"\nsubdomain = \"app\"\nbackend = \"10.0.0.2:3000\"\n"

    assert {:ok, :local} = Classify.classify("app.example.com", base, [route])
    assert {:ok, :local} = Classify.classify("app.example.com", base <> route)
    assert {:ok, :parked} = Classify.classify("example.com", base, [route])
  end

  test "a missing base file is the classifier's reject, not an elixir parse" do
    Process.put(:mjolnir_gateway_classify, fn _host -> {:ok, :reject} end)
    assert {:ok, :reject} = Classify.for_host("blog.example.com")
  end

  test "an unreadable config stays the same error atom" do
    Process.put(:mjolnir_gateway_classify, fn _ -> {:error, :gateway_config_unreadable} end)
    assert {:error, :gateway_config_unreadable} = Classify.for_host("blog.example.com")
    assert {:error, :gateway_config_unreadable} = Classify.classify("blog.example.com", "", [])
  end

  test "with routes disabled, a missing base file is reject and no binary runs" do
    Process.put(:mjolnir_gateway_toml_path, "/tmp/mjolnir-no-such-gateway.toml")
    on_exit(fn -> Process.delete(:mjolnir_gateway_toml_path) end)
    assert {:ok, :reject} = Classify.for_host("blog.example.com")
  end
end
