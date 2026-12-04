defmodule Mjolnir.Sites.Storage.Local do
  @moduledoc """
  Default chunk backend: BTRFS-backed local files.

  On-disk layout matches recrypt's `LocalFileStorage`
  (`crates/recrypt-storage/src/local.rs`):

      <sites_root>/blob/b3/<bao_hash58>          ciphertext chunk
      <sites_root>/blob/b3/<bao_hash58>.obao     Bao outboard sibling (optional)

  Writes verify the supplied `bao_hash58` matches a whole-content Blake3 hash of
  the ciphertext, then read the stored ciphertext and `.obao` back and require
  them to match what was written. This is root-only verification: the outboard
  is not interpreted as a Bao tree. A non-empty outboard is stored as bytes
  the caller supplied; slice verification stays on the blob door.
  """

  @behaviour Mjolnir.Sites.Storage

  alias Mjolnir.Sites.Store

  @impl true
  def put_chunk(_bao_hash58, <<>>, _outboard), do: {:error, :empty_ciphertext}

  def put_chunk(bao_hash58, ciphertext, outboard)
      when is_binary(ciphertext) and is_binary(outboard) do
    # Reject a wrong hash before touching the disk: a failed write to an
    # existing name must leave the bytes already stored there alone.
    with :ok <- verify_bao(bao_hash58, ciphertext) do
      existed? = File.exists?(Store.chunk_path(bao_hash58))

      with :ok <- write_atomic(Store.chunk_path(bao_hash58), ciphertext),
           :ok <- maybe_write_outboard(bao_hash58, outboard),
           :ok <- confirm_stored(bao_hash58, ciphertext, outboard) do
        :ok
      else
        {:error, _reason} = err ->
          # Remove only what this call created.
          unless existed? do
            _ = File.rm(Store.chunk_path(bao_hash58))
            _ = File.rm(Store.outboard_path(bao_hash58))
          end

          err
      end
    end
  end

  @impl true
  def get_chunk(bao_hash58) do
    cp = Store.chunk_path(bao_hash58)
    op = Store.outboard_path(bao_hash58)

    case File.read(cp) do
      {:ok, ct} ->
        outboard =
          case File.read(op) do
            {:ok, ob} -> ob
            {:error, :enoent} -> <<>>
            {:error, _} = err -> throw(err)
          end

        with :ok <- verify_bao(bao_hash58, ct) do
          {:ok, %{ciphertext: ct, outboard: outboard}}
        end

      {:error, :enoent} ->
        :not_found

      {:error, _} = err ->
        err
    end
  catch
    {:error, _} = err -> err
  end

  @impl true
  def has_chunk?(bao_hash58) do
    File.regular?(Store.chunk_path(bao_hash58))
  end

  @impl true
  def chunk_present?(bao_hash58) do
    case File.stat(Store.chunk_path(bao_hash58)) do
      {:ok, %File.Stat{type: :regular, size: size}} when size > 0 -> true
      _ -> false
    end
  end

  ## Internals

  # Root hash of the ciphertext. The outboard is checked only as stored bytes
  # (`confirm_stored/3`), not as a Bao parent tree.
  defp verify_bao(bao_hash58, ciphertext) do
    actual = Mjolnir.Sites.Crypto.blake3_hash_base58(ciphertext)

    if actual == bao_hash58 do
      :ok
    else
      {:error, {:bao_mismatch, expected: bao_hash58, actual: actual}}
    end
  end

  defp confirm_stored(bao_hash58, ciphertext, outboard) do
    with {:ok, stored} <- File.read(Store.chunk_path(bao_hash58)),
         :ok <- verify_bao(bao_hash58, stored),
         true <- stored == ciphertext,
         :ok <- confirm_outboard(bao_hash58, outboard) do
      :ok
    else
      false -> {:error, :stored_ciphertext_mismatch}
      {:error, :enoent} -> {:error, :stored_ciphertext_missing}
      {:error, _} = err -> err
    end
  end

  # No outboard supplied: an outboard kept from an earlier put of the same
  # content stays as it is.
  defp confirm_outboard(_bao_hash58, <<>>), do: :ok

  defp confirm_outboard(bao_hash58, outboard) do
    case File.read(Store.outboard_path(bao_hash58)) do
      {:ok, ^outboard} -> :ok
      {:ok, _} -> {:error, :stored_outboard_mismatch}
      {:error, :enoent} -> {:error, :stored_outboard_missing}
      {:error, reason} -> {:error, reason}
    end
  end

  defp maybe_write_outboard(_bao_hash58, <<>>), do: :ok

  defp maybe_write_outboard(bao_hash58, outboard) do
    write_atomic(Store.outboard_path(bao_hash58), outboard)
  end

  defp write_atomic(final, bytes) do
    tmp = final <> ".tmp"

    with :ok <- File.mkdir_p(Path.dirname(final)),
         {:ok, io} <- :file.open(tmp, [:raw, :write, :binary]),
         :ok <- :file.write(io, bytes),
         :ok <- :file.sync(io),
         :ok <- :file.close(io),
         :ok <- File.rename(tmp, final) do
      :ok
    else
      error ->
        _ = File.rm(tmp)
        {:error, error}
    end
  end
end
