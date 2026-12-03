defmodule Mjolnir.BaseImages do
  @moduledoc """
  Read-only listing of `@base/` names.

  Declared v1 names are the closed catalog in ADR 0009. A pin produced by
  a declared alias (`<alias>-<rest>`) is `archived`. Any other directory
  under `@base/` is `unmanaged`. This module never deletes a subvolume.
  """

  @declared ~w(ubuntu-24.04 ci-ubuntu-24.04 buzz-agent arch)
  @default "ubuntu-24.04"

  @doc "Catalog v1 names, in display order."
  def declared, do: @declared

  @doc """
  Classify `present` directory names.

  Declared names are always returned, with `present: false` when the
  subvolume is missing. Extra names on disk follow, sorted.
  """
  def list(present) when is_list(present) do
    names =
      present
      |> Enum.map(&to_string/1)
      |> Enum.reject(&(&1 == ""))
      |> Enum.uniq()

    present_set = MapSet.new(names)

    declared =
      Enum.map(@declared, fn name ->
        entry(name, "declared", MapSet.member?(present_set, name))
      end)

    extras =
      names
      |> Enum.reject(&(&1 in @declared))
      |> Enum.sort()
      |> Enum.map(fn name ->
        status = if archived_pin?(name), do: "archived", else: "unmanaged"
        entry(name, status, true)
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

        {:ok, list(dirs)}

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

  defp entry(name, status, present) do
    %{
      name: name,
      status: status,
      present: present,
      default: name == @default
    }
  end
end
