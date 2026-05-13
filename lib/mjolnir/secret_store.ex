defmodule Mjolnir.SecretStore do
  @moduledoc """
  Durable signed-record key-value store, keyed by `(identikey_fp, key)` where
  `key` is a `/`-separated path inside the IdentiKey's keyspace.

  Records are Gordian envelope bytes signed by the owning IdentiKey. The store
  is the single source of truth for IdentiKey-rooted mutable state: site HEAD
  pointers, Iroh-node bindings, per-site config, etc.

  See `docs/plans/initiatives/identikey-sites.md` §7 for the design context.

  ## Layout

      <secret_store_root>/
      `-- <identikey_fp58>/
          `-- <key_segment>/.../<leaf>

  Each leaf is the serialized envelope bytes for one record. Writes are atomic
  (tmp + rename). Signature verification is currently STUBBED — the seam is
  `verify_envelope/2`, to be wired to recrypt's MultiSig verification when the
  Rust integration lands.

  ## Public API

      SecretStore.put(identikey_fp, "sites/blog/HEAD", envelope_bytes)
      SecretStore.get(identikey_fp, "sites/blog/HEAD")
      SecretStore.list(identikey_fp, "sites/blog")
      SecretStore.delete(identikey_fp, "sites/blog/HEAD", tombstone_bytes)
  """

  use GenServer
  require Logger

  alias Mjolnir.Sites.{HeadRecord, IdentiKey, Manifest}

  @type identikey_fp :: String.t()
  @type key :: String.t()
  @type envelope :: binary()

  ## Public API

  @spec start_link(keyword()) :: GenServer.on_start()
  def start_link(opts \\ []) do
    GenServer.start_link(__MODULE__, opts, name: __MODULE__)
  end

  @doc """
  Persist a signed envelope under `(identikey_fp, key)`. The envelope MUST be
  signed by the IdentiKey identified by `identikey_fp`; verification happens
  before the on-disk write.
  """
  @spec put(identikey_fp(), key(), envelope()) :: :ok | {:error, term()}
  def put(identikey_fp, key, envelope) when is_binary(envelope) do
    _ = validate_fp!(identikey_fp)
    _ = validate_key!(key)
    GenServer.call(__MODULE__, {:put, identikey_fp, key, envelope})
  end

  @doc """
  Read the envelope bytes for `(identikey_fp, key)`. Signature verification is
  the caller's responsibility on read; stored bytes are pre-verified at write.
  """
  @spec get(identikey_fp(), key()) :: {:ok, envelope()} | :not_found
  def get(identikey_fp, key) do
    path = record_path(identikey_fp, key)

    case File.read(path) do
      {:ok, bytes} -> {:ok, bytes}
      {:error, :enoent} -> :not_found
      {:error, reason} -> {:error, reason}
    end
  end

  @doc """
  List leaf keys under a key prefix. Returns the relative paths (without the
  identikey root). Order is filesystem-defined.
  """
  @spec list(identikey_fp(), key()) :: [key()]
  def list(identikey_fp, key_prefix) do
    root = record_path(identikey_fp, key_prefix)

    case walk(root) do
      {:ok, paths} ->
        prefix_len = byte_size(record_path(identikey_fp, "")) + 1

        Enum.map(paths, fn p ->
          binary_part(p, prefix_len, byte_size(p) - prefix_len)
        end)

      :not_found ->
        []
    end
  end

  @doc """
  Delete a record by replacing it with a signed tombstone envelope. The
  tombstone bytes are themselves stored (so peers can replicate the deletion
  decision) until garbage collection sweeps tombstones older than a grace
  period.

  TODO Phase 1: tombstone semantics, GC sweep. Current implementation just
  removes the file.
  """
  @spec delete(identikey_fp(), key(), envelope()) :: :ok | {:error, term()}
  def delete(identikey_fp, key, tombstone) when is_binary(tombstone) do
    _ = validate_fp!(identikey_fp)
    _ = validate_key!(key)
    GenServer.call(__MODULE__, {:delete, identikey_fp, key, tombstone})
  end

  @doc "Filesystem root configured via `config :mjolnir, :secret_store_root`."
  @spec root() :: String.t()
  def root do
    Application.fetch_env!(:mjolnir, :secret_store_root)
  end

  ## GenServer

  @impl true
  def init(_opts) do
    case File.mkdir_p(root()) do
      :ok ->
        Logger.info("SecretStore: root=#{root()}")

      {:error, reason} ->
        Logger.warning(
          "SecretStore: root #{root()} not creatable at startup (#{inspect(reason)}); " <>
            "writes will retry on demand"
        )
    end

    {:ok, %{}}
  end

  @impl true
  def handle_call({:put, identikey_fp, key, envelope}, _from, state) do
    with :ok <- verify_envelope(identikey_fp, envelope),
         :ok <- write_atomic(identikey_fp, key, envelope) do
      {:reply, :ok, state}
    else
      {:error, _} = err -> {:reply, err, state}
    end
  end

  def handle_call({:delete, identikey_fp, key, tombstone}, _from, state) do
    with :ok <- verify_envelope(identikey_fp, tombstone) do
      path = record_path(identikey_fp, key)

      reply =
        case File.rm(path) do
          :ok -> :ok
          {:error, :enoent} -> :ok
          {:error, _} = err -> err
        end

      {:reply, reply, state}
    else
      {:error, _} = err -> {:reply, err, state}
    end
  end

  ## Internals

  defp record_path(identikey_fp, key) do
    safe_key = validate_key!(key)
    Path.join([root(), validate_fp!(identikey_fp), safe_key])
  end

  defp validate_fp!(fp) when is_binary(fp) do
    if String.match?(fp, ~r/^[A-Za-z0-9]+$/) do
      fp
    else
      raise ArgumentError, "invalid identikey fingerprint: #{inspect(fp)}"
    end
  end

  defp validate_key!(""), do: ""

  defp validate_key!(key) when is_binary(key) do
    if String.contains?(key, "..") or String.starts_with?(key, "/") do
      raise ArgumentError, "invalid key: #{inspect(key)}"
    else
      key
    end
  end

  defp write_atomic(identikey_fp, key, bytes) do
    final = record_path(identikey_fp, key)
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

  defp walk(root) do
    case File.ls(root) do
      {:ok, entries} ->
        files =
          entries
          |> Enum.flat_map(fn entry ->
            path = Path.join(root, entry)

            cond do
              File.regular?(path) -> [path]
              File.dir?(path) -> (case walk(path) do
                                    {:ok, sub} -> sub
                                    :not_found -> []
                                  end)
              true -> []
            end
          end)

        {:ok, files}

      {:error, :enoent} ->
        :not_found

      {:error, _} ->
        :not_found
    end
  end

  # ---------------------------------------------------------------------------
  # Signature verification
  # ---------------------------------------------------------------------------

  # Rejects trivially empty envelopes without parsing.
  defp verify_envelope(_identikey_fp, <<>>), do: {:error, :empty_envelope}

  defp verify_envelope(identikey_fp, bytes) when is_binary(bytes) do
    case Jason.decode(bytes) do
      {:error, _} ->
        {:error, :bad_envelope_json}

      {:ok, raw} ->
        cond do
          # Identity/pubkey bootstrap record: has "pubkey" field, no signature.
          # Self-authenticates by verifying the fingerprint of the embedded
          # public key matches the claimed identikey_fp.
          Map.has_key?(raw, "pubkey") and not Map.has_key?(raw, "signature") and
              not Map.has_key?(raw, "signatures") ->
            verify_identity_bootstrap(identikey_fp, raw)

          # Signed record: must have a signature (HEAD) or signatures (manifest).
          true ->
            verify_signed_record(identikey_fp, bytes, raw)
        end
    end
  end

  # Bootstrap: the "identity/pubkey" registration record self-authenticates.
  # The embedded pubkey, when fingerprinted, must equal the claimed fp.
  defp verify_identity_bootstrap(identikey_fp, raw) do
    with {:ok, pub_b64} <- Map.fetch(raw, "pubkey"),
         {:ok, pub} <- Base.decode64(pub_b64) do
      computed_fp = IdentiKey.fingerprint(pub)

      if computed_fp == identikey_fp do
        :ok
      else
        {:error, :fingerprint_mismatch}
      end
    else
      :error -> {:error, :missing_pubkey}
      {:error, _} = err -> err
    end
  end

  # Signed record: fetch the registered public key from storage, recompute the
  # canonical signing bytes (envelope with signature field cleared), and verify.
  defp verify_signed_record(identikey_fp, bytes, raw) do
    with {:ok, pub} <- fetch_registered_pubkey(identikey_fp),
         {:ok, sig} <- extract_signature(raw),
         {:ok, signing_bytes} <- canonical_bytes_without_sig(bytes, raw) do
      if IdentiKey.verify(pub, signing_bytes, sig) do
        :ok
      else
        {:error, :bad_signature}
      end
    end
  end

  # Look up the identity/pubkey record previously registered for this fp.
  defp fetch_registered_pubkey(identikey_fp) do
    case get(identikey_fp, "identity/pubkey") do
      :not_found ->
        {:error, :identity_not_registered}

      {:ok, identity_bytes} ->
        with {:ok, identity_raw} <- Jason.decode(identity_bytes),
             {:ok, pub_b64} <- Map.fetch(identity_raw, "pubkey"),
             {:ok, pub} <- Base.decode64(pub_b64) do
          {:ok, pub}
        else
          :error -> {:error, :bad_identity_record}
          {:error, _} = err -> err
        end
    end
  end

  # Extract the signature bytes from a JSON-decoded envelope.
  # HEAD records use "signature"; manifests use "signatures".
  defp extract_signature(raw) do
    sig_b64 =
      cond do
        Map.has_key?(raw, "signature") and is_binary(raw["signature"]) ->
          raw["signature"]

        Map.has_key?(raw, "signatures") and is_binary(raw["signatures"]) ->
          raw["signatures"]

        true ->
          nil
      end

    case sig_b64 do
      nil -> {:error, :missing_signature}
      b64 ->
        case Base.decode64(b64) do
          {:ok, sig} -> {:ok, sig}
          :error -> {:error, :bad_signature_encoding}
        end
    end
  end

  # Rebuild the canonical bytes that were signed: re-parse as the appropriate
  # struct and call canonical_signing_bytes/1 on it.
  defp canonical_bytes_without_sig(bytes, _raw) do
    cond do
      # Try HeadRecord first (has "snapshot_hash" field)
      head_record?(bytes) ->
        case HeadRecord.parse(bytes) do
          {:ok, r} -> {:ok, HeadRecord.canonical_signing_bytes(r)}
          {:error, _} = err -> err
        end

      # Try Manifest (has "entries" field)
      manifest?(bytes) ->
        case Manifest.parse(bytes) do
          {:ok, m} -> {:ok, Manifest.canonical_signing_bytes(m)}
          {:error, _} = err -> err
        end

      true ->
        {:error, :unrecognized_envelope_type}
    end
  end

  defp head_record?(bytes) do
    case Jason.decode(bytes) do
      {:ok, raw} -> Map.has_key?(raw, "snapshot_hash")
      _ -> false
    end
  end

  defp manifest?(bytes) do
    case Jason.decode(bytes) do
      {:ok, raw} -> Map.has_key?(raw, "entries")
      _ -> false
    end
  end
end
