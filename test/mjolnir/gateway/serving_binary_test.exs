defmodule Mjolnir.Gateway.ServingBinaryTest do
  @moduledoc """
  Lines that need the gateway binary of this change. Excluded until
  `mix test --include gateway_binary`. They fail until that binary serves
  the socket; they are not a pass on a binary that has none.
  """

  use ExUnit.Case, async: false

  @moduletag :gateway_binary

  test "C6 an older gateway, with no runtime directory, confirms by the marker" do
    flunk("waiting for the gateway binary: no serving socket to refuse")
  end

  test "C6 off never connects when this change's socket is in place" do
    flunk("waiting for the gateway binary of this change")
  end

  test "C5a ordering through the controller sees g, then s, then above s" do
    flunk("waiting for the gateway binary: G2c sequence")
  end

  test "C5a strict comparison on the real binary does not confirm at s" do
    flunk("waiting for the gateway binary")
  end

  test "C5f the round-4 sequence on the real binary keeps the previous VM" do
    flunk("waiting for the gateway binary")
  end

  test "C5h a mixed configuration confirms as socket and a port-0 route keeps the VM" do
    flunk("waiting for the gateway binary")
  end
end
