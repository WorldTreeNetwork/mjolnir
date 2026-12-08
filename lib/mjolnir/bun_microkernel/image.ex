defmodule Mjolnir.BunMicrokernel.Image do
  @moduledoc """
  Packs a `bun-microkernel` pin's guest tree plus an app's files into an ext4
  root image for a Cloud Hypervisor pmem device.

  The tree is copied whole; the selected files land at `/app/<rel>`. The image is
  named by a SHA-256 over the pin name, the pin's guest.json bytes, and each
  selected file's relative path and bytes, so the same inputs reuse one file:
  `<image_dir>/<digest>.ext4`, mode 0444. `image_dir` is
  `:bun_microkernel_image_dir` (default `/var/lib/mjolnir/images/bun-microkernel`).

  The image is sparse, 4 KiB blocks, no journal (DAX), and its size is a multiple
  of 2 MiB as pmem requires. Packing runs as root in production so the tree stays
  root-owned inside the image.
  """

  alias Mjolnir.BunMicrokernel.Catalog

  @default_image_dir "/var/lib/mjolnir/images/bun-microkernel"
  @align 2 * 1024 * 1024
  @min_slack 64 * 1024 * 1024
  @digest_tag "mjolnir bun-microkernel image v1"

  @doc "Directory holding packed images."
  def image_dir(opts \\ []) do
    Keyword.get_lazy(opts, :image_dir, fn ->
      Application.get_env(:mjolnir, :bun_microkernel_image_dir, @default_image_dir)
    end)
  end

  @doc """
  Files to pack from `src_root`: the entry plus every file matching `globs`
  (relative to `src_root`, `**` recursive, `*`/`?` within a segment, `[...]`,
  `{a,b}`). A glob that names a directory takes the files under it. Returns
  relative paths, entry first, the rest sorted and deduplicated.

  Errors: `{:path_not_relative, p}` for an absolute or `..` entry/glob,
  `{:entry_missing, entry}`, `{:symlink_escape, rel}` for a selected symlink
  that resolves outside `src_root`, `{:src_root_missing, src_root}`.
  """
  def select(src_root, entry, globs) when is_binary(src_root) and is_binary(entry) do
    globs = List.wrap(globs)

    with :ok <- Catalog.validate_rel(entry),
         :ok <- validate_globs(globs),
         {:ok, real_root} <- real_root(src_root),
         :ok <- check_entry(src_root, real_root, entry),
         {:ok, matches} <- match_globs(src_root, real_root, globs) do
      rest =
        matches
        |> Enum.reject(&(&1 == entry))
        |> Enum.uniq()
        |> Enum.sort()

      {:ok, [entry | rest]}
    end
  end

  @doc """
  Pack `pin` (a map from `Catalog.resolve/3`) with the entry and globs from
  `src_root`. Options: `:image_dir`, `:mkfs` (path to mkfs.ext4).

  Returns `{:ok, %{path:, digest:, size:, entry:, files:, reused:}}`.
  """
  def pack(pin, src_root, entry, globs, opts \\ []) do
    dir = image_dir(opts)

    with {:ok, files} <- select(src_root, entry, globs),
         {:ok, guest_bytes} <- guest_bytes(pin),
         {:ok, digest} <- digest(pin.pin, guest_bytes, src_root, files) do
      path = Path.join(dir, digest <> ".ext4")
      result = %{path: path, digest: digest, entry: entry, files: files}

      case File.stat(path) do
        {:ok, %File.Stat{type: :regular, size: size}} ->
          {:ok, Map.merge(result, %{size: size, reused: true})}

        _ ->
          with {:ok, size} <- build(pin, src_root, files, dir, path, opts) do
            {:ok, Map.merge(result, %{size: size, reused: false})}
          end
      end
    end
  end

  @doc """
  The full kernel command line for a boot of this image: the pin's command line,
  `ip=` for the guest, `MJ_ENV=vsock` and `BUN_APP=/app/<entry>`. Delegates to
  `Mjolnir.BunMicrokernel.Boot.cmdline/4` so dry-run and boot agree.
  """
  def cmdline(pin, net_config, entry, dns) do
    Mjolnir.BunMicrokernel.Boot.cmdline(pin.cmdline, net_config, entry, dns)
  end

  @doc """
  Content digest (hex SHA-256) of a pin plus files, as used for the image name.
  """
  def digest(pin_name, guest_bytes, src_root, files) do
    init =
      :crypto.hash_init(:sha256)
      |> :crypto.hash_update(@digest_tag)
      |> update_field(pin_name)
      |> update_field(guest_bytes)

    Enum.reduce_while(files, {:ok, init}, fn rel, {:ok, ctx} ->
      case File.read(Path.join(src_root, rel)) do
        {:ok, bytes} -> {:cont, {:ok, ctx |> update_field(rel) |> update_field(bytes)}}
        {:error, reason} -> {:halt, {:error, {:read_failed, rel, reason}}}
      end
    end)
    |> case do
      {:ok, ctx} -> {:ok, ctx |> :crypto.hash_final() |> Base.encode16(case: :lower)}
      error -> error
    end
  end

  # --- packing -----------------------------------------------------------------

  defp guest_bytes(%{tree: tree}) do
    case File.read(tree <> ".guest.json") do
      {:ok, bytes} -> {:ok, bytes}
      {:error, reason} -> {:error, {:guest_json_unreadable, reason}}
    end
  end

  defp update_field(ctx, bytes) do
    ctx
    |> :crypto.hash_update(<<byte_size(bytes)::unsigned-big-64>>)
    |> :crypto.hash_update(bytes)
  end

  defp build(pin, src_root, files, dir, path, opts) do
    with {:ok, mkfs} <- find_mkfs(opts),
         :ok <- File.mkdir_p(dir) do
      token = Base.encode16(:crypto.strong_rand_bytes(6), case: :lower)
      stage = Path.join(dir, ".stage-" <> token)
      tmp = Path.join(dir, ".pack-" <> token <> ".ext4")

      try do
        with :ok <- stage_tree(pin.tree, stage),
             :ok <- stage_files(src_root, files, stage),
             size = image_size(stage),
             :ok <- allocate(tmp, size),
             :ok <- mkfs(mkfs, stage, tmp),
             :ok <- File.chmod(tmp, 0o444),
             :ok <- File.rename(tmp, path) do
          {:ok, size}
        end
      after
        File.rm_rf(stage)
        File.rm(tmp)
      end
    end
  end

  defp find_mkfs(opts) do
    candidates =
      [
        Keyword.get(opts, :mkfs),
        System.find_executable("mkfs.ext4"),
        "/usr/sbin/mkfs.ext4",
        "/sbin/mkfs.ext4"
      ]
      |> Enum.reject(&is_nil/1)

    case Enum.find(candidates, &File.exists?/1) do
      nil -> {:error, :mkfs_ext4_missing}
      path -> {:ok, path}
    end
  end

  defp stage_tree(tree, stage) do
    File.mkdir_p!(stage)

    case System.cmd("cp", ["-a", "--reflink=auto", tree <> "/.", stage], stderr_to_stdout: true) do
      {_, 0} -> :ok
      {out, code} -> {:error, {:stage_failed, code, String.trim(out)}}
    end
  end

  defp stage_files(src_root, files, stage) do
    app = Path.join(stage, "app")
    # The tree's /app may be read-only (mode 0555 in a read-only subvolume copy).
    File.mkdir_p(app)
    File.chmod(app, 0o755)

    Enum.reduce_while(files, :ok, fn rel, :ok ->
      dest = Path.join(app, rel)

      with :ok <- File.mkdir_p(Path.dirname(dest)),
           # File.cp follows symlinks, so the image holds the resolved bytes.
           :ok <- File.cp(Path.join(src_root, rel), dest),
           :ok <- File.chmod(dest, 0o644) do
        {:cont, :ok}
      else
        {:error, reason} -> {:halt, {:error, {:stage_failed, rel, reason}}}
      end
    end)
  end

  # Tree + files, plus 50% and at least 64 MiB of slack (the file is sparse),
  # rounded up to 2 MiB for pmem.
  defp image_size(stage) do
    used = tree_bytes(stage)
    raw = used + max(div(used, 2), @min_slack)
    div(raw + @align - 1, @align) * @align
  end

  defp tree_bytes(path) do
    case File.lstat(path) do
      {:ok, %File.Stat{type: :directory}} ->
        children =
          case File.ls(path) do
            {:ok, names} -> names
            _ -> []
          end

        4096 + Enum.reduce(children, 0, &(tree_bytes(Path.join(path, &1)) + &2))

      {:ok, %File.Stat{size: size}} ->
        div(size + 4095, 4096) * 4096 + 256

      _ ->
        0
    end
  end

  defp allocate(tmp, size) do
    with {:ok, io} <- :file.open(String.to_charlist(tmp), [:write, :raw, :binary]) do
      try do
        with {:ok, _} <- :file.position(io, size), do: :file.truncate(io)
      after
        :file.close(io)
      end
    end
  end

  defp mkfs(mkfs, stage, tmp) do
    args = [
      "-F",
      "-q",
      "-t",
      "ext4",
      "-b",
      "4096",
      "-m",
      "0",
      "-O",
      "^has_journal",
      "-E",
      "root_owner=0:0",
      "-d",
      stage,
      tmp
    ]

    case System.cmd(mkfs, args, stderr_to_stdout: true) do
      {_, 0} -> :ok
      {out, code} -> {:error, {:mkfs_failed, code, String.trim(out)}}
    end
  end

  # --- selection -----------------------------------------------------------------

  defp validate_globs(globs) do
    Enum.reduce_while(globs, :ok, fn
      glob, :ok when is_binary(glob) ->
        case Catalog.validate_rel(glob) do
          :ok -> {:cont, :ok}
          error -> {:halt, error}
        end

      glob, :ok ->
        {:halt, {:error, {:path_not_relative, glob}}}
    end)
  end

  defp real_root(src_root) do
    case realpath(src_root) do
      {:ok, real} ->
        if File.dir?(real), do: {:ok, real}, else: {:error, {:src_root_missing, src_root}}

      _ ->
        {:error, {:src_root_missing, src_root}}
    end
  end

  defp check_entry(src_root, real_root, entry) do
    path = Path.join(src_root, entry)

    case File.lstat(path) do
      {:ok, %File.Stat{type: :regular}} ->
        inside(real_root, path, entry)

      {:ok, %File.Stat{type: :symlink}} ->
        with :ok <- inside(real_root, path, entry) do
          if File.regular?(path), do: :ok, else: {:error, {:entry_missing, entry}}
        end

      _ ->
        {:error, {:entry_missing, entry}}
    end
  end

  # Every selected path, entry included, must resolve inside src_root. This also
  # catches a parent directory that is a symlink pointing out.
  defp inside(real_root, path, rel) do
    case realpath(path) do
      {:ok, real} ->
        if real == real_root or String.starts_with?(real, real_root <> "/"),
          do: :ok,
          else: {:error, {:symlink_escape, rel}}

      {:error, _} ->
        {:error, {:symlink_escape, rel}}
    end
  end

  defp match_globs(_src_root, _real_root, []), do: {:ok, []}

  defp match_globs(src_root, real_root, globs) do
    regexes = Enum.map(globs, &glob_regex/1)
    candidates = walk(src_root, "")

    candidates
    |> Enum.filter(fn rel -> Enum.any?(regexes, &matches_path_or_parent?(&1, rel)) end)
    |> Enum.reduce_while({:ok, []}, fn rel, {:ok, acc} ->
      path = Path.join(src_root, rel)

      case inside(real_root, path, rel) do
        :ok ->
          if File.regular?(path), do: {:cont, {:ok, [rel | acc]}}, else: {:cont, {:ok, acc}}

        error ->
          {:halt, error}
      end
    end)
  end

  defp matches_path_or_parent?(regex, rel) do
    parts = String.split(rel, "/")

    Enum.any?(1..length(parts), fn n ->
      Regex.match?(regex, parts |> Enum.take(n) |> Enum.join("/"))
    end)
  end

  # Relative paths of every non-directory entry below `dir`. Symlinked
  # directories are listed as entries, not descended.
  defp walk(root, rel) do
    dir = if rel == "", do: root, else: Path.join(root, rel)

    case File.ls(dir) do
      {:ok, names} ->
        Enum.flat_map(names, fn name ->
          child = if rel == "", do: name, else: rel <> "/" <> name

          case File.lstat(Path.join(root, child)) do
            {:ok, %File.Stat{type: :directory}} -> walk(root, child)
            {:ok, _} -> [child]
            _ -> []
          end
        end)

      _ ->
        []
    end
  end

  @doc false
  def glob_regex(glob) do
    body = glob |> String.trim_trailing("/") |> translate("", 0)
    Regex.compile!("\\A" <> body <> "\\z", "u")
  end

  defp translate("", acc, _depth), do: acc
  defp translate("**/" <> rest, acc, d), do: translate(rest, acc <> "(?:.*/)?", d)
  defp translate("**" <> rest, acc, d), do: translate(rest, acc <> ".*", d)
  defp translate("*" <> rest, acc, d), do: translate(rest, acc <> "[^/]*", d)
  defp translate("?" <> rest, acc, d), do: translate(rest, acc <> "[^/]", d)
  defp translate("{" <> rest, acc, d), do: translate(rest, acc <> "(?:", d + 1)
  defp translate("}" <> rest, acc, d) when d > 0, do: translate(rest, acc <> ")", d - 1)
  defp translate("," <> rest, acc, d) when d > 0, do: translate(rest, acc <> "|", d)

  defp translate("[" <> rest, acc, d) do
    case String.split(rest, "]", parts: 2) do
      [class, after_class] when class != "" ->
        class =
          class
          |> String.replace("\\", "\\\\")
          |> String.replace_prefix("!", "^")

        translate(after_class, acc <> "[" <> class <> "]", d)

      _ ->
        translate(rest, acc <> "\\[", d)
    end
  end

  defp translate(<<c::utf8, rest::binary>>, acc, d),
    do: translate(rest, acc <> Regex.escape(<<c::utf8>>), d)

  # Resolve every symlink in `path` (like realpath(3)); {:ok, abs} or {:error, _}.
  defp realpath(path), do: realpath(Path.expand(path), 0)

  defp realpath(_path, depth) when depth > 40, do: {:error, :eloop}

  defp realpath(path, depth) do
    ["/" | parts] = Path.split(path)

    Enum.reduce_while(parts, {:ok, "/"}, fn part, {:ok, cur} ->
      next = Path.join(cur, part)

      case File.lstat(next) do
        {:ok, %File.Stat{type: :symlink}} ->
          {:ok, target} = File.read_link(next)

          case realpath(Path.expand(target, cur), depth + 1) do
            {:ok, real} -> {:cont, {:ok, real}}
            error -> {:halt, error}
          end

        {:ok, _} ->
          {:cont, {:ok, next}}

        {:error, reason} ->
          {:halt, {:error, reason}}
      end
    end)
  end
end
