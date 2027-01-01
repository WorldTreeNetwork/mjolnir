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
            displacement: map() | nil,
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
      # Returned by `put/3` only. Not stored. `previous` is the row this write
      # displaced, `named` is whether any remaining row or extra domain names
      # that VM, `count` is its in-memory write count, and `epoch` identifies
      # this registry process.
      displacement: nil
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

  @doc "Remove the app record. The service VM is not stopped here."
  @spec delete(GenServer.server(), String.t()) :: :ok | {:error, term()}
  def delete(server \\ __MODULE__, app_name) when is_binary(app_name) do
    GenServer.call(server, {:delete, app_name})
  end

  @doc """
  Set (`:set_domain`) or clear (`:remove_domain`, with `nil`) the domain of an
  app, on its row as it is when the registry makes the change and only if
  `actor` may do that to it then. Every other field but `updated_at` stays.

  `{:error, :not_found}` is a missing row and an actor whom `Mjolnir.Policy.App`
  refuses. `{:error, :row_identity}`: the stored record that would be replaced
  is absent, not readable, or another app's. `{:error, :invalid_edit}`: the
  action and the domain are not one of the two pairs above, or the domain is no
  valid UTF-8. After an error of this function nothing was changed.
  """
  @spec set_domain(GenServer.server(), String.t(), String.t() | nil, atom(), map() | nil) ::
          {:ok, Entry.t()} | {:error, term()}
  def set_domain(server \\ __MODULE__, app_name, domain, action, actor)
      when is_binary(app_name) do
    GenServer.call(server, {:set_domain, app_name, domain, action, actor})
  end

  @doc """
  In-memory write count for `vm_id` and this process's epoch.

  The count rises on every successful write whose stored row names that VM.
  A restarted registry has a new epoch and a zero count.
  """
  @spec generation(GenServer.server(), String.t()) ::
          {:ok, %{count: non_neg_integer(), epoch: reference()}} | {:error, :incomplete_load}
  def generation(server \\ __MODULE__, vm_id) when is_binary(vm_id) do
    GenServer.call(server, {:generation, vm_id})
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
    load = load_from_disk(dir, table, Keyword.get(opts, :ls, &File.ls/1))

    {:ok,
     %{
       dir: dir,
       table: table,
       counts: %{},
       epoch: make_ref(),
       load: load,
       rename: Keyword.get(opts, :rename, &File.rename/2)
     }}
  end

  @impl true
  def handle_call({:put, app_name, %{expected_vm: expected} = attrs}, from, state) do
    case lookup(state.table, app_name) do
      %{service_vm_id: ^expected} ->
        handle_call({:put, app_name, Map.delete(attrs, :expected_vm)}, from, state)

      _ ->
        {:reply, {:error, :deployment_changed}, state}
    end
  end

  def handle_call({:put, app_name, attrs}, _from, %{dir: dir, table: table} = state) do
    existing = lookup(table, app_name)
    entry = build_entry(app_name, attrs, existing)

    case write_atomic(entry, dir) do
      :ok ->
        :ets.insert(table, {app_name, entry})
        state = bump(state, entry.service_vm_id)
        meta = %{displacement(table, existing, state) | domain: entry.custom_domain}
        reply = {:ok, %{entry | displacement: meta}}
        {:reply, reply, state}

      {:error, _} = err ->
        Logger.error("Deploy.Registry put failed for #{app_name}: #{inspect(err)}")
        {:reply, err, state}
    end
  end

  # The order is the rule: the row, the policy, whose record is stored, the
  # file, and only then the table and the count.
  def handle_call({:set_domain, app_name, domain, action, actor}, _from, state)
      when (action == :set_domain and is_binary(domain) and domain != "") or
             (action == :remove_domain and is_nil(domain)) do
    %{dir: dir, table: table, rename: rename} = state

    # A domain that JSON cannot hold would end the registry at the writer.
    with {:text, true} <- {:text, is_nil(domain) or String.valid?(domain)},
         {:row, %Entry{} = current} <- {:row, lookup(table, app_name)},
         {:policy, :ok} <- {:policy, Mjolnir.Policy.App.authorize(action, actor, current)},
         {:record, {:ok, %Entry{app_name: ^app_name}}} <- {:record, read_record(dir, app_name)},
         entry = %{current | custom_domain: domain, updated_at: System.os_time(:second)},
         :ok <- write_atomic(entry, dir, rename) do
      :ets.insert(table, {app_name, entry})
      {:reply, {:ok, entry}, bump(state, entry.service_vm_id)}
    else
      {:text, false} ->
        {:reply, {:error, :invalid_edit}, state}

      {:row, nil} ->
        {:reply, {:error, :not_found}, state}

      {:policy, :error} ->
        {:reply, {:error, :not_found}, state}

      {:record, found} ->
        problem =
          case found do
            {:ok, %Entry{app_name: other}} -> "the stored record is of #{inspect(other)}"
            {:error, reason} -> "the stored record: #{record_problem(reason)}"
          end

        Logger.error("Deploy.Registry row_identity for #{inspect(app_name)}: #{problem}")
        {:reply, {:error, :row_identity}, state}

      {:error, _} = err ->
        {:reply, err, state}
    end
  end

  # Answered, because a call without a clause would end the registry and with it
  # every count.
  def handle_call({:set_domain, _app_name, _domain, _action, _actor}, _from, state) do
    {:reply, {:error, :invalid_edit}, state}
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
    {:reply, remove_record(dir, table, app_name), state}
  end

  # A record that did not load may name any VM, so this epoch vouches for none.
  def handle_call({:generation, _vm_id}, _from, %{load: {:incomplete, _skipped}} = state) do
    {:reply, {:error, :incomplete_load}, state}
  end

  def handle_call({:generation, vm_id}, _from, %{counts: counts, epoch: epoch} = state) do
    {:reply, {:ok, %{count: Map.get(counts, canonical(vm_id), 0), epoch: epoch}}, state}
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

  defp build_entry(app_name, attrs, existing) do
    domain =
      if Map.has_key?(attrs, :custom_domain),
        do: Map.get(attrs, :custom_domain),
        else: existing && existing.custom_domain

    %Entry{
      app_name: app_name,
      release_snapshot: Map.fetch!(attrs, :release_snapshot),
      service_vm_id: Map.get(attrs, :service_vm_id),
      url: stored_url(attrs, domain),
      custom_domain: domain,
      port: Map.get(attrs, :port),
      owner_id: Map.get(attrs, :owner_id),
      stateful: Map.get(attrs, :stateful, false) == true,
      guest_kind: Map.get(attrs, :guest_kind),
      guest_pin: Map.get(attrs, :guest_pin),
      image_digest: Map.get(attrs, :image_digest),
      image_path: Map.get(attrs, :image_path),
      updated_at: Map.get(attrs, :updated_at, System.os_time(:second))
    }
  end

  # The microkernel asks for the URL of the domain this write stored. The
  # flags themselves are not entry fields, so they never reach the file.
  defp stored_url(attrs, domain) do
    cond do
      Map.get(attrs, :url_from_domain) == true and is_binary(domain) and domain != "" ->
        "https://#{domain}"

      Map.get(attrs, :url_from_domain) == true ->
        Map.get(attrs, :guest_url) || Map.get(attrs, :url)

      true ->
        Map.get(attrs, :url)
    end
  end

  defp bump(state, vm_id) when is_binary(vm_id) do
    id = canonical(vm_id)
    %{state | counts: Map.update(state.counts, id, 1, &(&1 + 1))}
  end

  defp bump(state, _), do: state

  defp displacement(table, existing, %{counts: counts, epoch: epoch}) do
    previous_id = existing && existing.service_vm_id

    {named, count} =
      if is_binary(previous_id) and previous_id != "" do
        id = canonical(previous_id)
        rows = table |> :ets.tab2list() |> Enum.map(fn {_k, v} -> v end)
        {names_vm?(rows, id), Map.get(counts, id, 0)}
      else
        {false, 0}
      end

    %{previous: existing, named: named, count: count, epoch: epoch, domain: nil}
  end

  # Domain is filled by the caller from the stored entry. Kept here so the
  # map shape is stable; `commit` reads `entry.custom_domain`.
  @doc false
  def names_vm?(rows, canonical_id) do
    Enum.any?(rows, fn row ->
      is_binary(row.service_vm_id) and canonical(row.service_vm_id) == canonical_id
    end) or extra_names?(canonical_id, rows)
  end

  defp extra_names?(canonical_id, rows) do
    Application.get_env(:mjolnir, :gateway_extra_domains, [])
    |> List.wrap()
    |> Enum.any?(fn
      entry when is_map(entry) ->
        id = extra_vm(entry, rows)
        is_binary(id) and canonical(id) == canonical_id

      _ ->
        false
    end)
  end

  defp extra_vm(entry, rows) do
    Map.get(entry, :vm_id) || Map.get(entry, "vm_id") ||
      resolve_extra_app(Map.get(entry, :app_name) || Map.get(entry, "app_name"), rows)
  end

  defp resolve_extra_app(name, rows) when is_binary(name) do
    Enum.find_value(rows, fn row ->
      if row.app_name == name, do: row.service_vm_id
    end)
  end

  defp resolve_extra_app(_, _), do: nil

  defp canonical(vm_id) when is_binary(vm_id), do: Mjolnir.VmId.storage_id(vm_id)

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
    _ = app_name
    write_atomic(entry, dir, &File.rename/2)
  end

  defp write_atomic(%Entry{app_name: app_name} = entry, dir, rename) do
    json = entry_to_json(entry)
    tmp = tmp_path(dir, app_name)
    final = record_path(dir, app_name)

    with {:ok, io} <- :file.open(tmp, [:raw, :write, :binary]),
         :ok <- :file.write(io, json),
         :ok <- :file.sync(io),
         :ok <- :file.close(io),
         :ok <- rename.(tmp, final) do
      :ok
    else
      error ->
        _ = File.rm(tmp)
        {:error, error}
    end
  end

  # The record a write for `app_name` would replace, read as a start reads it.
  defp read_record(dir, app_name) do
    with {:ok, bin} <- File.read(record_path(dir, app_name)),
         {:ok, map} <- Jason.decode(bin) do
      entry_from_map(map)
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
         updated_at: updated_at
       }}
    else
      _ -> {:error, :invalid_record}
    end
  end

  # `:complete`, or `{:incomplete, skipped}` when the listing failed, whatever the
  # error, or when `skipped` of the listed records gave no row.
  defp load_from_disk(dir, table, ls) do
    case ls.(dir) do
      {:ok, entries} ->
        entries
        |> Enum.filter(&String.ends_with?(&1, ".json"))
        |> Enum.count(&(not load_one(Path.join(dir, &1), table)))
        |> case do
          0 -> :complete
          skipped -> incomplete(skipped)
        end

      {:error, reason} ->
        Logger.error("Deploy.Registry could not list #{dir}: #{inspect(reason)}")
        incomplete(0)
    end
  end

  defp incomplete(skipped) do
    Logger.error(
      "Deploy.Registry: load incomplete (#{skipped} skipped); a routed deploy that has not " <>
        "yet read its write count keeps its previous VM, until the registry starts with a " <>
        "complete load"
    )

    {:incomplete, skipped}
  end

  defp record_problem(%Jason.DecodeError{position: pos}), do: "invalid json at #{pos}"
  defp record_problem(reason) when is_atom(reason), do: Atom.to_string(reason)
  defp record_problem(_reason), do: "invalid record"

  # Whether the file gave a row.
  defp load_one(path, table) do
    with {:ok, bin} <- File.read(path),
         {:ok, map} <- Jason.decode(bin),
         {:ok, entry} <- entry_from_map(map) do
      :ets.insert(table, {entry.app_name, entry})
    else
      {:error, reason} ->
        Logger.warning("Deploy.Registry skipping #{path}: #{record_problem(reason)}")
        false
    end
  end
end
