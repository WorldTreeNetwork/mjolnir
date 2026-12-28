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
  def write_readable(path, contents), do: write_new(path, contents, 0o644)

  @doc "Create `path` as 0600 and leave it there. Used for private keys and stderr-free temps."
  @spec write_private(String.t(), iodata()) :: :ok | {:error, term()}
  def write_private(path, contents), do: write_new(path, contents, 0o600)

  defp write_new(path, contents, mode) do
    dir = Path.dirname(path)
    tmp = path <> "." <> Integer.to_string(System.unique_integer([:positive])) <> ".part"

    with :ok <- File.mkdir_p(dir),
         :ok <- create_private(tmp, contents),
         :ok <- File.chmod(tmp, mode),
         :ok <- File.rename(tmp, path) do
      :ok
    else
      {:error, _} = err ->
        _ = File.rm(tmp)
        err
    end
  end

  defp create_private(path, contents) do
    case :file.open(String.to_charlist(path), [:write, :binary, :exclusive, {:mode, 0o600}]) do
      {:ok, io} ->
        result =
          case :file.write(io, contents) do
            :ok -> :ok
            {:error, reason} -> {:error, reason}
          end

        _ = :file.close(io)
        result

      {:error, reason} ->
        {:error, reason}
    end
  end
end
