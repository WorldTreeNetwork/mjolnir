defmodule Mjolnir.BunMicrokernel.EnvEscrow do
  @moduledoc """
  Owner-scoped escrow for bun-microkernel environments.

  Two record types live under `<dir>/<owner>/`, each one JSON file of mode
  0600 in 0700 directories, written atomically with fsync:

  - **source** (`src-<hex>`): what the caller supplied. For a static spawn,
    the validated `--env` or target `env` map; for a deploy, the target env
    that overrides the app's deploy secrets. Kept so that a restart can
    resolve the current map again without values in `spawn_config`.
  - **snapshot** (`snap-<hex>`): the exact map one boot delivers. Written
    before the listener is bound. A retry of an unfinished handoff reads it
    again; a new boot writes a new one.

  `spawn_config` carries only record ids. A missing, unreadable or
  wrong-owner record is an error; only a record that was read and holds an
  empty map yields the empty map. Values never appear in errors or logs.

  The directory is `:bun_env_escrow_dir` (default
  `/var/lib/mjolnir/escrow/env`). This is not `Mjolnir.SecretEscrow`.
  """

  alias Mjolnir.BunMicrokernel.EnvFrame

  @default_dir "/var/lib/mjolnir/escrow/env"
  @id_re ~r/\A(src|snap)-[0-9a-f]{32}\z/
  @safe_owner_re ~r/\A[A-Za-z0-9_-]{1,128}\z/

  @type owner :: String.t() | nil
  @type source ::
          {:deploy, owner(), String.t(), map()}
          | {:static, owner(), map()}

  def dir, do: Application.get_env(:mjolnir, :bun_env_escrow_dir, @default_dir)

  @doc """
  The value-free form of an env source after its caller map is stored:
  `%{"type" => "deploy", "owner" => o, "app" => slug, "source" => id}` or
  `%{"type" => "static", "owner" => o, "source" => id}`.
  """
  @spec store_source(source()) :: {:ok, map()} | {:error, term()}
  def store_source({:deploy, owner, app, target_env}) when is_binary(app) do
    target_env = target_env || %{}

    with :ok <- check_owner(owner),
         :ok <- check_app(app),
         :ok <- EnvFrame.validate(target_env),
         {:ok, id} <- write_record(owner, "src", target_env) do
      {:ok, %{"type" => "deploy", "owner" => owner, "app" => app, "source" => id}}
    end
  end

  def store_source({:static, owner, env}) do
    with :ok <- check_owner(owner),
         :ok <- EnvFrame.validate(env || %{}),
         {:ok, id} <- write_record(owner, "src", env || %{}) do
      {:ok, %{"type" => "static", "owner" => owner, "source" => id}}
    end
  end

  def store_source(_), do: {:error, :invalid_env_source}

  @doc "Is this a value-free stored source (as `store_source/1` returns)?"
  def stored_source?(%{"type" => "deploy", "app" => app, "source" => id} = s)
      when is_binary(app) and is_binary(id),
      do: Map.has_key?(s, "owner")

  def stored_source?(%{"type" => "static", "source" => id} = s) when is_binary(id),
    do: Map.has_key?(s, "owner")

  def stored_source?(_), do: false

  @doc """
  Resolve the current authorized map for a new boot. Deploy: the app's
  deploy secrets with the stored target env keys overriding. Static: the
  stored map alone.
  """
  @spec resolve(map(), keyword()) :: {:ok, map()} | {:error, term()}
  def resolve(source, opts \\ [])

  def resolve(%{"type" => "deploy", "owner" => owner, "app" => app, "source" => id}, opts) do
    reader = Keyword.get(opts, :read_secrets, &read_deploy_secrets/1)

    with :ok <- check_app_owner(app, owner, opts),
         {:ok, target} <- read_record(owner, id),
         {:ok, secrets} <- reader.(app),
         merged = Map.merge(secrets, target),
         :ok <- EnvFrame.validate(merged) do
      {:ok, merged}
    end
  end

  def resolve(%{"type" => "static", "owner" => owner, "source" => id}, _opts) do
    with {:ok, env} <- read_record(owner, id),
         :ok <- EnvFrame.validate(env) do
      {:ok, env}
    end
  end

  def resolve(_, _), do: {:error, :invalid_env_source}

  @doc "Write the snapshot one boot delivers. Returns its id."
  @spec write_snapshot(owner(), map()) :: {:ok, String.t()} | {:error, term()}
  def write_snapshot(owner, env) do
    with :ok <- check_owner(owner),
         :ok <- EnvFrame.validate(env) do
      write_record(owner, "snap", env)
    end
  end

  @doc "Read a snapshot or source record. Fails closed."
  @spec read_record(owner(), String.t()) :: {:ok, map()} | {:error, term()}
  def read_record(owner, id) do
    with :ok <- check_owner(owner),
         :ok <- check_id(id),
         path = record_path(owner, id),
         {:ok, bin} <- read_file(path),
         {:ok, %{"format" => 1, "owner" => ^owner, "id" => ^id, "env" => env}}
         when is_map(env) <- decode(bin),
         :ok <- EnvFrame.validate(env) do
      {:ok, env}
    else
      {:ok, %{"owner" => other}} when other != owner -> {:error, :escrow_wrong_owner}
      {:ok, _} -> {:error, :escrow_malformed}
      {:error, {:invalid_key, _} = reason} -> {:error, {:escrow_invalid, reason}}
      {:error, {:invalid_value, _} = reason} -> {:error, {:escrow_invalid, reason}}
      {:error, {:reserved_key, _} = reason} -> {:error, {:escrow_invalid, reason}}
      {:error, _} = error -> error
    end
  end

  @doc "Remove a record. Missing is fine."
  @spec delete(owner(), String.t() | nil) :: :ok
  def delete(_owner, nil), do: :ok

  def delete(owner, id) do
    with :ok <- check_owner(owner),
         :ok <- check_id(id) do
      _ = File.rm(record_path(owner, id))
    end

    :ok
  end

  @doc "Directory name for an owner. `nil` (host operator) is `_host`."
  def owner_dir(nil), do: "_host"

  def owner_dir(owner) when is_binary(owner) do
    if Regex.match?(@safe_owner_re, owner) and owner != "_host" do
      owner
    else
      "x-" <> Base.encode16(:crypto.hash(:sha256, owner), case: :lower)
    end
  end

  def record_path(owner, id), do: Path.join([dir(), owner_dir(owner), id <> ".json"])

  # ── internals ──────────────────────────────────────────────────────

  defp check_owner(nil), do: :ok
  defp check_owner(o) when is_binary(o) and byte_size(o) in 1..256, do: :ok
  defp check_owner(_), do: {:error, :invalid_env_owner}

  defp check_app(app) do
    if Regex.match?(~r/\A[A-Za-z0-9_.-]{1,128}\z/, app) and app not in [".", ".."],
      do: :ok,
      else: {:error, :invalid_env_app}
  end

  defp check_id(id) when is_binary(id) do
    if Regex.match?(@id_re, id), do: :ok, else: {:error, :escrow_bad_reference}
  end

  defp check_id(_), do: {:error, :escrow_bad_reference}

  defp decode(bin) do
    case Jason.decode(bin) do
      {:ok, map} when is_map(map) -> {:ok, map}
      _ -> {:error, :escrow_malformed}
    end
  end

  defp read_file(path) do
    case File.read(path) do
      {:ok, bin} -> {:ok, bin}
      {:error, :enoent} -> {:error, :escrow_missing}
      {:error, reason} -> {:error, {:escrow_unreadable, reason}}
    end
  end

  defp write_record(owner, prefix, env) do
    id = prefix <> "-" <> Base.encode16(:crypto.strong_rand_bytes(16), case: :lower)
    owner_dir = Path.join(dir(), owner_dir(owner))
    final = Path.join(owner_dir, id <> ".json")
    tmp = final <> ".tmp"

    body =
      Jason.encode!(%{
        "format" => 1,
        "owner" => owner,
        "id" => id,
        "env" => env,
        "created_at" => DateTime.to_iso8601(DateTime.utc_now())
      })

    with :ok <- private_dir(dir()),
         :ok <- private_dir(owner_dir),
         :ok <- write_private(tmp, body),
         :ok <- File.rename(tmp, final),
         :ok <- fsync_dir(owner_dir) do
      {:ok, id}
    else
      {:error, reason} ->
        _ = File.rm(tmp)
        {:error, {:escrow_write_failed, reason}}
    end
  end

  defp private_dir(path) do
    with :ok <- File.mkdir_p(path),
         :ok <- File.chmod(path, 0o700) do
      :ok
    end
  end

  # Created empty and 0600 before any byte is written, then fsynced.
  defp write_private(path, body) do
    _ = File.rm(path)

    with :ok <- File.write(path, "", [:exclusive]),
         :ok <- File.chmod(path, 0o600),
         {:ok, fd} <- :file.open(path, [:write, :binary, :raw]) do
      try do
        with :ok <- :file.write(fd, body), do: :file.sync(fd)
      after
        :file.close(fd)
      end
    end
  end

  defp fsync_dir(path) do
    case :file.open(path, [:read, :raw, :directory]) do
      {:ok, fd} ->
        try do
          _ = :file.sync(fd)
          :ok
        after
          :file.close(fd)
        end

      # Some OTP builds cannot open a directory; the rename is still atomic.
      {:error, _} ->
        :ok
    end
  rescue
    _ -> :ok
  end

  # ── deploy secrets ─────────────────────────────────────────────────

  @doc false
  def read_deploy_secrets(app) do
    case Mjolnir.Deploy.Secrets.read(app) do
      {:ok, map} ->
        if Enum.all?(map, fn {k, v} -> is_binary(k) and is_binary(v) end),
          do: {:ok, map},
          else: {:error, :deploy_secrets_invalid}

      {:error, :invalid_file} ->
        {:error, :deploy_secrets_invalid}

      {:error, _} ->
        {:error, :deploy_secrets_unreadable}
    end
  end

  # The deploy registry records which owner may use an app. An entry that
  # names another owner refuses the read. No entry is a first deploy,
  # which the orchestrator has already authorized.
  defp check_app_owner(app, owner, opts) do
    lookup = Keyword.get(opts, :app_owner, &registry_owner/1)

    case lookup.(app) do
      {:ok, nil} -> :ok
      {:ok, ^owner} -> :ok
      {:ok, _other} -> {:error, :escrow_wrong_owner}
      :not_found -> :ok
    end
  end

  defp registry_owner(app) do
    case Mjolnir.Deploy.Registry.get(app) do
      {:ok, entry} -> {:ok, Map.get(entry, :owner_id)}
      _ -> :not_found
    end
  catch
    :exit, _ -> :not_found
  end
end
