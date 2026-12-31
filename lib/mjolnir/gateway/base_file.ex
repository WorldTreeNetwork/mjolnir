defmodule Mjolnir.Gateway.BaseFile do
  @moduledoc false

  @doc """
  One node-wide lock around a read-modify-write of the base gateway.toml.

  `:global` treats the second element as the requester. A shared atom makes
  every caller the same requester, and the lock does not exclude them.
  `self()` is a different requester in each process, so they queue.

  Every pass is counted, also one that changes nothing or fails (`activity/0`).
  """
  @spec transact((-> result)) :: result when result: term()
  def transact(fun) when is_function(fun, 0) do
    :global.trans({__MODULE__, self()}, fn -> counted(fun) end, [node()])
  end

  # Two counters in one reference that no process owns, so that it outlives a stop
  # of the application, as a caller that came in by `rpc` does.
  @activity {__MODULE__, :activity}
  @began 1
  @finished 2

  @doc """
  Start to count the passes through `transact/1`. A count that exists goes on.

  The first pass makes the count itself when it comes before this, so no pass is in
  flight that is not counted.
  """
  @spec count_edits() :: :ok
  def count_edits do
    if :persistent_term.get(@activity, nil) == nil do
      :global.trans({__MODULE__, self()}, &counters/0, [node()])
    end

    :ok
  end

  # Called under the lock, so that two first callers have one reference.
  defp counters do
    with nil <- :persistent_term.get(@activity, nil) do
      ref = :atomics.new(2, [])
      :persistent_term.put(@activity, ref)
      ref
    end
  end

  @doc """
  How many passes through `transact/1` have begun and how many have finished, and
  the reference that counts them. The two numbers differ while one is in flight.

  `:unknown` without a count, and when a pass began during the read: a sample that
  is returned held at one instant, that of its read of `finished`.
  """
  @spec activity((:atomics.atomics_ref(), pos_integer() -> integer())) ::
          {:atomics.atomics_ref(), integer(), integer()} | :unknown
  def activity(read \\ &:atomics.get/2) do
    with ref when ref != nil <- :persistent_term.get(@activity, nil),
         began = read.(ref, @began),
         finished = read.(ref, @finished),
         ^began <- read.(ref, @began) do
      {ref, began, finished}
    else
      _ -> :unknown
    end
  end

  # Under the lock nobody else is in flight. A holder that was killed left the two
  # numbers apart, and they are brought together before this pass counts itself.
  defp counted(fun) do
    ref = counters()
    finish(ref)
    :atomics.add(ref, @began, 1)

    try do
      fun.()
    after
      finish(ref)
    end
  end

  defp finish(ref), do: :atomics.put(ref, @finished, :atomics.get(ref, @began))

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
