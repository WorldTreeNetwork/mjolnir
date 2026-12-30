defmodule Mjolnir.Gateway.GatewayBinaryHelperTest do
  @moduledoc """
  Whether a run has the `:gateway_binary` tests: TC9 and D10 of
  `remove-elixir-gateway-parser`. `test/test_helper.exs` asks the same function.
  """

  use ExUnit.Case, async: true

  import ExUnit.CaptureIO

  alias Mjolnir.Test.GatewayBinary

  @built 1_700_000_000
  @build "cargo test --no-run"

  setup do
    dir = Path.join(System.tmp_dir!(), "mj-helper-#{Mjolnir.VmId.generate()}")
    on_exit(fn -> File.rm_rf!(dir) end)
    File.mkdir_p!(Path.join(dir, "src/deep"))
    for name <- ["src/main.rs", "src/deep/hooks.rs"], do: file!(dir, name, "", @built)
    file!(dir, "gateway", "\x7fELF\0MJOLNIR_TEST_PUBLISH_GATE\0", @built)
    {:ok, dir: dir}
  end

  defp file!(dir, name, text, time) do
    path = Path.join(dir, name)
    File.write!(path, text)
    File.touch!(path, time)
    path
  end

  defp excluded(dir, required) do
    opts = [bin: Path.join(dir, "gateway"), sources: Path.join(dir, "src"), required: required]
    test = self()
    line = capture_io(fn -> send(test, {:tags, GatewayBinary.excluded(opts)}) end)
    assert_received {:tags, tags}
    # One line, whatever it says.
    assert [line, ""] = String.split(line, "\n")
    {tags, line}
  end

  test "a fresh binary with the hooks: included, required or not", %{dir: dir} do
    for required <- [nil, "0", "1"] do
      assert {[], line} = excluded(dir, required)
      assert line =~ "included"
      assert line =~ Path.join(dir, "gateway")
    end
  end

  for {name, why} <- [
        absent: "does not exist",
        directory: "does not exist",
        stale: "is older than",
        no_hooks: "has no test hooks"
      ] do
    test "#{name}: excluded with the reason, and a failed run when required", %{dir: dir} do
      spoil(unquote(name), dir)

      for required <- [nil, "", "0"] do
        assert {[:gateway_binary], line} = excluded(dir, required)
        assert line =~ "excluded"
        assert line =~ unquote(why)
        assert line =~ @build
      end

      error = assert_raise Mix.Error, fn -> excluded(dir, "1") end
      assert error.message =~ "MJOLNIR_REQUIRE_GATEWAY_BINARY=1"
      assert error.message =~ unquote(why)
      assert error.message =~ @build
    end
  end

  test "the newest source is the one that counts, wherever it is", %{dir: dir} do
    path = file!(dir, "src/deep/hooks.rs", "", @built + 1)
    assert {[:gateway_binary], line} = excluded(dir, nil)
    assert line =~ path
  end

  # The binary is judged here once more, and what is asserted is what ExUnit was
  # configured with. `--exclude` on the command line may leave out the tests of a
  # usable binary. `--include` leaves the tag on the list of exclusions and wins.
  test "this run excludes the tag exactly when its binary cannot be used" do
    config = ExUnit.configuration()
    excluded? = :gateway_binary in config[:exclude]

    if asked?("--exclude"),
      do: assert(excluded?),
      else: assert(excluded? == not usable_here?())

    assert asked?("--include") == Enum.any?(config[:include], &tag?/1)
  end

  defp tag?({:gateway_binary, _}), do: true
  defp tag?(tag), do: tag == :gateway_binary

  defp asked?(option) do
    tag = ~r/\Agateway_binary(:|\z)/

    System.argv()
    |> Enum.flat_map(&String.split(&1, "=", parts: 2))
    |> Enum.chunk_every(2, 1, :discard)
    |> Enum.any?(fn [name, value] -> name == option and value =~ tag end)
  end

  defp usable_here? do
    target =
      with dir when dir in [nil, ""] <- System.get_env("CARGO_TARGET_DIR"), do: "native/target"

    bin = Path.join(target, "debug/mjolnir-gateway")

    with {:ok, %{mtime: built}} <- File.stat(bin, time: :posix) do
      sources = Path.wildcard("native/mjolnir_gateway/src/**/*.rs")
      assert sources != []

      Enum.all?(sources, &(File.stat!(&1, time: :posix).mtime <= built)) and
        File.read!(bin) =~ "MJOLNIR_TEST_PUBLISH_GATE"
    else
      _ -> false
    end
  end

  defp spoil(:absent, dir), do: File.rm!(Path.join(dir, "gateway"))

  defp spoil(:directory, dir) do
    spoil(:absent, dir)
    File.mkdir!(Path.join(dir, "gateway"))
  end

  defp spoil(:stale, dir), do: File.touch!(Path.join(dir, "gateway"), @built - 1)
  defp spoil(:no_hooks, dir), do: file!(dir, "gateway", "\x7fELF\0MJOLNIR_TEST_RELAY\0", @built)
end
