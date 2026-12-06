Code.compiler_options(ignore_module_conflict: true)
for f <- ["lib/mjolnir/call_page.ex", "lib/mjolnir/call_page/bound.ex", "test/support/call_page_fixture.ex"], do: Code.compile_file(f)
root = Path.join(System.tmp_dir!(), "review-bound-#{System.unique_integer([:positive])}")
dir = Path.join(root, "page")
try do
  Mjolnir.CallPageFixture.write!(dir)
  File.rename!(Path.join(dir, "assets"), Path.join(root, "moved"))
  File.ln_s!(Path.join(root, "moved"), Path.join(dir, "assets"))
  Code.compile_quoted(quote do
    defmodule ReviewSymlinkBound do
      use Mjolnir.CallPage.Bound, dir: unquote(dir)
    end
  end)
  {:ok, page} = ReviewSymlinkBound.page()
  IO.puts("precompile assets-parent symlink accepted, #{map_size(page.assets)} assets embedded")
after
  File.rm_rf!(root)
end
