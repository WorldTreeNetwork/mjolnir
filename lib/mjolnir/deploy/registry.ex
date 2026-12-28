defmodule Mjolnir.Deploy.Registry do
  @moduledoc """
  Durable per-app deployment registry. One JSON file per app under
  `<deploy_state_dir>/registry/<slug>.json`; an in-process ETS table mirrors
  the files for fast reads.

  ## Guarantees

  - **Atomic on-disk writes**: writes go to `<slug>.json.tmp`, are fsynced,
    then renamed over the final path.
  - **Cache coherence**: ETS is updated after the file rename succeeds.
  - **Fault-tolerant init**: unreadable or malformed JSON files are skipped
    (logged as warnings) so a single bad file cannot crash startup.

  ## Isolation

  Each GenServer instance owns a **private** (anonymous) ETS table — no
  globally-named table. This lets tests run `async: true` without clashing.
  """

  use GenServer
  require Logger

  @default_state_dir "/var/lib/mjolnir/deploy/registry"

  defmodule Entry do
    @moduledoc "A single app's current deployment record."

    @type t :: %__MODULE__{
            app_name: String.t(),
            release_snapshot: String.t(),
            service_vm_id: String.t() | nil,
            url: String.t() | nil,
            custom_domain: String.t() | nil,
            port: pos_integer() | nil,
            owner_id: String.t() | nil,
            stateful: boolean(),
            guest_kind: String.t() | nil,
            guest_pin: String.t() | nil,
            image_digest: String.t() | nil,
            image_path: String.t() | nil,
            retiring: [String.t()],
            updated_at: integer()
          }

    @enforce_keys [:app_name, :release_snapshot, :updated_at]
    defstruct [
      :app_name,
      :release_snapshot,
      :service_vm_id,
      :url,
      # Custom domain (fqdn, e.g. "zine.identikey.io") this app is served under.
      # Optional; drives gateway local-route generation (Mjolnir.Gateway.Routes).
      :custom_domain,
      # Internal app port inside the VM (e.g. 3000). Optional; the route backend
      # is "#{guest_ip}:#{port}".
      :port,
      # The user_id that deployed this app. Drives Mjolnir.Policy.App, which
      # gates redeploy and domain retargeting (mjolnir-xuv). nil means a legacy
      # entry written before ownership existed: Policy.App denies those to
      # regular users and allows only localhost, matching Policy.VM's treatment
      # of nil-owner VMs. Back-fill rather than relaxing the policy.
      :owner_id,
      :updated_at,
      # bun-microkernel releases: the guest kind ("bun-microkernel"), the
      # immutable pin the image was packed from, and the image itself. nil for
      # a Linux release, whose release_snapshot is what boots.
      :guest_kind,
      :guest_pin,
      :image_digest,
      :image_path,
      # Adopted stateful app (B0 hive, etc.). Deploy.Runtime refuses cutover
      # unless `:force`. Default false so existing JSON files stay deployable.
      stateful: false,
      # Previous service VMs still possibly served. Stopped only after a
      # confirmed publication in which no host points at them. Missing on
      # records written before this field existed.
      retiring: []
    ]
  end

  ## Public API

  @spec start_link(keyword()) :: GenServer.on_start()
  def start_link(opts \\ []) do
    name = Keyword.get(opts, :name, __MODULE__)
    GenServer.start_link(__MODULE__, opts, name: name)
  end

  @doc "Upsert a deployment entry. Stamps `updated_at` to current unix time."
  @spec put(GenServer.server(), String.t(), map()) :: {:ok, Entry.t()} | {:error, term()}
  def put(server \\ __MODULE__, app_name, attrs) when is_binary(app_name) and is_map(attrs) do
    GenServer.call(server, {:put, app_name, attrs})
  end

  @doc "Look up an entry by app name. Returns `{:ok, entry}` or `{:error, :not_found}`."
  @spec get(GenServer.server(), String.t()) :: {:ok, Entry.t()} | {:error, :not_found}
  def get(server \\ __MODULE__, app_name) when is_binary(app_name) do
    GenServer.call(server, {:get, app_name})
  end

  @doc "All entries, in unspecified order."
  @spec list(GenServer.server()) :: [Entry.t()]
  def list(server \\ __MODULE__) do
    GenServer.call(server, :list)
  end

  @doc """
  Retire the current VM and keep the record until `retiring` is empty.

  A record with no current VM and an empty list is removed. Repeating the
  call does not duplicate ids.
  """
  @spec delete(GenServer.server(), String.t()) :: :ok | {:error, term()}
  def delete(server \\ __MODULE__, app_name) when is_binary(app_name) do
    GenServer.call(server, {:delete, app_name})
  end

  @doc """
  Drop `ids` from the retiring list, re-reading it first so a concurrent
  addition stays. A tombstone with nothing left is removed.
  """
  @spec complete_retirement(GenServer.server(), String.t(), [String.t()]) :: :ok
  def complete_retirement(server \\ __MODULE__, app_name, ids)
      when is_binary(app_name) and is_list(ids) do
    GenServer.call(server, {:complete_retirement, app_name, ids})
  end

  ## GenServer

  @impl true
  def init(opts) do
    dir =
      Keyword.get(
        opts,
        :dir,
        Application.get_env(:mjolnir, :deploy_state_dir, @default_state_dir)
      )

    table = :ets.new(:deploy_registry, [:set, :protected, read_concurrency: true])

    :ok = ensure_dir(dir)
    load_from_disk(dir, table)

    {:ok, %{dir: dir, table: table}}
  end

  @impl true
  def handle_call({:put, app_name, attrs}, _from, %{dir: dir, table: table} = state) do
    existing = lookup(table, app_name)

    case assemble(app_name, attrs, existing) do
      {:error, :cutover_pending} = err ->
        {:reply, err, state}

      {:ok, entry} ->
        case write_atomic(entry, dir) do
          :ok ->
            :ets.insert(table, {app_name, entry})
            {:reply, {:ok, entry}, state}

          {:error, _} = err ->
            Logger.error("Deploy.Registry put failed for #{app_name}: #{inspect(err)}")
            {:reply, err, state}
        end
    end
  end

  def handle_call({:get, app_name}, _from, %{table: table} = state) do
    result =
      case :ets.lookup(table, app_name) do
        [{^app_name, entry}] -> {:ok, entry}
        [] -> {:error, :not_found}
      end

    {:reply, result, state}
  end

  def handle_call(:list, _from, %{table: table} = state) do
    entries = table |> :ets.tab2list() |> Enum.map(fn {_k, v} -> v end)
    {:reply, entries, state}
  end

  def handle_call({:delete, app_name}, _from, %{dir: dir, table: table} = state) do
    reply =
      case lookup(table, app_name) do
        nil ->
          remove_record(dir, table, app_name)

        %Entry{service_vm_id: nil, retiring: []} ->
          remove_record(dir, table, app_name)

        %Entry{} = entry ->
          retiring = add_old(entry.retiring, entry.service_vm_id, nil)

          tombstone = %{
            entry
            | service_vm_id: nil,
              retiring: retiring,
              updated_at: System.os_time(:second)
          }

          case write_atomic(tombstone, dir) do
            :ok ->
              :ets.insert(table, {app_name, tombstone})
              :ok

            {:error, _} = err ->
              err
          end
      end

    {:reply, reply, state}
  end

  def handle_call({:complete_retirement, app_name, ids}, _from, %{dir: dir, table: table} = state) do
    reply =
      case lookup(table, app_name) do
        nil ->
          :ok

        %Entry{} = entry ->
          retiring = Enum.reject(entry.retiring, &(&1 in ids))
          updated = %{entry | retiring: retiring}

          if retiring == [] and is_nil(updated.service_vm_id) do
            remove_record(dir, table, app_name)
          else
            case write_atomic(updated, dir) do
              :ok ->
                :ets.insert(table, {app_name, updated})
                :ok

              {:error, _} = err ->
                err
            end
          end
      end

    {:reply, reply, state}
  end

  ## Internals

  defp lookup(table, app_name) do
    case :ets.lookup(table, app_name) do
      [{^app_name, entry}] -> entry
      [] -> nil
    end
  end

  defp remove_record(dir, table, app_name) do
    path = record_path(dir, app_name)

    reply =
      case File.rm(path) do
        :ok -> :ok
        {:error, :enoent} -> :ok
        {:error, _} = err -> err
      end

    :ets.delete(table, app_name)
    reply
  end

  defp assemble(app_name, attrs, existing) do
    retire? = Map.get(attrs, :retire_previous, false) == true
    explicit? = Map.has_key?(attrs, :retiring)
    attrs = Map.drop(attrs, [:retire_previous])

    cond do
      (retire? and existing) && length(existing.retiring) >= 2 ->
        {:error, :cutover_pending}

      true ->
        entry = build_entry(app_name, attrs)
        new_id = entry.service_vm_id

        retiring =
          cond do
            retire? ->
              add_old(
                if(existing, do: existing.retiring, else: []),
                existing && existing.service_vm_id,
                new_id
              )

            explicit? ->
              normalize_ids(Map.get(attrs, :retiring)) |> Enum.reject(&(&1 == new_id))

            existing ->
              existing.retiring

            true ->
              []
          end

        {:ok, %{entry | retiring: retiring}}
    end
  end

  defp add_old(list, old, new) do
    list = normalize_ids(list)

    cond do
      not is_binary(old) -> list
      old == new -> list
      old in list -> list
      true -> list ++ [old]
    end
    |> Enum.reject(&(&1 == new))
  end

  defp normalize_ids(list) when is_list(list), do: Enum.filter(list, &is_binary/1)
  defp normalize_ids(_), do: []

  defp build_entry(app_name, attrs) do
    %Entry{
      app_name: app_name,
      release_snapshot: Map.fetch!(attrs, :release_snapshot),
      service_vm_id: Map.get(attrs, :service_vm_id),
      url: Map.get(attrs, :url),
      custom_domain: Map.get(attrs, :custom_domain),
      port: Map.get(attrs, :port),
      owner_id: Map.get(attrs, :owner_id),
      stateful: Map.get(attrs, :stateful, false) == true,
      guest_kind: Map.get(attrs, :guest_kind),
      guest_pin: Map.get(attrs, :guest_pin),
      image_digest: Map.get(attrs, :image_digest),
      image_path: Map.get(attrs, :image_path),
      retiring: [],
      updated_at: Map.get(attrs, :updated_at, System.os_time(:second))
    }
  end

  defp ensure_dir(dir) do
    File.mkdir_p(dir)
  end

  defp safe_slug(app_name) do
    app_name
    |> String.downcase()
    |> String.replace(~r/[^a-z0-9_-]/, "_")
  end

  defp record_path(dir, app_name), do: Path.join(dir, safe_slug(app_name) <> ".json")
  defp tmp_path(dir, app_name), do: Path.join(dir, safe_slug(app_name) <> ".json.tmp")

  defp write_atomic(%Entry{app_name: app_name} = entry, dir) do
    json = entry_to_json(entry)
    tmp = tmp_path(dir, app_name)
    final = record_path(dir, app_name)

    with {:ok, io} <- :file.open(tmp, [:raw, :write, :binary]),
         :ok <- :file.write(io, json),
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

  defp entry_to_json(%Entry{} = entry) do
    Jason.encode!(%{
      "app_name" => entry.app_name,
      "release_snapshot" => entry.release_snapshot,
      "service_vm_id" => entry.service_vm_id,
      "url" => entry.url,
      "custom_domain" => entry.custom_domain,
      "port" => entry.port,
      "owner_id" => entry.owner_id,
      "stateful" => entry.stateful,
      "guest_kind" => entry.guest_kind,
      "guest_pin" => entry.guest_pin,
      "image_digest" => entry.image_digest,
      "image_path" => entry.image_path,
      "retiring" => entry.retiring,
      "updated_at" => entry.updated_at
    })
  end

  defp entry_from_map(map) do
    with %{"app_name" => app_name, "release_snapshot" => snap, "updated_at" => updated_at}
         when is_binary(app_name) and is_binary(snap) and is_integer(updated_at) <- map do
      {:ok,
       %Entry{
         app_name: app_name,
         release_snapshot: snap,
         service_vm_id: Map.get(map, "service_vm_id"),
         url: Map.get(map, "url"),
         # Backward compatible: old files predate these keys; Map.get → nil.
         custom_domain: Map.get(map, "custom_domain"),
         port: Map.get(map, "port"),
         # nil here means a pre-ownership entry. Policy.App treats that as
         # "localhost only" rather than "anyone", so a legacy file fails closed.
         owner_id: Map.get(map, "owner_id"),
         stateful: Map.get(map, "stateful", false) == true,
         guest_kind: Map.get(map, "guest_kind"),
         guest_pin: Map.get(map, "guest_pin"),
         image_digest: Map.get(map, "image_digest"),
         image_path: Map.get(map, "image_path"),
         retiring: normalize_ids(Map.get(map, "retiring")),
         updated_at: updated_at
       }}
    else
      _ -> {:error, :invalid_record}
    end
  end

  defp load_from_disk(dir, table) do
    case File.ls(dir) do
      {:ok, entries} ->
        entries
        |> Enum.filter(&String.ends_with?(&1, ".json"))
        |> Enum.each(&load_one(Path.join(dir, &1), table))

      {:error, :enoent} ->
        :ok

      {:error, reason} ->
        Logger.error("Deploy.Registry could not list #{dir}: #{inspect(reason)}")
    end
  end

  defp record_problem(%Jason.DecodeError{position: pos}), do: "invalid json at #{pos}"
  defp record_problem(reason) when is_atom(reason), do: Atom.to_string(reason)
  defp record_problem(_reason), do: "invalid record"

  defp load_one(path, table) do
    with {:ok, bin} <- File.read(path),
         {:ok, map} <- Jason.decode(bin),
         {:ok, entry} <- entry_from_map(map) do
      :ets.insert(table, {entry.app_name, entry})
    else
      {:error, reason} ->
        Logger.warning("Deploy.Registry skipping #{path}: #{record_problem(reason)}")
    end
  end
end
