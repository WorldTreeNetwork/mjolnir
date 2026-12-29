defmodule Mjolnir.Gateway.BaseFile do
  @moduledoc false

  @doc """
  One node-wide lock around a read-modify-write of the base gateway.toml.

  `:global` treats the second element as the requester. A shared atom makes
  every caller the same requester, and the lock does not exclude them.
  `self()` is a different requester in each process, so they queue.
  """
  @spec transact((-> result)) :: result when result: term()
  def transact(fun) when is_function(fun, 0) do
    :global.trans({__MODULE__, self()}, fun, [node()])
  end

  @doc "Create `path` as 0600, then chmod 0644, so a tight umask cannot hide it from the gateway user."
  @spec write_readable(String.t(), iodata()) :: :ok | {:error, term()}
  def write_readable(path, contents), do: write_new(path, contents, 0o644, fn _tmp -> :ok end)

  @doc "Create `path` as 0600 and leave it there. Used for private keys and stderr-free temps."
  @spec write_private(String.t(), iodata()) :: :ok | {:error, term()}
  def write_private(path, contents), do: write_new(path, contents, 0o600, fn _tmp -> :ok end)

  @doc """
  chmod and chown the temporary file, then rename it.

  `prepare` runs on the temporary path and must leave the mode and owner the
  final name should have. A reader of `path` never sees the private create.
  """
  @spec write_prepared(String.t(), iodata(), (-> :ok | {:error, term()})) ::
          :ok | {:error, term()}
  def write_prepared(path, contents, prepare) when is_function(prepare, 1) do
    write_new(path, contents, nil, prepare)
  end

  defp write_new(path, contents, mode, prepare) do
    dir = Path.dirname(path)

    priv =
      Path.join(dir, ".mjolnir-priv-" <> Integer.to_string(System.unique_integer([:positive])))

    tmp = Path.join(priv, "part")

    with :ok <- File.mkdir_p(dir),
         :ok <- File.mkdir(priv),
         :ok <- File.chmod(priv, 0o700),
         :ok <- create_private(tmp, contents),
         :ok <- maybe_chmod(tmp, mode),
         :ok <- prepare.(tmp),
         :ok <- File.rename(tmp, path) do
      _ = File.rmdir(priv)
      :ok
    else
      {:error, _} = err ->
        _ = File.rm(tmp)
        _ = File.rmdir(priv)
        err
    end
  end

  defp maybe_chmod(_tmp, nil), do: :ok
  defp maybe_chmod(tmp, mode), do: File.chmod(tmp, mode)

  defp create_private(path, contents) do
    # macOS applies the process umask and ignores `:file.open`'s mode, so the
    # inode can appear as 0644. Tighten it before any byte is written.
    case :file.open(String.to_charlist(path), [:write, :binary, :exclusive]) do
      {:ok, io} ->
        result =
          with :ok <- :file.change_mode(path, 0o600),
               :ok <- :file.write(io, contents) do
            :ok
          else
            {:error, reason} -> {:error, reason}
          end

        _ = :file.close(io)
        result

      {:error, reason} ->
        {:error, reason}
    end
  end
end
