[staged, tar] = System.argv()
Code.compile_quoted(quote do
  defmodule PackagedProbe do
    use Mjolnir.CallPage.Bound, dir: unquote(staged)
  end
end)
{:ok, page} = PackagedProbe.page()
{:ok, members} = :erl_tar.extract(String.to_charlist(tar), [:memory])
files = Map.new(members, fn {n, b} -> {List.to_string(n), b} end)
m = Jason.decode!(files["manifest.json"])
true = page.build_id == m["build_id"]
true = page.shell == files["index.html"]
for a <- m["assets"] do
  {bytes, type} = page.assets[a["name"]]
  true = bytes == files["assets/#{m["build_id"]}/#{a["name"]}"]
  true = type == a["type"]
end
true = map_size(page.assets) == length(m["assets"])
IO.puts("packaged: build #{page.build_id}, shell + #{map_size(page.assets)} assets embedded byte-identical to the archive members")
