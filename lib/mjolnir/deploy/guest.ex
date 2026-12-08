defmodule Mjolnir.Deploy.Guest do
  @moduledoc """
  Resolves a deploy's `[guest]` table against the host catalog, before the build.

  A plan with no `guest` is a Linux service, exactly as before
  `add-bun-microkernel-guest`. A plan whose `[guest] base` the catalog records
  as kind `linux` is also a Linux service. A base of kind `bun-microkernel`
  resolves here to a pin, an entry file and the file globs the builder packs.

  Every refusal happens here, so none of them starts a build VM:

    - a base not in the catalog (`{:base_not_in_catalog, base}`)
    - a `start_command` other than `bun <file>` or `bun run <file>`
      (`{:command_not_bun, cmd}`)
    - an entry that is absolute or climbs out of `/app` (`{:path_not_relative, p}`)
    - a `runtime` that is not `bun@X.Y.Z` (`{:runtime_not_exact, runtime}` or
      `{:runtime_not_bun, runtime}`)
    - a Bun version the host has no pin for
      (`{:bun_version_unavailable, want, have}`)
    - a pin whose Bun differs from `runtime` (`{:runtime_pin_mismatch, want, got}`)
    - a memory request below the kind's floor (`{:memory_below_floor, mb}`)

  The catalog module is `Mjolnir.BunMicrokernel.Catalog` unless the
  `:bun_catalog` application env or the `:catalog` option names another (tests
  pass fakes).
  """

  @default_memory_mb 128
  @memory_floor_mb 64

  @type resolved :: %{
          kind: :bun_microkernel,
          base: String.t(),
          pin: map(),
          entry: String.t(),
          files: [String.t()],
          memory_mb: pos_integer() | nil
        }

  @doc "Default service memory for a microkernel guest, in MB."
  def default_memory_mb, do: @default_memory_mb

  @doc "Smallest service memory a microkernel guest accepts, in MB."
  def memory_floor_mb, do: @memory_floor_mb

  @doc "The catalog module in effect."
  def catalog(opts \\ []) do
    Keyword.get(opts, :catalog) ||
      Application.get_env(:mjolnir, :bun_catalog, Mjolnir.BunMicrokernel.Catalog)
  end

  @doc """
  Resolve `plan.guest` (if any). Returns `{:ok, nil}` for a Linux service,
  `{:ok, resolved}` for a microkernel service, or `{:error, reason}`.
  """
  @spec resolve(map(), keyword()) :: {:ok, resolved() | nil} | {:error, term()}
  def resolve(plan, opts \\ []) do
    case Map.get(plan, :guest) do
      nil -> {:ok, nil}
      %{base: base} = guest -> resolve_base(plan, guest, base, catalog(opts))
    end
  end

  defp resolve_base(plan, guest, base, catalog) do
    case catalog.kind(base) do
      {:ok, :linux} ->
        {:ok, nil}

      {:ok, :bun_microkernel} ->
        runtime = normalize_runtime(Map.get(plan, :runtime))

        with {:ok, entry} <- catalog.parse_command(Map.fetch!(plan, :start_command)),
             :ok <- catalog.validate_rel(entry),
             :ok <- validate_files(catalog, Map.get(guest, :files, [])),
             :ok <- check_runtime(runtime),
             {:ok, memory_mb} <- check_memory(Map.get(plan, :memory_mb)),
             {:ok, pin} <- catalog.resolve(base, runtime) do
          {:ok,
           %{
             kind: :bun_microkernel,
             base: base,
             pin: pin,
             entry: entry,
             files: Map.get(guest, :files, []),
             memory_mb: memory_mb
           }}
        end

      {:ok, other} ->
        {:error, {:unsupported_guest_kind, other}}

      {:error, _} = error ->
        error
    end
  end

  defp validate_files(catalog, files) do
    Enum.reduce_while(files, :ok, fn file, :ok ->
      case catalog.validate_rel(file) do
        :ok -> {:cont, :ok}
        error -> {:halt, error}
      end
    end)
  end

  @doc """
  Service memory for a microkernel deploy: the request (`X-Memory-MB`), else
  the manifest's `memory_mb`, else #{@default_memory_mb}. Below #{@memory_floor_mb}
  is an error.
  """
  @spec service_memory(pos_integer() | nil, pos_integer() | nil) ::
          {:ok, pos_integer()} | {:error, {:memory_below_floor, integer()}}
  def service_memory(requested, manifest) do
    check_memory(requested || manifest || @default_memory_mb)
  end

  defp check_memory(nil), do: {:ok, nil}
  defp check_memory(mb) when is_integer(mb) and mb >= @memory_floor_mb, do: {:ok, mb}
  defp check_memory(mb), do: {:error, {:memory_below_floor, mb}}

  defp normalize_runtime(nil), do: nil
  defp normalize_runtime(""), do: nil
  defp normalize_runtime(runtime) when is_binary(runtime), do: String.trim(runtime)

  @doc """
  `runtime` for a microkernel guest: nil or exactly `bun@X.Y.Z`. `bun@latest`,
  ranges and partial versions are refused, so a deploy never changes Bun
  without an edit to the manifest.
  """
  @spec check_runtime(String.t() | nil) :: :ok | {:error, term()}
  def check_runtime(nil), do: :ok

  def check_runtime("bun@" <> version = runtime) do
    if Regex.match?(~r/\A\d+\.\d+\.\d+\z/, version),
      do: :ok,
      else: {:error, {:runtime_not_exact, runtime}}
  end

  def check_runtime(runtime), do: {:error, {:runtime_not_bun, runtime}}

  @doc "Human-readable lines for a guest refusal. `nil` for reasons this module does not own."
  @spec describe(term()) :: [String.t()] | nil
  def describe({:base_not_in_catalog, base}),
    do: [~s(error: base "#{base}" is not in this host's catalog)]

  def describe({:command_not_bun, cmd}),
    do: [
      ~s(error: start_command "#{cmd}" is not "bun <file>" or "bun run <file>"),
      "note: the bun-microkernel guest has no shell; start_command names the entry file"
    ]

  def describe({:path_not_relative, path}),
    do: [~s(error: "#{path}" must be relative to /app, without ".." or a leading "/")]

  def describe({:runtime_not_exact, runtime}),
    do: [
      ~s(error: runtime "#{runtime}" is not an exact Bun version; use bun@X.Y.Z)
    ]

  def describe({:runtime_not_bun, runtime}),
    do: [~s(error: runtime "#{runtime}" is not Bun; the bun-microkernel guest runs bun@X.Y.Z)]

  def describe({:bun_version_unavailable, want, have}),
    do: [
      "error: this host has no bun-microkernel pin for Bun #{want}; " <>
        "it has #{if have == [], do: "none", else: Enum.join(have, ", ")}"
    ]

  def describe({:runtime_pin_mismatch, want, got}),
    do: ["error: runtime asks for Bun #{want} but the named pin runs Bun #{got}"]

  def describe({:memory_below_floor, mb}),
    do: ["error: memory_mb #{mb} is below the bun-microkernel floor of #{@memory_floor_mb} MB"]

  def describe({:unsupported_guest_kind, kind}),
    do: ["error: guest kind #{inspect(kind)} is not deployable"]

  def describe({:invalid_guest_json, base, why}),
    do: [~s(error: catalog entry "#{base}" has an unreadable guest.json: #{inspect(why)})]

  def describe({:guest_kind_mismatch, base, kind}),
    do: [~s(error: base "#{base}" is kind #{kind}, not bun-microkernel)]

  def describe(_), do: nil
end
