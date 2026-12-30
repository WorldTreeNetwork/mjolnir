defmodule Mjolnir.Gateway.ClassifyTest do
  use ExUnit.Case, async: false

  alias Mjolnir.Gateway.Classify

  @host "blog.example.com"

  test "for_host asks the injected classifier and hands on its answer" do
    Process.put(:mjolnir_gateway_classify, fn host -> {:asked, host} end)
    assert Classify.for_host(@host) == {:asked, @host}
  end

  # What a binary that ran would leave behind is a file.
  defp stand!(routes_enabled) do
    dir = Path.join(System.tmp_dir!(), "mj-classify-#{Mjolnir.VmId.generate()}")
    File.mkdir_p!(dir)
    bin = Path.join(dir, "gateway")
    File.write!(bin, ~s(#!/bin/sh\ntouch "#{dir}/ran"\necho local\n))
    File.chmod!(bin, 0o755)

    before =
      for {key, value} <- [gateway_routes_enabled: routes_enabled, gateway_bin: bin] do
        was = Application.fetch_env(:mjolnir, key)
        Application.put_env(:mjolnir, key, value)
        {key, was}
      end

    on_exit(fn ->
      for {key, was} <- before do
        case was do
          {:ok, value} -> Application.put_env(:mjolnir, key, value)
          :error -> Application.delete_env(:mjolnir, key)
        end
      end

      File.rm_rf!(dir)
    end)

    Path.join(dir, "ran")
  end

  test "without a gateway there is no class, and no process is started [TC6]" do
    ran = stand!(false)
    assert Classify.for_host(@host) == {:error, :gateway_config_unreadable}
    refute File.exists?(ran)
  end

  test "with a gateway the binary is asked [TC6]" do
    ran = stand!(true)
    assert Classify.for_host(@host) == {:ok, :local}
    assert File.exists?(ran)
  end
end
