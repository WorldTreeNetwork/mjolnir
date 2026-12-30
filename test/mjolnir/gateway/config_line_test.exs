defmodule Mjolnir.Gateway.ConfigLineTest do
  @moduledoc """
  Nothing in `lib/` parses the gateway's configuration language: TC8 and D1 of
  `remove-elixir-gateway-parser`.
  """

  use ExUnit.Case, async: true

  alias Mjolnir.Test.ConfigReaders

  # What is let off: these expressions in these functions, and nothing else in
  # their files or in the functions themselves.
  @id_read ~S|Regex.run(~r/^# mjolnir-publication: (\d+)\s*$/m, body)|
  @let_off for {path, functions} <- [
                 # The readers of the publication id, of node `mjolnir-08hs.7`.
                 {"lib/mjolnir/gateway/routes.ex", publication_current?: [content: [@id_read]]},
                 {"lib/mjolnir/gateway/publisher.ex", file_is_r?: [content: [@id_read]]},
                 # The process ids of the unit, from the kernel.
                 {"lib/mjolnir/gateway/serving.ex",
                  read_procs: [content: ["String.split(body)", "Integer.parse(part)"]]},
                 # The `[[cert]]` editor of the base file, of node `mjolnir-08hs.8`.
                 {"lib/mjolnir/gateway/certs.ex",
                  header_line?: [header: [~S|String.match?(line, ~r/^\s*\[/)|]],
                  chunk_type: [
                    header: [~S|Regex.run(~r/^\s*\[(\[?)\s*([A-Za-z0-9_.\-]+)\s*\]?\]/, first)|]
                  ],
                  chunk_get: [
                    key: [~S|Regex.run(~r/^\s*#{Regex.escape(key)}\s*=\s*"([^"]*)"/, line)|]
                  ],
                  replace_kv: [key: [~S|String.match?(&1, ~r/^\s*#{key}\s*=/)|]],
                  verify_wildcards: [
                    key: [~S|String.match?(&1, ~r/^\s*wildcard\s*=\s*false\s*$/)|]
                  ],
                  set_wildcard_false: [
                    key: [
                      ~S|String.match?(line, ~r/^\s*wildcard\s*=\s*true\s*$/)|,
                      ~S|String.match?(line, ~r/^\s*wildcard\s*=\s*false\s*$/)|,
                      ~S|String.match?(&1, ~r/^\s*wildcard\s*=/)|
                    ]
                  ],
                  quoted_suffix: [
                    key: [
                      ~S|String.match?(line, ~r/^\s*suffix\s*=/)|,
                      ~S|Regex.run(~r/^\s*suffix\s*=\s*"([^"]*)"/, line)|,
                      ~S|String.match?(line, ~r/^\s*suffix\s*=\s*"/)|
                    ]
                  ],
                  domains_form: [key: [~S|String.replace(line, ~r/^\s*domains\s*=\s*/, "")|]],
                  domains_key?: [key: [~S|String.match?(line, ~r/^\s*domains\s*=/)|]],
                  set_certificates_none: [
                    key: [
                      ~S|Regex.run(~r/^(\s*)suffix\s*=.*?(\r?)$/, line)|,
                      ~S<Regex.replace(~r/^(\s*certificates\s*=\s*)("[^"]*"|'[^']*')/, &1, ~S(\1"none"))>,
                      ~S|&1 =~ ~r/^\s*certificates\s*=/|
                    ]
                  ],
                  edit_owner: [
                    key: [
                      ~S|Regex.run(~r/\A(\s*domains\s*=\s*\[)(.*)\z/s, Enum.join(pin, "\n"))|
                    ]
                  ]}
               ],
               {function, kinds} <- functions,
               {what, calls} <- kinds,
               call <- calls,
               do: {path, function, what, call}

  defp gateway?(path), do: String.starts_with?(path, "lib/mjolnir/gateway/")

  defp parses(sources), do: ConfigReaders.find(sources, &gateway?/1) -- @let_off

  defp lib, do: for(path <- Path.wildcard("lib/**/*.ex"), do: {path, File.read!(path)})

  defp function(path, body), do: parses([{path, "defmodule M do\n#{body}\nend"}])

  test "nothing in lib/ is on the wrong side of the line" do
    assert parses(lib()) == []
  end

  test "each exception is still there to be excepted" do
    assert @let_off -- ConfigReaders.find(lib(), &gateway?/1) == []
  end

  test "a new parse beside one that is let off is found" do
    for {path, name, args, body} <- [
          {"certs.ex", "ensure", "host", ~S|String.split(host["backend"], ":")|},
          {"certs.ex", "header_line?", "line", ~S|String.split(line, "[[route]]")|},
          {"certs.ex", "chunk_get", "line", ~S|Regex.run(~r/^\s*backend\s*=/, line)|},
          {"serving.ex", "read_procs", "path", ~S|path \|> File.read!() \|> String.split("\n")|}
        ] do
      source = "def #{name}(#{args}), do: #{body}"
      assert [_ | _] = function("lib/mjolnir/gateway/" <> path, source)
    end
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
     def path(%{"backend" => "unix:" <> path}), do: path
     '''},
    {:backend,
     ~S'''
     def path(%{backend: "unix:" <> path}), do: path
     '''},
    {:backend,
     ~S'''
     def first(%{"backend" => <<first, _::binary>>}), do: first
     '''},
    {:backend,
     ~S'''
     def vm?(host), do: match?(%{"backend" => "10." <> _}, host)
     '''},
    {:backend,
     ~S'''
     def kind(host) do
       case host["backend"] do
         "10." <> _ -> :vm
         _ -> :other
       end
     end
     '''},
    {:backend,
     ~S'''
     def rest(host), do: tail(host["backend"])
     defp tail("10." <> rest), do: rest
     '''},
    {:backend,
     ~S'''
     def paths(hosts), do: for(%{"backend" => "unix:" <> path} <- hosts, do: path)
     '''},
    {:backend,
     ~S'''
     def path(%{endpoint: {:untyped, "unix:" <> path}}), do: path
     '''},
    {:backend,
     ~S'''
     def paths(hosts), do: Enum.map(hosts, fn %{"backend" => "unix:" <> path} -> path end)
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
           def row(ip, port), do: %{backend: ip <> ":" <> port, source: "x"}
           def unix?(%{"unix" => "/" <> _, "backend" => backend}), do: is_binary(backend)
           def row(ip, port), do: %{backend: ip <> ":" <> port, source: "x"}
           def unix?(%{"unix" => "/" <> _, "backend" => backend}), do: is_binary(backend)
           def same?(%{backend: backend}, ip, port), do: backend == "#{ip}:#{port}"
           def ours?(host, source), do: host["source"] == source
           def written?(path, toml), do: File.read(path) == {:ok, toml}
           def under?(fqdn, apex), do: String.ends_with?(fqdn, "." <> apex)
           def address(%{"ip" => ip}), do: :inet.parse_strict_address(String.to_charlist(ip))
           def requests(path), do: path |> File.read!() |> Jason.decode!()
           ''') == []
  end
end
