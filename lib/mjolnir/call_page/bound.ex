defmodule Mjolnir.CallPage.Bound do
  @moduledoc """
  Compile-bound call page bytes (C3 server review R3).

  `use Mjolnir.CallPage.Bound, dir: path` verifies the finalized page directory at COMPILE time
  with `Mjolnir.CallPage.load/1` (manifest schema, every listed file regular with its size and
  sha256, header policy) and embeds the result — build id, shell, every asset's bytes and the
  header policy — as literals in the compiled module. At runtime `page/0` returns those bytes:
  no manifest, no file and no path is consulted, so a later edit, substitution or symlink under
  the directory cannot change what is served. The page changes only with a new compile (a new
  release).

  An absent directory compiles to `{:error, :not_embedded}`. A PRESENT but invalid directory
  fails the compile, so a release cannot silently ship without its page.

  Recompilation: `__mix_recompile__?/0` compares a digest of the directory's manifest and file
  listing with the one taken at compile time.
  """

  defmacro __using__(opts) do
    dir = Keyword.fetch!(opts, :dir)

    quote bind_quoted: [dir: dir] do
      dir = Path.expand(dir)
      @bound_dir dir
      @external_resource Path.join(dir, "manifest.json")
      @bound_digest Mjolnir.CallPage.Bound.digest(dir)

      @bound_page (if File.exists?(Path.join(dir, "manifest.json")) do
                     case Mjolnir.CallPage.load(dir) do
                       {:ok, page} ->
                         page

                       {:error, reason} ->
                         raise CompileError,
                           description:
                             "call page at #{dir} is present but invalid (#{reason}); " <>
                               "stage a verified artifact or remove the directory"
                     end
                   end)

      for name <- Map.keys((@bound_page || %{assets: %{}}).assets) do
        @external_resource Path.join([dir, "assets", @bound_page.build_id, name])
      end

      @doc "The page embedded at compile time, or `{:error, :not_embedded}`."
      def page do
        case @bound_page do
          nil -> {:error, :not_embedded}
          page -> {:ok, page}
        end
      end

      @doc false
      def __mix_recompile__?, do: Mjolnir.CallPage.Bound.digest(@bound_dir) != @bound_digest
    end
  end

  @doc false
  # Manifest bytes plus the {path, size} listing: any staging change recompiles.
  def digest(dir) do
    manifest =
      case File.read(Path.join(dir, "manifest.json")) do
        {:ok, b} -> b
        _ -> :absent
      end

    listing =
      if File.dir?(dir),
        do:
          Path.wildcard(Path.join(dir, "**"), match_dot: true)
          |> Enum.sort()
          |> Enum.map(&{Path.relative_to(&1, dir), File.lstat!(&1).size}),
        else: []

    :crypto.hash(:sha256, :erlang.term_to_binary({manifest, listing}))
  end
end
