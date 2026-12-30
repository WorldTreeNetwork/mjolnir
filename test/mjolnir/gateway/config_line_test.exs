defmodule Mjolnir.Gateway.ConfigLineTest do
  @moduledoc """
  Nothing in `lib/` parses the gateway's configuration language: TC8 and D1 of
  `remove-elixir-gateway-parser`.
  """

  use ExUnit.Case, async: true

  alias Mjolnir.Test.ConfigReaders

  # The `[[cert]]` editor of the base file, which node `mjolnir-08hs.8` owns.
  @editor "lib/mjolnir/gateway/certs.ex"

  # The readers of the publication id, which node `mjolnir-08hs.7` owns. It is the
  # one pattern that they may apply, and nothing else in their files is let off.
  @id_readers [
    {"lib/mjolnir/gateway/routes.ex", :publication_current?},
    {"lib/mjolnir/gateway/publisher.ex", :file_is_r?}
  ]
  @id_read ~S|Regex.run(~r/^# mjolnir-publication: (\d+)\s*$/m, body)|

  # Files that are not the gateway's configuration.
  @other_files [
    # The process ids of the unit, from the kernel.
    {"lib/mjolnir/gateway/serving.ex", :read_procs}
  ]

  defp gateway?(path), do: String.starts_with?(path, "lib/mjolnir/gateway/")

  defp parses(sources) do
    sources
    |> ConfigReaders.find(&gateway?/1)
    |> Enum.reject(fn {path, function, what, call} ->
      path == @editor or
        ({path, function} in @id_readers and what == :content and call == @id_read) or
        ({path, function} in @other_files and what == :content)
    end)
  end

  defp lib, do: for(path <- Path.wildcard("lib/**/*.ex"), do: {path, File.read!(path)})

  defp function(path, body), do: parses([{path, "defmodule M do\n#{body}\nend"}])

  test "nothing in lib/ is on the wrong side of the line" do
    assert parses(lib()) == []
  end

  test "each exception is still there to be excepted" do
    found = ConfigReaders.find(lib(), &gateway?/1)

    for {path, function} <- @id_readers do
      assert [{_, _, :content, @id_read}] =
               Enum.filter(found, &match?({^path, ^function, _, _}, &1))
    end

    for {path, function} <- @other_files do
      assert Enum.any?(found, &match?({^path, ^function, :content, _}, &1))
    end

    assert Enum.any?(found, &match?({@editor, _, _, _}, &1))
  end

  test "what was deleted is named nowhere" do
    named =
      for {path, text} <- lib(),
          text =~ ~r/\b(parse_backend|normalize_addr|Classify\.classify)\b/,
          do: path

    assert named == []
    assert Mjolnir.Gateway.Classify.module_info(:exports) |> Keyword.get_values(:classify) == []
  end

  test "the id read is let off, and a split in the same function is not" do
    body = fn more ->
      """
      def publication_current?(body, expected) do
        #{more}
        case Regex.run(~r/^# mjolnir-publication: (\\d+)\\s*$/m, body) do
          [_, id] -> id >= expected
          _ -> false
        end
      end

      def current(path, id) do
        with {:ok, body} <- File.read(path), do: publication_current?(body, id)
      end
      """
    end

    path = "lib/mjolnir/gateway/routes.ex"
    assert function(path, body.("")) == []

    assert [_ | _] = found = function(path, body.(~s|String.split(body, "[[route]]")|))
    assert Enum.all?(found, &(elem(&1, 3) == ~s|String.split(body, "[[route]]")|))
    # Also where the pattern alone does not say it.
    assert [{_, _, :content, _}] = function(path, body.(~s|String.split(body, "\\n")|))
    # The id read is let off in its two functions only.
    elsewhere = String.replace(body.(""), "publication_current?", "other?")
    assert [{_, :other?, :content, @id_read}] = function(path, elsewhere)
  end

  # Each is a reader that this repository had, or the same thing in another form.
  @wrong [
    {:key,
     ~S'''
     defp capture(block, key) do
       Regex.run(~r/^\s*#{key}\s*=\s*"([^"]*)"/m, block)
     end
     '''},
    {:header,
     ~S'''
     defp header?(line), do: String.match?(line, ~r/^\s*\[/)
     '''},
    {:header,
     ~S'''
     defp type(first), do: Regex.run(~r/^\s*\[(\[?)\s*([A-Za-z0-9_.\-]+)\s*\]?\]/, first)
     '''},
    {:header,
     ~S'''
     defp routes(text), do: text |> String.split("[[route]]") |> Enum.drop(1)
     '''},
    {:key,
     ~S'''
     defp apex(text), do: Regex.scan(~r/apex\s*=\s*"(.*)"/, text)
     '''},
    {:key,
     ~S'''
     defp apex?(line), do: String.starts_with?(line, "subdomain = ")
     '''},
    {:backend,
     ~S'''
     defp parse(backend) do
       trimmed = String.trim(backend)
       if String.starts_with?(trimmed, "unix:"), do: :unix, else: tcp(trimmed)
     end
     '''},
    {:backend,
     ~S'''
     def port(host), do: host["backend"] |> String.split(":") |> List.last()
     '''},
    {:backend,
     ~S'''
     def port(host), do: split(host["backend"])
     defp split(text), do: :binary.split(text, ":")
     '''},
    {:backend,
     ~S'''
     def ip(%{"backend" => text}) do
       [ip, _] = Regex.run(~r/(.*):(.*)/, text)
       ip
     end
     '''},
    {:backend,
     ~S'''
     def ip(row), do: :inet.parse_address(to_charlist(row.backend))
     '''},
    {:backend,
     ~S'''
     def unix?(%{endpoint: {:untyped, text}}), do: text =~ "unix"
     '''},
    {:backend,
     ~S'''
     def path("unix:" <> path = backend), do: {path, backend}
     '''},
    {:backend,
     ~S'''
     def parts(hosts), do: Enum.map(hosts, fn %{"backend" => b} -> String.split(b, ":") end)
     '''}
  ]

  for {{what, source}, n} <- Enum.with_index(@wrong) do
    test "found anywhere in lib/, #{what} #{n}" do
      found = function("lib/mjolnir/deploy/x.ex", unquote(source))
      assert Enum.any?(found, &(elem(&1, 2) == unquote(what))), inspect(found)
    end
  end

  test "any parse of a file's content is found in the gateway's modules" do
    for body <- [
          ~S'''
          def keys(path) do
            case File.read(path) do
              {:ok, body} -> body |> String.split("\n") |> Enum.map(&String.split(&1, "x"))
              _ -> []
            end
          end
          ''',
          ~S'''
          def keys(path), do: path |> File.read!() |> lines()
          defp lines(text), do: Enum.filter(text, fn line -> line =~ "x" end)
          ''',
          ~S'''
          def keys(path), do: path |> File.stream!() |> Enum.filter(&String.contains?(&1, "x"))
          ''',
          ~S'''
          def keys(path) do
            with {:ok, text} <- File.read(path), do: Toml.decode(text)
          end
          '''
        ] do
      assert [_ | _] = found = function("lib/mjolnir/gateway/x.ex", body)
      assert Enum.all?(found, &(elem(&1, 2) == :content))
      assert function("lib/mjolnir/deploy/x.ex", body) == []
    end
  end

  test "what D1 allows is not found" do
    assert function("lib/mjolnir/gateway/x.ex", ~S'''
           def render(r), do: """
           [[route]]
           apex      = "#{r.apex}"
           backend   = "#{r.address}:#{r.port}"
           """

           def present?(host), do: is_binary(host["backend"]) and host["backend"] != ""
           def same?(%{backend: backend}, ip, port), do: backend == "#{ip}:#{port}"
           def ours?(host, source), do: host["source"] == source
           def written?(path, toml), do: File.read(path) == {:ok, toml}
           def under?(fqdn, apex), do: String.ends_with?(fqdn, "." <> apex)
           def address(%{"ip" => ip}), do: :inet.parse_strict_address(String.to_charlist(ip))
           def requests(path), do: path |> File.read!() |> Jason.decode!()
           ''') == []
  end
end
