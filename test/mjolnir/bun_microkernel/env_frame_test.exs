defmodule Mjolnir.BunMicrokernel.EnvFrameTest do
  use ExUnit.Case, async: true

  alias Mjolnir.BunMicrokernel.EnvFrame

  test "the empty map is exactly 4d 4a 45 31 00 00 00 02 00 00" do
    assert {:ok, <<0x4D, 0x4A, 0x45, 0x31, 0, 0, 0, 2, 0, 0>>} = EnvFrame.encode(%{})
  end

  test "layout: magic, u32 body length including the u16 count, then pairs" do
    {:ok, frame} = EnvFrame.encode(%{"AB" => "xyz"})
    assert frame == "MJE1" <> <<2 + 6 + 2 + 3::32, 1::16, 2::16, 3::32>> <> "AB" <> "xyz"
  end

  test "values round-trip verbatim: empty, newlines, equals, UTF-8" do
    env = %{"EMPTY" => "", "NL" => "a\nb\r\n", "EQ" => "k=v=w", "U" => "héllo ✓", "_x9" => "1"}
    {:ok, frame} = EnvFrame.encode(env)
    assert {:ok, ^env} = EnvFrame.decode(frame)
  end

  test "pairs are sorted so a map has one frame" do
    assert EnvFrame.encode(%{"B" => "1", "A" => "2"}) ==
             EnvFrame.encode(Map.new([{"A", "2"}, {"B", "1"}]))
  end

  test "keys outside the grammar are refused, naming the key" do
    for bad <- ["", "1A", "A-B", "A B", "É", String.duplicate("A", 129)] do
      assert {:error, {:invalid_key, ^bad}} = EnvFrame.validate(%{bad => "v"})
    end

    assert :ok = EnvFrame.validate(%{String.duplicate("A", 128) => "v"})
  end

  test "reserved keys are refused" do
    for key <- ~w(BUN_APP PATH LD_PRELOAD LD_LIBRARY_PATH LD_AUDIT MJ_ENV) do
      assert {:error, {:reserved_key, ^key}} = EnvFrame.validate(%{key => "x"})
    end
  end

  test "values must be UTF-8 without NUL; the error never holds the value" do
    assert {:error, {:invalid_value, "K"}} = EnvFrame.validate(%{"K" => "a\0b"})
    assert {:error, {:invalid_value, "K"}} = EnvFrame.validate(%{"K" => <<0xFF, 0xFE>>})
    assert {:error, {:invalid_value, "K"}} = EnvFrame.validate(%{"K" => 5})
  end

  test "at most 128 pairs and a 65536-byte body" do
    many = Map.new(1..129, &{"K#{&1}", ""})
    assert {:error, {:too_many_pairs, 129}} = EnvFrame.validate(many)
    assert :ok = EnvFrame.validate(Map.new(1..128, &{"K#{&1}", ""}))

    big = %{"K" => String.duplicate("a", 65_536)}
    assert {:error, {:body_too_large, _}} = EnvFrame.validate(big)
    exact = %{"K" => String.duplicate("a", 65_536 - 2 - 6 - 1)}
    assert {:ok, frame} = EnvFrame.encode(exact)
    assert byte_size(frame) == 8 + 65_536
  end

  test "decode refuses short, trailing, duplicate and malformed frames" do
    {:ok, frame} = EnvFrame.encode(%{"A" => "1"})
    assert {:error, _} = EnvFrame.decode(binary_part(frame, 0, byte_size(frame) - 1))
    assert {:error, _} = EnvFrame.decode(frame <> "x")

    assert {:error, :bad_header} =
             EnvFrame.decode("MJE2" <> binary_part(frame, 4, byte_size(frame) - 4))

    dup =
      "MJE1" <>
        <<2 + 2 * 8::32, 2::16>> <> <<1::16, 1::32, "A", "1">> <> <<1::16, 1::32, "A", "2">>

    assert {:error, {:duplicate_key, "A"}} = EnvFrame.decode(dup)

    trailing_pair = "MJE1" <> <<2 + 8::32, 0::16>> <> <<1::16, 1::32, "A", "1">>
    assert {:error, :trailing_data} = EnvFrame.decode(trailing_pair)
  end
end
