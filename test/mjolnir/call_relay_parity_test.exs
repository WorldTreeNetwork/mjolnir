defmodule Mjolnir.CallRelayParityTest do
  # Call delivery review 2026-12-26, finding 7. The page parses the relay list the controller
  # renders and refuses to run on any item its parser rejects, so the controller must refuse such
  # a list at startup. One vector file is run on both sides: here, and against the real
  # TypeScript parser in clients/call-crypto/relay-parity.test.ts.
  use ExUnit.Case, async: false

  alias Mjolnir.CallPage

  @vectors Path.expand("../../clients/call-crypto/relay-parity-vectors.json", __DIR__)
  @external_resource @vectors
  @cases @vectors |> File.read!() |> Jason.decode!() |> Map.fetch!("cases")

  defp controller(config) do
    case CallPage.parse_relays(config) do
      [] -> nil
      list -> list
    end
  end

  test "parse_relays/1 gives the recorded controller result for every case" do
    # The file itself: enough cases, none twice, and the two values the review reproduced.
    configs = Enum.map(@cases, & &1["config"])
    assert length(@cases) >= 40
    assert Enum.uniq(configs) == configs
    assert "https://999.999.999.999:443" in configs
    assert "https://127.1:443" in configs

    for c <- @cases do
      assert controller(c["config"]) == c["controller"], inspect(c["config"])
    end
  end

  test "the controller refuses everything the browser refuses" do
    for %{"browser" => nil} = c <- @cases do
      assert controller(c["config"]) == nil, inspect(c["config"])
    end
  end

  test "what the controller accepts, the browser accepts with the same list" do
    for c <- @cases, list = controller(c["config"]), list != nil do
      assert list == c["browser"], inspect(c["config"])
      # The page receives the list as render_shell/2 writes it. That rendering is a recorded
      # case's own input or parses to the same list.
      assert controller(Enum.join(list, " ")) == list
    end
  end

  describe "startup" do
    setup do
      keys = [:call_origin, :call_tls_ingress_socket, :call_relays]
      saved = Map.new(keys, &{&1, Application.get_env(:mjolnir, &1)})

      on_exit(fn ->
        for {k, v} <- saved do
          if v == nil,
            do: Application.delete_env(:mjolnir, k),
            else: Application.put_env(:mjolnir, k, v)
        end
      end)

      for k <- keys, do: Application.delete_env(:mjolnir, k)
      Application.put_env(:mjolnir, :call_origin, "https://call.example.test")
      :ok
    end

    test "require_relays!/0 raises for every list the browser refuses" do
      for %{"browser" => nil, "config" => config} <- @cases do
        Application.put_env(:mjolnir, :call_relays, config)
        assert_raise ArgumentError, fn -> CallPage.require_relays!() end
      end
    end

    test "the two reproduced values no longer pass" do
      for config <- ["https://999.999.999.999:443", "https://127.1:443"] do
        Application.put_env(:mjolnir, :call_relays, config)
        assert CallPage.relays() == []
        err = assert_raise ArgumentError, fn -> CallPage.require_relays!() end
        assert err.message =~ "MJOLNIR_CALL_RELAYS is invalid"
      end
    end
  end
end
