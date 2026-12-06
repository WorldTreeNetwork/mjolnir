defmodule Mjolnir.CallPageHeadersTest do
  # C3 server/build review R6: CallPage.headers/1 against the shared vectors — the same file
  # clients/call-crypto/page/policy.mjs and scripts/check-page.py are checked against.
  use ExUnit.Case, async: true

  @vectors Path.expand("../../clients/call-crypto/page/headers-vectors.json", __DIR__)

  test "shared header-schema vectors" do
    vectors = @vectors |> File.read!() |> Jason.decode!()
    assert length(vectors) >= 30

    for v <- vectors do
      got =
        case Mjolnir.CallPage.headers(v["spec"]) do
          {:ok, _} -> "ok"
          {:error, e} -> Atom.to_string(e)
        end

      assert got == v["want"], v["name"]
    end
  end

  test "the shipped security-headers.json is valid" do
    spec = Mjolnir.CallPageFixture.policy_path() |> File.read!() |> Jason.decode!()
    assert {:ok, _} = Mjolnir.CallPage.headers(spec)
  end
end
