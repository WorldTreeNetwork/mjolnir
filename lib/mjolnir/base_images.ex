defmodule Mjolnir.BaseImages do
  @moduledoc """
  Read-only listing of `@base/` names.

  Declared v1 names are the closed catalog in ADR 0009. A pin produced by
  a declared alias (`<alias>-<rest>`) is `archived`. Any other directory
  under `@base/` is `unmanaged`. This module never deletes a subvolume.

  Each entry carries its guest `kind` (`"linux"` unless a `guest.json` beside the
  tree says otherwise, see `Mjolnir.BunMicrokernel.Catalog`) and, for an alias
  that is a symlink to a pin, `target` (the pin name).
  """

  alias Mjolnir.BunMicrokernel.Catalog

  @declared ~w(ubuntu-24.04 ci-ubuntu-24.04 buzz-agent arch bun-microkernel)
  # Kind of a declared name when nothing on disk says otherwise.
  @declared_kinds %{"bun-microkernel" => "bun-microkernel"}
  @default "ubuntu-24.04"

  @doc "Catalog v1 names, in display order."
  def declared, do: @declared

  @doc """
  Classify `present` directory names.

  Declared names are always returned, with `present: false` when the
  subvolume is missing. Extra names on disk follow, sorted.

  `info` maps a name to `%{kind: String.t(), target: String.t() | nil}` read
  from disk; names without info get the declared kind (or `"linux"`).
  """
  def list(present, info \\ %{}) when is_list(present) do
    names =
      present
      |> Enum.map(&to_string/1)
      |> Enum.reject(&(&1 == ""))
      |> Enum.uniq()

    present_set = MapSet.new(names)

    declared =
      Enum.map(@declared, fn name ->
        entry(name, "declared", MapSet.member?(present_set, name), info)
      end)

    extras =
      names
      |> Enum.reject(&(&1 in @declared))
      |> Enum.sort()
      |> Enum.map(fn name ->
        status = if archived_pin?(name), do: "archived", else: "unmanaged"
        entry(name, status, true, info)
      end)

    declared ++ extras
  end

  @doc """
  List `@base/` under `root`, or under `:btrfs_root` when `root` is nil.

  A missing `@base/` directory is an empty host, not an error: the
  declared names come back with `present: false`.
  """
  def list_host(root \\ nil) do
    base = root || Application.get_env(:mjolnir, :btrfs_root)

    dir =
      case base do
        nil -> nil
        path -> Path.join(to_string(path), "@base")
      end

    case dir && File.ls(dir) do
      nil ->
        {:ok, list([])}

      {:ok, names} ->
        dirs =
          Enum.filter(names, fn name ->
            name != "" and not String.starts_with?(name, ".") and
              File.dir?(Path.join(dir, name))
          end)

        root = Path.dirname(dir)
        info = Map.new(dirs, &{&1, disk_info(&1, root)})
        {:ok, list(dirs, info)}

      {:error, :enoent} ->
        {:ok, list([])}

      {:error, reason} ->
        {:error, {:list_base_images_failed, reason}}
    end
  end

  @doc "True when `name` is a pin of a declared alias, not the alias itself."
  def archived_pin?(name) when is_binary(name) do
    Enum.any?(@declared, fn alias_name ->
      String.starts_with?(name, alias_name <> "-")
    end)
  end

  defp disk_info(name, root) do
    %{kind: Catalog.kind_string(name, root), target: Catalog.alias_target(name, root)}
  end

  defp entry(name, status, present, info) do
    disk = Map.get(info, name, %{})
    kind = disk[:kind] || declared_kind(name)

    %{
      name: name,
      status: status,
      present: present,
      default: name == @default,
      kind: kind,
      target: disk[:target]
    }
  end

  defp declared_kind(name) do
    case Map.fetch(@declared_kinds, name) do
      {:ok, kind} ->
        kind

      :error ->
        Enum.find_value(@declared_kinds, "linux", fn {alias_name, kind} ->
          if String.starts_with?(name, alias_name <> "-"), do: kind
        end)
    end
  end
end
