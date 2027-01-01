defmodule Mjolnir.Volumes do
  @moduledoc """
  Owner-scoped Btrfs volumes. Only the tree is exported or snapshotted.
  Metadata and the writer lock stay in its host-only parent. Publication
  renames a complete directory, so a failed quota operation cannot expose
  an unlimited tree. No operation replaces an existing volume.
  """
  @keys ~w(workspace mode data data_owner scratch_gib)
  @gib 1_073_741_824

  # Reserve the gap between two VM scopes on this orchestrator. A nested
  # spawn or rollback in the same deploy process inherits the reservation.
  def with_writer(owner, %{"workspace" => name} = spec, fun) do
    key = {:volume_writer, owner, name}

    if spec["mode"] == "ro" do
      fun.()
    else
      case Registry.register(Mjolnir.VMRegistry, key, nil) do
        {:ok, _} ->
          try do
            fun.()
          after
            Registry.unregister(Mjolnir.VMRegistry, key)
          end

        {:error, {:already_registered, pid}} when pid == self() ->
          fun.()

        _ ->
          {:error, :volume_busy}
      end
    end
  end

  def with_writer(_, _, fun), do: fun.()

  # Give the caller a useful conflict before cloning. The scope takes the
  # actual lock atomically, regardless of this advisory probe's result.
  def check_writer(owner, %{"workspace" => name} = spec) do
    if spec["mode"] == "ro" do
      :ok
    else
      with {:ok, _} <- lookup(owner, name) do
        case System.cmd("flock", ["-n", "-E", "75", meta(dir(owner, name)), "true"],
               stderr_to_stdout: true
             ) do
          {_, 0} -> :ok
          {_, 75} -> {:error, :volume_busy}
          _ -> {:error, :volume_storage_failed}
        end
      end
    end
  rescue
    ErlangError -> {:error, :volume_storage_failed}
  end

  def check_writer(_, nil), do: :ok

  def validate_spawn(opts) do
    cond do
      is_nil(opts[:volumes]) ->
        :ok

      opts[:kind] not in [nil, :linux] or opts[:thaw] != nil ->
        {:error, :invalid_volumes}

      true ->
        with {:ok, _} <- resolve(opts[:owner_id], opts.volumes), do: :ok
    end
  end

  def parse(nil), do: {:ok, nil}

  def parse(%{"workspace" => name} = spec) do
    mode = Map.get(spec, "mode", "rw")
    size = Map.get(spec, "scratch_gib", 4)

    if valid_name?(name) and Map.keys(spec) -- @keys == [] and mode in ["ro", "rw"] and
         is_integer(size) and size in 1..128 and
         (not Map.has_key?(spec, "data") or valid_name?(spec["data"])) and
         (not Map.has_key?(spec, "data_owner") or
            (is_binary(spec["data"]) and valid_owner?(spec["data_owner"]))) do
      {:ok, Map.merge(spec, %{"mode" => mode, "scratch_gib" => size})}
    else
      {:error, :invalid_volumes}
    end
  end

  def parse(_), do: {:error, :invalid_volumes}

  defp valid_name?(s), do: is_binary(s) and Regex.match?(~r/\A[a-z0-9][a-z0-9_-]{0,62}\z/, s)
  defp valid_owner?(s), do: is_binary(s) and s != "localhost" and byte_size(s) in 1..128
  defp root, do: Path.join(Application.fetch_env!(:mjolnir, :btrfs_root), "@volumes")

  def protected_path?(path) do
    base = Path.expand(root())

    overlaps?(path, base) or overlaps?(realpath(path), realpath(base))
  end

  defp overlaps?(p, base) do
    p == base or p == "/" or String.starts_with?(p, base <> "/") or
      String.starts_with?(base, p <> "/")
  end

  defp realpath(path) do
    args = if :os.type() == {:unix, :linux}, do: ["-m", path], else: [path]

    case System.cmd("realpath", args, stderr_to_stdout: true) do
      {out, 0} -> String.trim_trailing(out, "\n")
      _ -> path
    end
  end

  defp namespace(owner), do: Path.join(root(), Base.encode16(:crypto.hash(:sha256, owner)))
  defp dir(owner, name), do: Path.join(namespace(owner), name)
  defp tree(dir), do: Path.join(dir, "tree")
  defp meta(dir), do: Path.join(dir, "volume.json")

  def list(owner) do
    with true <- valid_owner?(owner),
         {:ok, names} <- File.ls(namespace(owner)) do
      {:ok,
       for(name <- Enum.sort(names), valid_name?(name), {:ok, m} <- [lookup(owner, name)], do: m)}
    else
      {:error, :enoent} -> {:ok, []}
      _ -> {:error, :volume_unavailable}
    end
  end

  defp lookup(owner, name) do
    with true <- valid_owner?(owner) and valid_name?(name),
         {:ok, json} <- File.read(meta(dir(owner, name))),
         {:ok, %{"owner" => ^owner, "name" => ^name} = m} <- Jason.decode(json) do
      {:ok, m}
    else
      _ -> {:error, :volume_not_found}
    end
  end

  def create(owner, %{"name" => name} = params) do
    action = Map.get(params, "action", "create")
    readers = Map.get(params, "readers", [])

    with true <- valid_owner?(owner) and valid_name?(name) and action in ~w(create snapshot fork),
         true <- is_list(readers) and Enum.all?(readers, &valid_owner?/1),
         {:ok, source} <- source(owner, action, params["source"]),
         size = Map.get(params, "quota_gib", source["quota_gib"] || 16),
         true <- is_integer(size) and size in 1..4096,
         true <- is_nil(source) or size >= source["quota_gib"] do
      m = %{
        "name" => name,
        "owner" => owner,
        "kind" => action,
        "source" => params["source"],
        "quota_gib" => size,
        "readers" => readers
      }

      publish(dir(owner, name), m, source && tree(dir(owner, source["name"])))
    else
      false -> {:error, :invalid_volume}
      error -> error
    end
  end

  def create(_, _), do: {:error, :invalid_volume}

  defp source(_, "create", nil), do: {:ok, nil}
  defp source(_, "create", _), do: {:error, :invalid_volume}
  defp source(owner, _, name), do: lookup(owner, name)

  defp publish(dest, m, src) do
    stage =
      Path.join(Path.dirname(dest), ".new-" <> Base.url_encode64(:crypto.strong_rand_bytes(16)))

    with false <- File.exists?(dest),
         :ok <- File.mkdir_p(Path.dirname(dest)),
         :ok <- File.mkdir(stage) do
      try do
        args =
          if src do
            ["snapshot"] ++ if(m["kind"] == "snapshot", do: ["-r"], else: []) ++ [src]
          else
            ["create"]
          end

        with :ok <- btrfs(["subvolume"] ++ args ++ [tree(stage)]),
             :ok <- limit(tree(stage), m["quota_gib"]),
             :ok <- File.write(meta(stage), Jason.encode!(m)),
             :ok <- File.rename(stage, dest),
             do: {:ok, m}
      after
        if File.dir?(stage) do
          if File.dir?(tree(stage)), do: btrfs(["subvolume", "delete", tree(stage)])
          File.rm(meta(stage))
          File.rmdir(stage)
        end
      end
    else
      true -> {:error, :volume_exists}
      error -> error
    end
  end

  defp limit(path, gib) do
    with :ok <- btrfs(["subvolume", "show", path]) do
      btrfs(["qgroup", "limit", Integer.to_string(gib * @gib), path])
    end
  end

  defp btrfs(args) do
    case System.cmd(Application.get_env(:mjolnir, :volume_btrfs_bin, "btrfs"), args,
           stderr_to_stdout: true
         ) do
      {_, 0} -> :ok
      _ -> {:error, :volume_storage_failed}
    end
  rescue
    ErlangError -> {:error, :volume_storage_failed}
  end

  def resolve(owner, spec) do
    with {:ok, s} when is_map(s) <- parse(spec),
         {:ok, w} <- lookup(owner, s["workspace"]),
         false <- w["kind"] == "snapshot" and s["mode"] == "rw",
         {:ok, data} <- data(owner, s) do
      {:ok, [share(w, "workspace", s["mode"]) | data]}
    else
      true -> {:error, :readonly_snapshot}
      error -> error
    end
  end

  defp data(owner, %{"data" => name} = s) do
    with {:ok, m} <- lookup(s["data_owner"] || owner, name),
         true <- m["owner"] == owner or owner in m["readers"] do
      {:ok, [share(m, "data", "ro")]}
    else
      _ -> {:error, :volume_not_found}
    end
  end

  defp data(_, _), do: {:ok, []}

  defp share(m, tag, mode) do
    path = dir(m["owner"], m["name"])

    %{
      tag: tag,
      shared_dir: tree(path),
      quota: m["quota_gib"],
      opts: [readonly: mode == "ro", writer_lock: if(mode == "rw", do: meta(path))]
    }
  end

  def prepare(_, nil, _, extra), do: {:ok, extra}

  def prepare(owner, spec, id, extra) do
    with true <- Enum.all?(extra, &(&1.tag not in ~w(workspace data scratch))),
         {:ok, s} <- parse(spec),
         {:ok, shares} <- resolve(owner, s),
         :ok <- check_limits(shares),
         path = scratch(id),
         :ok <- ensure_scratch(path, s["scratch_gib"]) do
      {:ok, extra ++ shares ++ [%{tag: "scratch", shared_dir: path, opts: []}]}
    else
      false -> {:error, :reserved_volume_tag}
      error -> error
    end
  end

  defp check_limits(shares) do
    Enum.reduce_while(shares, :ok, fn share, _ ->
      case limit(share.shared_dir, share.quota) do
        :ok -> {:cont, :ok}
        err -> {:halt, err}
      end
    end)
  end

  defp scratch(id), do: Path.join([root(), ".scratch", Base.url_encode64(id)])

  defp ensure_scratch(path, size) do
    with :ok <- File.mkdir_p(Path.dirname(path)),
         :ok <- if(File.dir?(path), do: :ok, else: btrfs(["subvolume", "create", path])) do
      limit(path, size)
    end
  end

  def discard_scratch(id) do
    path = scratch(id)
    if File.dir?(path), do: btrfs(["subvolume", "delete", path]), else: :ok
  end

  def mount_command(spec) do
    {:ok, s} = parse(spec)

    mounts =
      [{"workspace", s["mode"]}, {"scratch", "rw"}] ++
        if(s["data"], do: [{"data", "ro"}], else: [])

    # Systemd and the boot agent can both arrive here during cold resume.
    "exec 9>/run/mjolnir-volumes.lock && flock -w 8 9 && " <>
      Enum.map_join(mounts, " && ", fn {tag, mode} ->
        "test ! -L /#{tag} && mkdir -p /#{tag} && " <>
          "(mountpoint -q /#{tag} || mount -t virtiofs -o #{mode},nodev,nosuid #{tag} /#{tag}) && " <>
          "findmnt -rn -M /#{tag} -t virtiofs -S #{tag} -O #{mode} >/dev/null"
      end)
  end
end
