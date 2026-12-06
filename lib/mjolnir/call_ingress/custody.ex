defmodule Mjolnir.CallIngress.Custody do
  @moduledoc """
  Socket custody for the call ingress listener (advise d29b586e §5).

  Order, which is the guarantee:

    1. `prepare/1` (before bind): every ancestor of the directory is a real directory (never a
       symlink) owned by root or `owner`, and not group/world writable unless sticky. The
       dedicated directory is created, or must already be a real directory owned by `owner`
       with no group write and no access for others; it is then locked to 0700, so no client
       can reach anything inside it. An entry at the socket path must be a socket owned by
       `owner` that refuses connections (stale): it is unlinked only if its inode is unchanged.
       A live listener, a foreign socket, a symlink, a file or a directory there fails closed.
    2. Bandit binds inside the 0700 directory.
    3. `seal/1` (after bind): the socket becomes owner:group 0660, then the directory becomes
       owner:group 0750, each verified by lstat. Only then can the gateway group traverse and
       connect; it never gets directory write. Any failure fails the start, so the supervisor
       stops the listener while the directory is still 0700.
    4. `release/2` (shutdown): unlinks the socket path only while it is still the inode that
       `seal/1` recorded. A replaced endpoint is left alone.

  Nothing here calls `File.rm` on a path it has not just proven to be its own stale socket.
  """

  import Bitwise
  alias Mjolnir.CallIngress.Config

  @s_ifmt 0o170000
  @s_ifsock 0o140000

  @spec prepare(Config.t()) :: :ok | {:error, term()}
  def prepare(%Config{} = c) do
    with :ok <- ancestors(c),
         :ok <- directory(c),
         :ok <- chmod(c.dir, 0o700) do
      entry(c)
    end
  end

  @spec seal(Config.t()) :: {:ok, non_neg_integer()} | {:error, term()}
  def seal(%Config{} = c) do
    with {:ok, st} <- lstat(c.path),
         true <- socket?(st) || {:error, :socket_missing},
         :ok <- chown(c.path, c.owner, c.group),
         :ok <- chmod(c.path, 0o660),
         {:ok, st} <- lstat(c.path),
         true <- (socket?(st) and owned?(st, c, 0o660)) || {:error, :socket_perms},
         :ok <- chown(c.dir, c.owner, c.group),
         :ok <- chmod(c.dir, 0o750),
         {:ok, d} <- lstat(c.dir),
         true <- (d.type == :directory and owned?(d, c, 0o750)) || {:error, :dir_perms} do
      {:ok, st.inode}
    end
  end

  @spec release(Config.t(), non_neg_integer() | nil) :: :ok
  def release(%Config{path: path}, inode) when is_integer(inode) do
    case lstat(path) do
      {:ok, %{inode: ^inode} = st} -> if socket?(st), do: _ = File.rm(path)
      _ -> :ok
    end

    :ok
  end

  def release(_, _), do: :ok

  # ── steps ──────────────────────────────────────────────────────────────────────────────

  defp ancestors(%Config{dir: dir, owner: owner}) do
    dir
    |> Path.dirname()
    |> prefixes()
    |> Enum.reduce_while(:ok, fn p, :ok ->
      case lstat(p) do
        {:ok, %{type: :directory, uid: uid, mode: m}}
        when uid in [0, owner] and ((m &&& 0o022) == 0 or (m &&& 0o1000) != 0) ->
          {:cont, :ok}

        {:ok, _} ->
          {:halt, {:error, {:untrusted_ancestor, p}}}

        {:error, r} ->
          {:halt, {:error, {:ancestor, p, r}}}
      end
    end)
  end

  defp prefixes(path) do
    path
    |> Path.split()
    |> Enum.scan(&Path.join(&2, &1))
  end

  defp directory(%Config{dir: dir, owner: owner}) do
    case lstat(dir) do
      {:error, :enoent} ->
        # Only the leaf: its parents must already be trusted. Created 0700 before anything else.
        with :ok <- mkdir(dir),
             :ok <- chmod(dir, 0o700),
             {:ok, %{type: :directory, uid: ^owner}} <- lstat(dir) do
          :ok
        else
          {:ok, _} -> {:error, :dir_owner}
          e -> e
        end

      {:ok, %{type: :directory, uid: ^owner, mode: m}} when (m &&& 0o027) == 0 ->
        :ok

      {:ok, _} ->
        {:error, :dir_unsafe}

      e ->
        e
    end
  end

  defp entry(%Config{path: path, owner: owner}) do
    case lstat(path) do
      {:error, :enoent} ->
        :ok

      {:ok, %{uid: ^owner, inode: inode} = st} ->
        if socket?(st), do: reclaim(path, inode), else: {:error, :socket_path_conflict}

      {:ok, st} ->
        if socket?(st), do: {:error, :socket_foreign}, else: {:error, :socket_path_conflict}

      e ->
        e
    end
  end

  # Our own socket in our locked directory: unlink only if nothing listens and it is unchanged.
  defp reclaim(path, inode) do
    case :gen_tcp.connect({:local, path}, 0, [:binary, active: false], 500) do
      {:ok, s} ->
        :gen_tcp.close(s)
        {:error, :socket_live}

      {:error, :econnrefused} ->
        case lstat(path) do
          {:ok, %{inode: ^inode} = st} ->
            if socket?(st), do: rm(path), else: {:error, :socket_path_conflict}

          _ ->
            {:error, :socket_changed}
        end

      {:error, r} ->
        {:error, {:socket_probe, r}}
    end
  end

  # ── primitives ─────────────────────────────────────────────────────────────────────────

  defp socket?(%File.Stat{type: :other, mode: m}), do: (m &&& @s_ifmt) == @s_ifsock
  defp socket?(_), do: false

  defp owned?(st, c, mode),
    do: st.uid == c.owner and st.gid == c.group and (st.mode &&& 0o7777) == mode

  defp lstat(p), do: File.lstat(p)
  defp mkdir(p), do: tag(File.mkdir(p), :mkdir)
  defp rm(p), do: tag(File.rm(p), :unlink)
  defp chmod(p, m), do: tag(File.chmod(p, m), :chmod)

  defp chown(p, uid, gid) do
    with :ok <- tag(File.chown(p, uid), :chown), do: tag(File.chgrp(p, gid), :chgrp)
  end

  defp tag(:ok, _), do: :ok
  defp tag({:error, r}, op), do: {:error, {op, r}}
end
