defmodule Mjolnir.CallIngressUnitFileTest do
  # Release-readiness audit G1: the documented call ingress socket path lies in a directory that the
  # shipped unit provides, and never under /run/mjolnir, which Postgres takes ownership of.
  # Behaviour under a real systemd: scripts/test-call-ingress-unit.sh (needs docker).
  use ExUnit.Case, async: true

  @root Path.expand("../..", __DIR__)
  @docs [
    "docs/runbooks/call-page-ingress.md",
    "openspec/changes/add-call-e2ee/spikes/c3-ingress/GATEWAY-UNIX.md"
  ]

  defp unit(key) do
    for line <- File.stream!(Path.join(@root, "systemd/mjolnir.service")),
        [^key, value] <- [String.split(String.trim(line), "=", parts: 2)],
        word <- String.split(value),
        do: word
  end

  test "the unit provides /run/mjolnir-call, private enough for custody" do
    assert "mjolnir-call" in unit("RuntimeDirectory")
    assert "mjolnir" in unit("RuntimeDirectory")
    # Custody accepts an existing directory with no group write and nothing for others.
    assert unit("RuntimeDirectoryMode") == ["0750"]
  end

  test "every documented ingress socket path is directly inside that directory" do
    for doc <- @docs do
      sockets = Regex.scan(~r"/run/[A-Za-z0-9_./-]+\.sock", File.read!(Path.join(@root, doc)))
      assert sockets != [], doc
      for [s] <- sockets, do: assert(Path.dirname(s) == "/run/mjolnir-call", "#{doc}: #{s}")
    end
  end
end
