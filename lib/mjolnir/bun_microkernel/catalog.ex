defmodule Mjolnir.BunMicrokernel.Catalog do
  @moduledoc """
  Guest kind and pin resolution for `@base/` catalog entries.

  A catalog entry may declare its guest kind in `@base/<name>.guest.json`, a
  regular file beside the subvolume `@base/<name>/` (written by
  `scripts/build-bun-microkernel.sh`). An entry with no guest.json is kind
  `:linux`. The alias `@base/bun-microkernel` is a symlink to its current pin, and
  `@base/bun-microkernel.guest.json` a symlink to that pin's file.

  Pins are immutable. `resolve/3` turns a base (alias or pin) plus an optional
  `runtime = "bun@X.Y.Z"` into one pin, following the table in the change design:

    * alias, no runtime: the alias's current pin
    * alias, runtime: the newest pin built with exactly that Bun
    * pin, no runtime: that pin
    * pin, runtime: that pin, when its Bun matches

  `root` arguments are the btrfs root (the directory holding `@base/`); nil means
  `:btrfs_root` from the application environment.
  """

  @kind_name "bun-microkernel"

  @type pin :: %{
          alias: String.t() | nil,
          pin: String.t(),
          bun_version: String.t(),
          cmdline: String.t(),
          kernel_sha256: String.t() | nil,
          tree: String.t(),
          guest: map()
        }

  @doc "Directory holding the catalog (`<root>/@base`)."
  def base_dir(root \\ nil) do
    root = root || Application.get_env(:mjolnir, :btrfs_root, "/var/lib/mjolnir/btrfs")
    Path.join(to_string(root), "@base")
  end

  @doc """
  Guest kind of `base`: `{:ok, :linux | :bun_microkernel}`.

  No guest.json means `:linux`, but only when `@base/<base>` exists.
  """
  def kind(base, root \\ nil) do
    with :ok <- valid_name(base) do
      dir = base_dir(root)

      case read_guest(dir, base) do
        {:ok, guest} ->
          guest_kind(base, guest)

        :none ->
          if File.dir?(Path.join(dir, base)),
            do: {:ok, :linux},
            else: {:error, {:base_not_in_catalog, base}}

        {:error, reason} ->
          {:error, {:invalid_guest_json, base, reason}}
      end
    end
  end

  @doc """
  Kind as the string written in guest.json and API responses (`"linux"` when
  there is none). Used by the base-image listing.
  """
  def kind_string(base, root \\ nil) do
    case kind(base, root) do
      {:ok, :bun_microkernel} -> @kind_name
      {:ok, :linux} -> "linux"
      _ -> nil
    end
  end

  @doc """
  Resolve `base` and `runtime` (nil or `"bun@X.Y.Z"`) to one pin.

  Errors: `{:base_not_in_catalog, base}`, `{:guest_kind_mismatch, base, kind}`,
  `{:runtime_not_exact, runtime}`, `{:bun_version_unavailable, want, have}`,
  `{:runtime_pin_mismatch, want, pin_version}`, `{:invalid_guest_json, base, why}`.
  """
  def resolve(base, runtime, root \\ nil) do
    dir = base_dir(root)

    with {:ok, kind} <- kind(base, root),
         :ok <- require_kind(base, kind),
         {:ok, want} <- parse_runtime(runtime) do
      if alias?(dir, base) do
        resolve_alias(dir, base, want, root)
      else
        resolve_pin(dir, base, want)
      end
    end
  end

  @doc "Every complete `bun-microkernel` pin, newest first (`built_at`, then name)."
  def pins(root \\ nil) do
    dir = base_dir(root)

    case File.ls(dir) do
      {:ok, names} ->
        names
        |> Enum.filter(&String.ends_with?(&1, ".guest.json"))
        |> Enum.map(&String.replace_suffix(&1, ".guest.json", ""))
        |> Enum.reject(&(String.starts_with?(&1, ".") or alias?(dir, &1)))
        |> Enum.flat_map(fn name ->
          with :ok <- valid_name(name),
               {:ok, guest} <- read_guest(dir, name),
               {:ok, :bun_microkernel} <- guest_kind(name, guest),
               true <- File.dir?(Path.join(dir, name)),
               {:ok, pin} <- pin_map(dir, name, guest) do
            [pin]
          else
            _ -> []
          end
        end)
        |> Enum.sort_by(&{&1.guest["built_at"] || "", &1.pin}, :desc)

      {:error, _} ->
        []
    end
  end

  @doc """
  Alias target (pin name) when `@base/<name>` is a symlink, else nil.
  """
  def alias_target(name, root \\ nil) do
    path = Path.join(base_dir(root), name)

    case File.read_link(path) do
      {:ok, target} -> Path.basename(target)
      {:error, _} -> nil
    end
  end

  @doc """
  Parse a start command. Accepts exactly `bun <file>` and `bun run <file>`;
  returns the entry relative to `/app` (a leading `./` is dropped).
  """
  def parse_command(cmd) when is_binary(cmd) do
    words = String.split(cmd)

    file =
      case words do
        ["bun", "run", file] -> file
        ["bun", file] when file != "run" -> file
        _ -> nil
      end

    with file when is_binary(file) <- file,
         false <- String.starts_with?(file, "-"),
         entry = strip_dot(file),
         :ok <- validate_rel(entry) do
      {:ok, entry}
    else
      _ -> {:error, {:command_not_bun, cmd}}
    end
  end

  def parse_command(cmd), do: {:error, {:command_not_bun, cmd}}

  @doc """
  `:ok` when `path` is a non-empty relative path with no `..` segment and no NUL.
  """
  def validate_rel(path) when is_binary(path) do
    cond do
      path == "" -> {:error, {:path_not_relative, path}}
      String.contains?(path, <<0>>) -> {:error, {:path_not_relative, path}}
      not String.valid?(path) -> {:error, {:path_not_relative, path}}
      String.starts_with?(path, "/") -> {:error, {:path_not_relative, path}}
      ".." in String.split(path, "/") -> {:error, {:path_not_relative, path}}
      true -> :ok
    end
  end

  def validate_rel(path), do: {:error, {:path_not_relative, path}}

  @doc false
  # {:ok, map} | :none | {:error, reason}. Follows the alias's guest.json symlink.
  def read_guest(dir, name) do
    path = Path.join(dir, name <> ".guest.json")

    case File.read(path) do
      {:ok, bytes} ->
        case Jason.decode(bytes) do
          {:ok, %{} = guest} -> {:ok, guest}
          {:ok, _} -> {:error, :not_an_object}
          {:error, _} -> {:error, :invalid_json}
        end

      {:error, :enoent} ->
        :none

      {:error, reason} ->
        {:error, reason}
    end
  end

  # --- internals -------------------------------------------------------------

  defp resolve_alias(dir, base, nil, _root) do
    case alias_target(base, Path.dirname(dir)) do
      nil ->
        {:error, {:base_not_in_catalog, base}}

      pin_name ->
        with {:ok, guest} <- read_pin_guest(dir, pin_name),
             {:ok, pin} <- pin_map(dir, pin_name, guest) do
          {:ok, %{pin | alias: base}}
        end
    end
  end

  defp resolve_alias(_dir, base, want, root) do
    all = pins(root)

    case Enum.find(all, &(&1.bun_version == want)) do
      nil ->
        have = all |> Enum.map(& &1.bun_version) |> Enum.uniq() |> sort_versions()
        {:error, {:bun_version_unavailable, want, have}}

      pin ->
        {:ok, %{pin | alias: base}}
    end
  end

  defp resolve_pin(dir, base, want) do
    with {:ok, guest} <- read_pin_guest(dir, base),
         {:ok, pin} <- pin_map(dir, base, guest) do
      if want == nil or want == pin.bun_version do
        {:ok, pin}
      else
        {:error, {:runtime_pin_mismatch, want, pin.bun_version}}
      end
    end
  end

  defp read_pin_guest(dir, name) do
    case read_guest(dir, name) do
      {:ok, guest} -> {:ok, guest}
      :none -> {:error, {:base_not_in_catalog, name}}
      {:error, reason} -> {:error, {:invalid_guest_json, name, reason}}
    end
  end

  defp pin_map(dir, name, guest) do
    tree = Path.join(dir, name)

    with version when is_binary(version) <- guest["bun_version"],
         {:ok, cmdline, digest} <- kernel_settings(guest),
         true <- File.dir?(tree) do
      {:ok,
       %{
         alias: nil,
         pin: name,
         bun_version: version,
         cmdline: cmdline,
         kernel_sha256: digest,
         tree: tree,
         guest: guest
       }}
    else
      false -> {:error, {:base_not_in_catalog, name}}
      _ -> {:error, {:invalid_guest_json, name, :missing_fields}}
    end
  end

  defp kernel_settings(%{"format" => 2, "kernel_manifest" => manifest}) do
    with %{
           "kernel" => %{"file" => "vmlinux-min", "format" => "elf-pvh", "sha256" => sha},
           "cmdline" => %{"pmem" => line},
           "initcall_blacklist" => blacklist
         } <- manifest,
         true <- is_binary(line) and is_binary(blacklist) and is_binary(sha),
         true <- Regex.match?(~r/\A[a-f0-9]{64}\z/, sha) do
      cmdline = if blacklist == "", do: line, else: line <> " initcall_blacklist=" <> blacklist
      {:ok, cmdline, sha}
    else
      _ -> :invalid
    end
  end

  defp kernel_settings(%{"cmdline" => line} = guest) when is_binary(line) do
    if Map.get(guest, "format", 1) == 1 and not Map.has_key?(guest, "kernel_manifest"),
      do: {:ok, line, nil},
      else: :invalid
  end

  defp kernel_settings(_), do: :invalid

  defp guest_kind(_base, %{"kind" => @kind_name}), do: {:ok, :bun_microkernel}
  defp guest_kind(_base, %{"kind" => "linux"}), do: {:ok, :linux}

  defp guest_kind(base, %{"kind" => other}),
    do: {:error, {:invalid_guest_json, base, {:unknown_kind, other}}}

  defp guest_kind(base, _), do: {:error, {:invalid_guest_json, base, :missing_kind}}

  defp require_kind(_base, :bun_microkernel), do: :ok
  defp require_kind(base, kind), do: {:error, {:guest_kind_mismatch, base, kind}}

  defp parse_runtime(nil), do: {:ok, nil}

  defp parse_runtime("bun@" <> version = runtime) do
    if Regex.match?(~r/\A\d+\.\d+\.\d+\z/, version),
      do: {:ok, version},
      else: {:error, {:runtime_not_exact, runtime}}
  end

  defp parse_runtime(runtime), do: {:error, {:runtime_not_exact, runtime}}

  defp alias?(dir, name) do
    match?({:ok, %File.Stat{type: :symlink}}, File.lstat(Path.join(dir, name)))
  end

  defp valid_name(name) when is_binary(name) do
    if name != "" and name not in [".", ".."] and not String.contains?(name, ["/", <<0>>]),
      do: :ok,
      else: {:error, {:base_not_in_catalog, name}}
  end

  defp valid_name(name), do: {:error, {:base_not_in_catalog, name}}

  defp strip_dot("./" <> rest), do: strip_dot(rest)
  defp strip_dot(path), do: path

  defp sort_versions(versions) do
    Enum.sort_by(
      versions,
      fn v ->
        case Version.parse(v) do
          {:ok, parsed} -> {0, parsed}
          :error -> {1, v}
        end
      end,
      fn
        {0, a}, {0, b} -> Version.compare(a, b) != :gt
        a, b -> a <= b
      end
    )
  end
end
