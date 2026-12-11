defmodule Mjolnir.BunMicrokernel.Spawn do
  @moduledoc """
  `POST /api/vms` and MCP `spawn_vm` for a base of kind `bun-microkernel`.

  The client selects the entry and the `files` matches under `--path`, packs
  only those as a gzipped tar, and sends it base64 in `app_tar_gz_b64`. This
  module extracts the upload into a private staging directory, validates it
  again, resolves the pin, and either answers a dry run (file list and kernel
  command line) or packs the image and calls `Mjolnir.VM.spawn/1`.

  Request fields (JSON, string keys):

    * `base_image` — catalog alias or pin. Defaults to `bun-microkernel` when
      `kind` is `bun-microkernel`.
    * `kind` — optional; `bun-microkernel` with a base of another kind is an error.
    * `runtime` — optional `bun@X.Y.Z`.
    * `command` — required, `bun <file>` or `bun run <file>`; `<file>` is the entry.
    * `files` — optional list of globs relative to the source root.
    * `port` — the app port, default 3000.
    * `memory_mb` — default 128, at least 64.
    * `vcpus`, `metadata`, `restart_policy` — as for any spawn.
    * `env` — flat object of string values. Values never appear in a
      response, a log line or `spawn_config`.
    * `dry_run` — boolean.
    * `app_tar_gz_b64` — the gzipped tar of the selected files, base64.

  Every error is `{:error, status, body}` where `body` never carries an env value.
  """

  require Logger

  @default_port 3000
  @default_memory_mb 128
  @memory_floor_mb 64
  @memory_max_mb 32_768
  @max_files_globs 64
  @max_env_pairs 128
  @max_env_body 65_536
  @reserved_env_keys ~w(BUN_APP PATH LD_PRELOAD LD_LIBRARY_PATH LD_AUDIT)
  @default_max_unpacked 64 * 1024 * 1024
  @default_max_entries 4096

  @microkernel_fields ~w(command runtime files port app_tar_gz_b64)

  # Fields a microkernel guest cannot honour. Refused, not ignored, so a caller
  # never believes it got something it did not.
  @linux_only_fields ~w(snapshot kernel extra_mounts secrets secrets_mode identity entity_key allow space git_signing preserve_iroh_key)

  @doc "Catalog module (lane B), injectable for tests."
  def catalog,
    do: Application.get_env(:mjolnir, :bun_microkernel_catalog, Mjolnir.BunMicrokernel.Catalog)

  @doc "Image module (lane B), injectable for tests."
  def image,
    do: Application.get_env(:mjolnir, :bun_microkernel_image, Mjolnir.BunMicrokernel.Image)

  defp vm_mod, do: Application.get_env(:mjolnir, :bun_microkernel_vm, Mjolnir.VM)

  @doc """
  Decide which path a spawn request takes.

  `env_present?` says whether the caller sent an `env` object (it is held
  outside `params` once parsed). Returns `:linux` (today's path, untouched),
  `{:bun_microkernel, base}`, or `{:error, status, body}`.
  """
  @spec route(map(), boolean()) ::
          :linux | {:bun_microkernel, String.t()} | {:error, pos_integer(), map()}
  def route(params, env_present? \\ false) do
    kind = params["kind"]
    base = params["base_image"]
    mk_fields? = env_present? or Enum.any?(@microkernel_fields, &Map.has_key?(params, &1))

    cond do
      kind == "unikernel" and mk_fields? ->
        err(
          400,
          "microkernel_fields_need_bun_microkernel",
          "command, runtime, files, port, env and an app upload are for a base of kind bun-microkernel"
        )

      kind == "unikernel" ->
        :linux

      kind not in [nil, "linux", "bun-microkernel"] ->
        err(400, "kind must be linux, unikernel or bun-microkernel")

      not is_nil(base) and not is_binary(base) ->
        err(400, "base_image must be a string")

      is_nil(base) and kind == "bun-microkernel" ->
        {:bun_microkernel, "bun-microkernel"}

      is_nil(base) and mk_fields? ->
        err(
          400,
          "microkernel_fields_need_bun_microkernel",
          "command, runtime, files, port, env and an app upload need a base of kind bun-microkernel"
        )

      is_nil(base) ->
        :linux

      true ->
        route_base(base, kind, mk_fields?)
    end
  end

  defp route_base(base, kind, mk_fields?) do
    case base_kind(base) do
      {:ok, :bun_microkernel} when kind == "linux" ->
        err(400, "kind_mismatch", "base #{base} is kind bun-microkernel, not linux", %{base: base})

      {:ok, :bun_microkernel} ->
        {:bun_microkernel, base}

      {:ok, other} when kind == "bun-microkernel" or mk_fields? ->
        err(
          400,
          "kind_mismatch",
          "base #{base} is kind #{kind_name(other)}, not bun-microkernel",
          %{
            base: base
          }
        )

      {:ok, _} ->
        :linux

      {:error, {:base_not_in_catalog, _}} when kind == "bun-microkernel" or mk_fields? ->
        err(400, "base_not_in_catalog", ~s(base "#{base}" is not in this host's catalog), %{
          base: base
        })

      {:error, {:invalid_guest_json, _, _}} ->
        err(500, "invalid_guest_json", "base #{base} has an unreadable guest.json", %{base: base})

      {:error, _} when kind == "bun-microkernel" or mk_fields? ->
        err(400, "base_not_in_catalog", ~s(base "#{base}" is not in this host's catalog), %{
          base: base
        })

      # A Linux spawn keeps today's behaviour, including its own error for a
      # missing base.
      {:error, _} ->
        :linux
    end
  end

  defp base_kind(base) do
    mod = catalog()

    if Code.ensure_loaded?(mod) and function_exported?(mod, :kind, 1) do
      mod.kind(base)
    else
      # Catalog not built yet: every base is linux, as before this change.
      {:ok, :linux}
    end
  end

  defp kind_name(:bun_microkernel), do: "bun-microkernel"
  defp kind_name(kind), do: to_string(kind)

  @doc """
  Validate, stage and either dry-run or spawn.

  `env` is the caller's env map (already taken out of the request body).
  Returns `{:ok, :dry_run, body}`, `{:ok, vm}` or `{:error, status, body}`.
  """
  def run(params, base, env, owner_id) do
    with {:ok, req} <- validate(params, base, env) do
      staging = staging_dir()

      try do
        with :ok <- unpack(params["app_tar_gz_b64"], staging),
             {:ok, pin} <- resolve_pin(req.base, req.runtime),
             {:ok, files} <- select(staging, req.entry, req.files) do
          if req.dry_run do
            {:ok, :dry_run, dry_run_body(req, pin, files)}
          else
            pack_and_spawn(req, pin, staging, owner_id)
          end
        end
      after
        _ = File.rm_rf(staging)
      end
    end
  end

  @doc "Validate the request fields. Pure; touches no file."
  def validate(params, base, env) do
    with :ok <- refuse_linux_only(params),
         {:ok, entry} <- command(params["command"]),
         {:ok, files} <- files(params["files"]),
         {:ok, port} <- port(params["port"]),
         {:ok, memory_mb} <- memory(params["memory_mb"]),
         {:ok, runtime} <- runtime(params["runtime"]),
         {:ok, env} <- validate_env(env),
         {:ok, dry_run} <- dry_run(params["dry_run"]),
         {:ok, metadata} <- metadata(params["metadata"]),
         :ok <- upload_present(params["app_tar_gz_b64"]) do
      {:ok,
       %{
         base: base,
         command: params["command"],
         entry: entry,
         files: files,
         port: port,
         memory_mb: memory_mb,
         runtime: runtime,
         env: env,
         dry_run: dry_run,
         vcpus: params["vcpus"],
         metadata: metadata,
         restart_policy: params["restart_policy"]
       }}
    end
  end

  defp refuse_linux_only(params) do
    case Enum.filter(@linux_only_fields, &(Map.get(params, &1) not in [nil, false, []])) do
      [] ->
        :ok

      fields ->
        err(
          400,
          "unsupported_for_bun_microkernel",
          "#{Enum.join(fields, ", ")} not available for a bun-microkernel guest"
        )
    end
  end

  defp command(nil),
    do: err(400, "command_required", "a base of kind bun-microkernel needs command (bun <file>)")

  defp command(cmd) when is_binary(cmd) do
    case parse_command(cmd) do
      {:ok, entry} ->
        case validate_rel(entry) do
          :ok -> {:ok, entry}
          {:error, _} -> err(400, "path_not_relative", "entry #{entry} must be a relative path")
        end

      {:error, _} ->
        err(400, "command_not_bun", "command must be bun <file> or bun run <file>, got #{cmd}", %{
          command: cmd
        })
    end
  end

  defp command(_), do: err(400, "command must be a string")

  defp parse_command(cmd) do
    mod = catalog()

    if Code.ensure_loaded?(mod) and function_exported?(mod, :parse_command, 1),
      do: mod.parse_command(cmd),
      else: local_parse_command(cmd)
  end

  @doc false
  def local_parse_command(cmd) do
    case String.split(cmd, " ", trim: true) do
      ["bun", "run", file] -> {:ok, file}
      ["bun", file] when file != "run" -> {:ok, file}
      _ -> {:error, {:command_not_bun, cmd}}
    end
  end

  defp validate_rel(path) do
    mod = catalog()

    if Code.ensure_loaded?(mod) and function_exported?(mod, :validate_rel, 1),
      do: mod.validate_rel(path),
      else: local_validate_rel(path)
  end

  @doc false
  def local_validate_rel(path) when is_binary(path) do
    cond do
      path == "" -> {:error, {:path_not_relative, path}}
      String.contains?(path, <<0>>) -> {:error, {:path_not_relative, path}}
      String.starts_with?(path, "/") -> {:error, {:path_not_relative, path}}
      ".." in String.split(path, "/") -> {:error, {:path_not_relative, path}}
      true -> :ok
    end
  end

  def local_validate_rel(path), do: {:error, {:path_not_relative, path}}

  defp files(nil), do: {:ok, []}

  defp files(list) when is_list(list) and length(list) <= @max_files_globs do
    Enum.reduce_while(list, {:ok, []}, fn
      glob, {:ok, acc} when is_binary(glob) ->
        case validate_rel(glob) do
          :ok ->
            {:cont, {:ok, [glob | acc]}}

          {:error, _} ->
            {:halt, err(400, "path_not_relative", "files entry #{glob} must be relative")}
        end

      _, _ ->
        {:halt, err(400, "files must be a list of strings")}
    end)
    |> case do
      {:ok, acc} -> {:ok, Enum.reverse(acc)}
      other -> other
    end
  end

  defp files(_), do: err(400, "files must be a list of at most #{@max_files_globs} strings")

  defp port(nil), do: {:ok, @default_port}
  defp port(p) when is_integer(p) and p > 0 and p < 65_536, do: {:ok, p}
  defp port(_), do: err(400, "port must be an integer 1-65535")

  defp memory(nil), do: {:ok, @default_memory_mb}

  defp memory(mb) when is_integer(mb) and mb < @memory_floor_mb,
    do:
      err(
        400,
        "memory_below_floor",
        "memory_mb must be at least #{@memory_floor_mb} for bun-microkernel",
        %{
          memory_mb: mb,
          floor: @memory_floor_mb
        }
      )

  defp memory(mb) when is_integer(mb) and mb <= @memory_max_mb, do: {:ok, mb}

  defp memory(_),
    do: err(400, "memory_mb must be an integer #{@memory_floor_mb}-#{@memory_max_mb}")

  defp runtime(nil), do: {:ok, nil}

  defp runtime(r) when is_binary(r) do
    if Regex.match?(~r/\Abun@\d+\.\d+\.\d+\z/, r),
      do: {:ok, r},
      else: err(400, "runtime_not_exact", "runtime must be bun@X.Y.Z, got #{r}", %{runtime: r})
  end

  defp runtime(_), do: err(400, "runtime must be a string")

  defp dry_run(nil), do: {:ok, false}
  defp dry_run(b) when is_boolean(b), do: {:ok, b}
  defp dry_run(_), do: err(400, "dry_run must be a boolean")

  defp metadata(nil), do: {:ok, nil}

  defp metadata(m) do
    case Mjolnir.API.Validation.validate_metadata(m) do
      {:ok, normalized} -> {:ok, normalized}
      {:error, msg} -> err(400, msg)
    end
  end

  defp upload_present(b) when is_binary(b) and b != "", do: :ok

  defp upload_present(_),
    do:
      err(400, "app_required", "app_tar_gz_b64 (gzipped tar of the entry and files) is required")

  @doc """
  Validate an env map. Errors name the key, never the value.
  """
  def validate_env(nil), do: {:ok, %{}}

  def validate_env(env) when is_map(env) do
    cond do
      map_size(env) > @max_env_pairs ->
        err(400, "env_too_many", "env allows at most #{@max_env_pairs} keys")

      true ->
        result =
          Enum.reduce_while(env, {:ok, 2}, fn {k, v}, {:ok, size} ->
            case env_pair(k, v) do
              :ok -> {:cont, {:ok, size + 6 + byte_size(k) + byte_size(v)}}
              {:error, _, _} = e -> {:halt, e}
            end
          end)

        case result do
          {:ok, size} when size > @max_env_body ->
            err(400, "env_too_large", "env is larger than #{@max_env_body} bytes")

          {:ok, _} ->
            {:ok, env}

          e ->
            e
        end
    end
  end

  def validate_env(_), do: err(400, "env_invalid", "env must be an object of string values")

  defp env_pair(k, v) when is_binary(k) and is_binary(v) do
    cond do
      not Regex.match?(~r/\A[A-Za-z_][A-Za-z0-9_]{0,127}\z/, k) ->
        err(400, "env_key_invalid", "env key #{inspect_key(k)} is not an environment identifier")

      k in @reserved_env_keys ->
        err(400, "env_key_reserved", "env key #{k} is reserved", %{key: k})

      not String.valid?(v) or String.contains?(v, <<0>>) ->
        err(400, "env_value_invalid", "env #{k} must be UTF-8 without NUL", %{key: k})

      true ->
        :ok
    end
  end

  defp env_pair(k, _) when is_binary(k),
    do: err(400, "env_value_invalid", "env #{inspect_key(k)} must be a string")

  defp env_pair(_, _), do: err(400, "env_invalid", "env must be an object of string values")

  defp inspect_key(k) when byte_size(k) <= 128, do: inspect(k)
  defp inspect_key(k), do: inspect(binary_part(k, 0, 128) <> "…")

  # ── Upload ─────────────────────────────────────────────

  defp staging_dir do
    root =
      Application.get_env(
        :mjolnir,
        :bun_microkernel_spawn_staging_dir,
        "/var/lib/mjolnir/bun-microkernel/spawn-staging"
      )

    Path.join(root, Base.url_encode64(:crypto.strong_rand_bytes(12), padding: false))
  end

  @doc """
  Decode, bounded-inflate and extract the upload into `dest` (mode 0700).
  Only regular files are written. Every name is validated as relative.
  """
  def unpack(b64, dest) do
    max = Application.get_env(:mjolnir, :bun_microkernel_spawn_max_bytes, @default_max_unpacked)

    with {:ok, gz} <- decode(b64),
         {:ok, tar} <- gunzip_bounded(gz, max),
         {:ok, entries} <- tar_entries(tar),
         :ok <- check_entries(entries),
         :ok <- File.mkdir_p(Path.dirname(dest)),
         :ok <- File.mkdir(dest),
         :ok <- File.chmod(dest, 0o700) do
      write_entries(entries, dest)
    else
      {:error, status, body} -> {:error, status, body}
      {:error, _reason} -> err(500, "staging_failed", "could not stage the upload")
    end
  end

  defp decode(b64) do
    case Base.decode64(b64, ignore: :whitespace) do
      {:ok, gz} -> {:ok, gz}
      :error -> err(400, "app_invalid", "app_tar_gz_b64 is not base64")
    end
  end

  defp gunzip_bounded(gz, max) do
    z = :zlib.open()

    try do
      :ok = :zlib.inflateInit(z, 31)
      inflate_loop(z, :zlib.safeInflate(z, gz), [], 0, max)
    rescue
      _ -> err(400, "app_invalid", "app_tar_gz_b64 is not a gzipped tar")
    catch
      _, _ -> err(400, "app_invalid", "app_tar_gz_b64 is not a gzipped tar")
    after
      :zlib.close(z)
    end
  end

  defp inflate_loop(z, {status, out}, acc, size, max) do
    size = size + IO.iodata_length(out)

    cond do
      size > max ->
        err(413, "app_too_large", "the unpacked upload is larger than #{max} bytes")

      status == :continue ->
        inflate_loop(z, :zlib.safeInflate(z, []), [acc | out], size, max)

      true ->
        {:ok, IO.iodata_to_binary([acc | out])}
    end
  end

  defp tar_entries(tar) do
    case :erl_tar.extract({:binary, tar}, [:memory]) do
      {:ok, entries} -> {:ok, Enum.map(entries, fn {name, bin} -> {to_string(name), bin} end)}
      {:error, _} -> err(400, "app_invalid", "app_tar_gz_b64 is not a gzipped tar")
    end
  end

  defp check_entries(entries) do
    max = Application.get_env(:mjolnir, :bun_microkernel_spawn_max_entries, @default_max_entries)

    cond do
      length(entries) > max ->
        err(413, "app_too_large", "the upload has more than #{max} files")

      true ->
        Enum.reduce_while(entries, {:ok, MapSet.new()}, fn {name, _}, {:ok, seen} ->
          name = String.trim_leading(name, "./")

          cond do
            local_validate_rel(name) != :ok ->
              {:halt, err(400, "path_not_relative", "upload entry #{name} must be relative")}

            MapSet.member?(seen, name) ->
              {:halt, err(400, "app_invalid", "upload repeats #{name}")}

            true ->
              {:cont, {:ok, MapSet.put(seen, name)}}
          end
        end)
        |> case do
          {:ok, _} -> :ok
          e -> e
        end
    end
  end

  defp write_entries(entries, dest) do
    Enum.reduce_while(entries, :ok, fn {name, bin}, :ok ->
      path = Path.join(dest, String.trim_leading(name, "./"))

      with :ok <- File.mkdir_p(Path.dirname(path)),
           :ok <- File.write(path, bin, [:exclusive]) do
        {:cont, :ok}
      else
        _ -> {:halt, err(400, "app_invalid", "upload entry #{name} could not be staged")}
      end
    end)
  end

  # ── Pin, selection, pack ───────────────────────────────

  defp resolve_pin(base, runtime) do
    case catalog().resolve(base, runtime) do
      {:ok, pin} ->
        {:ok, pin}

      {:error, {:base_not_in_catalog, b}} ->
        err(400, "base_not_in_catalog", ~s(base "#{b}" is not in this host's catalog), %{base: b})

      {:error, {:runtime_not_exact, r}} ->
        err(400, "runtime_not_exact", "runtime must be bun@X.Y.Z, got #{r}", %{runtime: r})

      {:error, {:bun_version_unavailable, want, have}} ->
        err(
          400,
          "bun_version_unavailable",
          "no pin for Bun #{want}; this host has #{Enum.join(have, ", ")}",
          %{want: want, have: have}
        )

      {:error, {:runtime_pin_mismatch, want, pin_version}} ->
        err(
          400,
          "runtime_pin_mismatch",
          "runtime asks for Bun #{want} but the pin has Bun #{pin_version}",
          %{want: want, pin: pin_version}
        )

      {:error, {:guest_kind_mismatch, b, kind}} ->
        err(400, "kind_mismatch", "base #{b} is kind #{kind_name(kind)}, not bun-microkernel", %{
          base: b
        })

      {:error, reason} ->
        Logger.error("bun-microkernel pin resolution failed: #{inspect(reason)}")
        err(400, "pin_resolution_failed", "could not resolve base #{base}")
    end
  end

  defp select(staging, entry, globs) do
    case image().select(staging, entry, globs) do
      {:ok, files} ->
        {:ok, files}

      {:error, {:entry_missing, e}} ->
        err(400, "entry_missing", "entry #{e} is not in the upload", %{entry: e})

      {:error, {:symlink_escape, rel}} ->
        err(400, "symlink_escape", "#{rel} is a symlink out of the source root", %{path: rel})

      {:error, {:path_not_relative, rel}} ->
        err(400, "path_not_relative", "#{rel} must be a relative path", %{path: rel})

      {:error, reason} ->
        Logger.error("bun-microkernel file selection failed: #{inspect(reason)}")
        err(400, "selection_failed", "could not select the app files")
    end
  end

  @doc "The DNS servers a guest is given (lane D's `Boot.dns_servers/0`)."
  def dns_servers do
    boot = Mjolnir.BunMicrokernel.Boot

    if Code.ensure_loaded?(boot) and function_exported?(boot, :dns_servers, 0),
      do: boot.dns_servers(),
      else: Application.get_env(:mjolnir, :guest_dns_servers, ["8.8.8.8", "1.1.1.1"])
  end

  @guest_ip_placeholder "<guest-ip>"

  defp dry_run_body(req, pin, files) do
    cmdline = image().cmdline(pin, %{guest_ip: @guest_ip_placeholder}, req.entry, dns_servers())

    %{
      dry_run: true,
      kind: "bun-microkernel",
      base: req.base,
      alias: Map.get(pin, :alias),
      pin: pin.pin,
      bun_version: Map.get(pin, :bun_version),
      entry: req.entry,
      files: files,
      cmdline: cmdline,
      port: req.port,
      memory_mb: req.memory_mb,
      env_keys: req.env |> Map.keys() |> Enum.sort()
    }
  end

  defp pack_and_spawn(req, pin, staging, owner_id) do
    case image().pack(pin, staging, req.entry, req.files, []) do
      {:ok, packed} ->
        opts =
          %{
            kind: :bun_microkernel,
            base_image: req.base,
            image_path: packed.path,
            guest_pin: pin.pin,
            boot_cmdline: pin.cmdline,
            kernel_sha256: Map.get(pin, :kernel_sha256),
            entry: req.entry,
            port: req.port,
            memory_mb: req.memory_mb,
            owner_id: owner_id,
            env_source: {:static, owner_id, req.env}
          }
          |> put_opt(:vcpus, valid_vcpus(req.vcpus))
          |> put_opt(:metadata, req.metadata)
          |> put_opt(:restart_policy, restart_policy(req.restart_policy))

        case vm_mod().spawn(opts) do
          {:ok, vm} ->
            {:ok, vm}

          {:error, {:memory_below_floor, mb}} ->
            err(400, "memory_below_floor", "memory_mb must be at least #{@memory_floor_mb}", %{
              memory_mb: mb,
              floor: @memory_floor_mb
            })

          {:error, reason} ->
            {:error, :spawn, reason}
        end

      {:error, reason} ->
        Logger.error("bun-microkernel pack failed: #{inspect(reason)}")
        err(500, "pack_failed", "could not pack the image")
    end
  end

  defp put_opt(map, _k, nil), do: map
  defp put_opt(map, k, v), do: Map.put(map, k, v)

  defp valid_vcpus(v) when is_integer(v) and v >= 1 and v <= 64, do: v
  defp valid_vcpus(_), do: nil

  defp restart_policy("never"), do: :never
  defp restart_policy("always"), do: :always
  defp restart_policy(_), do: nil

  defp err(status, error), do: {:error, status, %{error: error}}
  defp err(status, error, message), do: {:error, status, %{error: error, message: message}}

  defp err(status, error, message, extra),
    do: {:error, status, Map.merge(extra, %{error: error, message: message})}
end
