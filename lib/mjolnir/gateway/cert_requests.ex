defmodule Mjolnir.Gateway.CertRequests do
  @moduledoc """
  The names for which the gateway is asked to obtain certificates.

  This process is the only writer of `cert-requests.json`, which sits beside the
  gateway's base configuration. It replaces the file whole and durably, and keeps
  comparing the bytes it holds with the list the running gateway reports to be in
  force, reloading the gateway while they differ.

  Every write carries a new random `write` value, so the digest of the file names
  one write. The gateway runs one load at a time. An answer with that digest is
  therefore about the newest hand-over, and no earlier reload can undo it. A
  request is acknowledged, and a withdrawal is complete, on that evidence alone.

  Names come from the operator's allow-list, `MJOLNIR_CERT_STORE_NAMES`, read when
  the controller starts. While it is empty and no file exists the process is
  dormant: it reads no socket, writes nothing and reloads nothing.

  `allow_list/0`, `listed?/1`, `claim/1` and `unresolved/0` read a published value
  and call no process. The value is in one of three states:

    * *dormant*: the allow-list is empty, the path was confirmed absent, and nothing
      that was published before stands against it;
    * *unresolved*: nothing may rest on a name being absent, and the one-shot
      issue in `Mjolnir.API.Certs` refuses every name. No value counts as this;
    * *resolved*: a *claimed* name is requested or being withdrawn, and the
      one-shot issue refuses those names alone.

  Each start, also one by the supervisor after a crash, first looks once at the
  path, before there is a process, and publishes dormant or unresolved. So the
  value does not depend on the process coming up. The start of the controller does
  not wait for that look, so there is no value for the short time that it takes.
  The process resolves the value after one pass in which it read the path and
  synced what is there.

  One start can overlap another, as when the supervisor is lost during its look and
  started again. So each look takes a number when it begins, and so does the process
  when it comes up. A value is published only with the number that was taken last,
  and no look begins while the process is there. An answer that comes late is
  dropped, and the value is always that of the process there is.

  That rests on one cell of this VM, an `:atomics` reference in a persistent term,
  that holds the last number and the number whose value is in force. Both change
  together in a compare and exchange, which waits for nobody and fails when the
  cell was changed in between. It rests on no lock, on no other process and on no
  name server, and it holds in this VM alone, which is where the value is. That the
  process is there is told by its registered name. Who reads the value waits for
  nothing. The first look of a VM makes the cell, in a process that has nothing else
  to do and that it waits for, so that there is never a second cell.

  What is published outlives the process, but not the controller. A process that
  takes the place of a lost one goes on with the withdrawals whose last write is
  not known to be durable.

  A look at the path that finds less than was published releases no name. Two
  reasons of an unresolved value last until the controller is started anew:
  *unreadable*, when a process that has not resolved the value finds a file that is
  no list, and *lost*, when the file is gone while names from it are published. Under
  either, no look resolves the value, whatever it finds, nothing is written, and
  every request and withdrawal is refused. A restart of this process changes nothing
  in that. The way out is to stop the controller and to withdraw by hand, as in
  `docs/runbooks/application-releases.md`. A look that fails or takes too long has
  found nothing, and is no such case.

  A file that cannot be used under a process that had resolved the value adds the
  names of the allow-list to the claims. Those of them that had no claim are kept
  apart, in `fallback`: they had no request, so they end with the fault.

  Editing the file by hand is not supported. What happens then is defined so that
  the process keeps running, and it is no evidence of a withdrawal.
  """

  use GenServer

  import Bitwise, only: [<<<: 2, >>>: 2, &&&: 2, |||: 2]

  require Logger

  alias Mjolnir.Gateway.{Certs, Config, Serving}

  @file_name "cert-requests.json"
  @published {__MODULE__, :published}
  @cell {__MODULE__, :cell}
  @cell_maker __MODULE__.Cell
  @bytes_max 1024 * 1024
  # What the gateway's JSON reader takes: objects and lists in each other, and
  # numbers that fit a float.
  @depth_max 127
  @number_max trunc(1.7976931348623157e308)
  @rows_max 16
  @allow_max 16
  # The group of the gateway's service user, as in `Mjolnir.Gateway.Certs`.
  @owner {0, 988}
  @withdraw_wait 30_000
  # How long a look at the file may take.
  @read_wait 5_000
  @reader __MODULE__.Reader
  # What a look finds in the place of the record that was lost.
  @gone "no file, and names from it may still be ordered"
  @another "a valid list, and not known to be the one that was lost"

  # How long a renewal waits, in all, for a controller that starts: the look, and
  # as long again for what the application starts before it and beside it.
  @first_wait 2 * @read_wait

  @intervals %{
    # After an agreement is first seen, and from then on.
    again: 5_000,
    period: 60_000,
    # After a reload, until the gateway holds the file.
    poll: 1_000,
    reload_gap: 10_000,
    slow_gap: 300_000,
    tries: 10
  }

  @typedoc """
  Why the value is unresolved: the process has not read the path yet or cannot,
  the bytes are there and are no list, they are not known to be durable, or the
  record of the claimed names was lost, whatever is at the path now.

  `:unreadable` and `:lost` last until the controller is started anew.
  `:unreadable` becomes `:lost` when the file is gone or is a valid list again.
  """
  @type reason :: :not_read | :unreadable | :not_durable | :lost

  @type refusal ::
          :not_listed
          | :unreadable
          | :unwritable
          | :unconfirmed
          | :not_updated
          | :uncertain
          | :unknown
          | :unresolved
          | :full
          | :withdrawal_in_progress
          | :store_unobserved
          | :stored_directory
          | {:old_path_files, String.t()}

  # ── What others read as a value ────────────────────────────────────────────

  @doc "The allow-list of the running controller."
  @spec allow_list() :: [String.t()]
  def allow_list, do: last().allow

  @doc "Whether this controller uses the gateway's store for `fqdn`."
  @spec listed?(term()) :: boolean()
  def listed?(fqdn) do
    case allow_list() do
      [] -> false
      names -> is_binary(fqdn) and normalize(fqdn) in names
    end
  end

  @doc """
  `:requested` or `:withdrawing` for a claimed name, otherwise nil. While the
  value is unresolved, `{:unresolved, reason}` for every name.
  """
  @spec claim(String.t()) :: nil | :requested | :withdrawing | {:unresolved, reason()}
  def claim(fqdn) when is_binary(fqdn) do
    case last() do
      %{state: {:unresolved, _} = unresolved} -> unresolved
      %{claims: claims} when claims == %{} -> nil
      %{claims: claims} -> claims[normalize(fqdn)]
    end
  end

  @doc "Why the value is unresolved, or nil when it is not."
  @spec unresolved() :: nil | reason()
  def unresolved do
    with %{state: {:unresolved, reason}} <- last(), do: reason, else: (_ -> nil)
  end

  @doc """
  All claims as one value, `%{name => :requested | :withdrawing}`, or
  `{:unresolved, reason}`.

  Where this VM has published no value yet, it waits for one, for up to `wait`
  milliseconds. Only the value itself is looked at. That is for the renewal,
  which can be called while the application starts and has no second try. After
  the first publication there is always a value, and nothing waits. `clock` is as
  `clock/0` returns it.
  """
  @spec claims(non_neg_integer(), {(-> integer()), (non_neg_integer() -> term())}) ::
          %{String.t() => :requested | :withdrawing} | {:unresolved, reason()}
  def claims(wait, {now, _} = clock \\ clock()) do
    await_first(now.() + wait, clock)

    case last() do
      %{state: {:unresolved, _} = unresolved} -> unresolved
      %{claims: claims} -> claims
    end
  end

  @doc "The longest that a renewal waits for a controller that starts, in milliseconds."
  @spec first_wait() :: pos_integer()
  def first_wait, do: @first_wait

  @doc "The clock of the machine: what it says in milliseconds, and how to let time pass."
  @spec clock() :: {(-> integer()), (non_neg_integer() -> term())}
  def clock, do: {&now/0, &Process.sleep/1}

  defp await_first(until, {now, sleep} = clock) do
    left = until - now.()

    if left > 0 and not published?() do
      sleep.(1)
      await_first(until, clock)
    end
  end

  defp published?, do: published() != nil

  # What was published last, by this process or by the one before it. No value is
  # never permission.
  @none %{
    state: {:unresolved, :not_read},
    allow: [],
    claims: %{},
    # The claims that are there only because the allow-list has the names.
    fallback: [],
    lasting: [],
    releasing: []
  }

  # The list is that of the setting then, which each start publishes.
  defp last do
    with nil <- published() do
      {allow, _} = parse_allow_list(env(:cert_store_names, nil))
      %{@none | allow: allow}
    end
  end

  defp sticky(%{state: {:unresolved, reason}}) when reason in [:unreadable, :lost], do: reason
  defp sticky(_), do: nil

  # The claims that a request or a withdrawal stands behind.
  defp real_claims(value), do: Map.keys(value.claims) -- value.fallback

  @doc false
  # The process may write under its key again, so the value there is left.
  def forget, do: change(fn {newest, _} -> {newest, 0} end)

  @doc false
  # The key of the value in force, or nil.
  def in_force, do: with({_, shown} when shown > 0 <- word(), do: key(shown), else: (_ -> nil))

  @doc "As `Mjolnir.API.Certs` normalizes a name."
  @spec normalize(String.t()) :: String.t()
  def normalize(fqdn), do: fqdn |> String.trim() |> String.trim_trailing(".") |> String.downcase()

  # ── Calls ──────────────────────────────────────────────────────────────────

  def start_link(opts \\ []) do
    with false <- looked?(opts[:looked]),
         number when number != nil <- begin_look(),
         do: look_ahead(number, opts)

    GenServer.start_link(__MODULE__, opts, name: __MODULE__)
  end

  @doc """
  Look for the first value of this VM, in a process of its own that ends with it.
  Returns that process, and the options for the start of this one after it, which
  then makes no look of its own. Where there is a value, it does not look.

  The caller waits for nothing: it starts a process and returns. All else is done
  in that process.
  """
  @spec look_first(keyword()) :: {pid(), keyword()}
  def look_first(opts) do
    looked = :atomics.new(1, signed: false)

    look =
      spawn(fn ->
        with false <- published?(), number when number != nil <- begin_look() do
          :atomics.put(looked, 1, number)
          look_ahead(number, opts)
        end
      end)

    {look, Keyword.put(opts, :looked, looked)}
  end

  # Whether the look of that mark has published, and nothing has begun since. The
  # options are the same at each restart, and the process has a number itself.
  defp looked?(nil), do: false

  defp looked?(looked) do
    number = :atomics.get(looked, 1)
    number > 0 and word() == {number, number}
  end

  # The process has the word while it is there. It has its name before it takes its
  # number: if that comes after the check here, this number is not given, or is not
  # the newest any more.
  defp begin_look do
    with {number, _} <-
           change(fn {newest, shown} ->
             if Process.whereis(__MODULE__) == nil, do: {newest + 1, shown}
           end),
         do: number
  end

  # The word is `{newest, shown}`: the number that was taken last, and the one whose
  # value is in force, 0 for none. Each number has its value under a key of its own,
  # which only its owner writes. Both numbers are in one cell, so to take a number
  # or to show a value is one step that fails when another came in between.
  # Without a cell no number was taken yet. So who reads the value never waits.
  defp word do
    case :persistent_term.get(@cell, nil) do
      nil -> {0, 0}
      cell -> unpack(:atomics.get(cell, 1))
    end
  end

  defp unpack(word), do: {word >>> 32, word &&& 0xFFFFFFFF}

  # `fun` makes the new word of the one there is, or nil to leave it. It is asked
  # again when the word has changed meanwhile.
  defp change(fun) do
    cell = cell()
    before = :atomics.get(cell, 1)

    with {newest, shown} = word <- fun.(unpack(before)) do
      case :atomics.compare_exchange(cell, 1, before, newest <<< 32 ||| shown) do
        :ok -> word
        _ -> change(fun)
      end
    end
  end

  defp cell do
    with nil <- :persistent_term.get(@cell, nil) do
      make_cell()
      cell()
    end
  end

  # Once in a VM. Only one process can have the name, and it looks again under it.
  defp make_cell do
    {_, ref} =
      spawn_monitor(fn ->
        try do
          Process.register(self(), @cell_maker)
        rescue
          # Another one is at it, and the caller asks again.
          ArgumentError -> :ok
        else
          _ ->
            if :persistent_term.get(@cell, nil) == nil,
              do: :persistent_term.put(@cell, :atomics.new(1, signed: false))
        end
      end)

    receive do: ({:DOWN, ^ref, _, _, _} -> :ok)
  end

  defp key(number), do: {@published, number}

  defp published do
    case word() do
      {_, 0} ->
        nil

      {_, shown} ->
        # It is erased after another one is shown.
        with nil <- :persistent_term.get(key(shown), nil), do: published()
    end
  end

  # `fun` makes the value from the one in force. A look calls this once. The process
  # calls it again with its number, which stays the newest while it is there.
  defp publish_as(number, fun) do
    {_, before} = word()
    :persistent_term.put(key(number), fun.(published() || @none))

    shown =
      change(fn
        {^number, _} -> {number, number}
        _ -> nil
      end)

    # What is in force stays, and nothing else.
    cond do
      before == number -> :ok
      shown == nil -> :persistent_term.erase(key(number))
      before != 0 -> :persistent_term.erase(key(before))
      true -> :ok
    end
  end

  # Before every start of the process. Only an answer that there is no file confirms
  # that. The claims of a process before this one stay, and a file that they came
  # from cannot be told to be gone for good. A reason that lasts stays as well. A
  # dormant value is empty.
  defp look_ahead(number, opts) do
    found = look_at_path(opts)

    publish_as(number, fn before ->
      {allow, absent?} = found || {before.allow, false}

      cond do
        sticky(before) -> %{before | allow: allow}
        absent? and allow == [] and real_claims(before) == [] -> %{@none | state: :dormant}
        true -> %{before | state: {:unresolved, :not_read}, allow: allow}
      end
    end)
  end

  defp look_at_path(opts) do
    %{allow: allow, path: path, fs: fs} = settings = settings(opts)
    {allow, bounded(settings.read_wait, fn -> fs.stat.(path) end) == {:done, {:error, :enoent}}}
  catch
    kind, _ ->
      Logger.error("Gateway.CertRequests: the look before the start failed: #{kind}")
      nil
  end

  defp settings(opts) do
    raw = Keyword.get_lazy(opts, :allow, fn -> env(:cert_store_names, nil) end)
    {allow, ignored} = parse_allow_list(raw, Keyword.get(opts, :allow_max, @allow_max))

    %{
      allow: allow,
      ignored: ignored,
      path: Keyword.get_lazy(opts, :path, &default_path/0),
      read_wait: Keyword.get(opts, :read_wait, @read_wait),
      fs: Map.merge(default_fs(), Map.new(Keyword.get(opts, :fs, [])))
    }
  end

  @doc """
  Ask the gateway for a certificate for `fqdn`. `info` has `:binding` (`"app"`
  or `"site"`), `:binding_ref` and `:requested_by`.

  `{:ok, :added | :updated | :present}` when the name is durably in the file.
  After `{:error, :uncertain}` it is in the file and a crash of the host may
  still lose it. After `{:error, :unknown}` the process was lost during the call,
  and the name may be in the file or not. The same call again tells in both
  cases.

  After any other error this call has written nothing. Two of them are about a
  request that was there before: `{:error, :unconfirmed}` when the file could not
  be written again, so that it is not known what is in force, and
  `{:error, :not_updated}` when its new binding could not be written.
  `{:error, :unresolved}` is as for `withdraw/2`.
  """
  @spec request(String.t(), map()) ::
          {:ok, :added | :updated | :present} | {:error, refusal()}
  def request(fqdn, info), do: call({:request, normalize(fqdn), info})

  @doc """
  End the request for `fqdn`. Returns `:complete` when the gateway has shown that
  it holds the list without the name and that no order for it is open, and
  `:pending` when that took longer than `wait` milliseconds. A pending withdrawal
  is durable and goes on by itself, across restarts of the controller and of the
  host.

  `{:error, :uncertain}` when the withdrawal is in the file and its directory
  could not be synced: it goes on, and a crash of the host may undo it.
  `{:error, :unconfirmed}` when it was in the file before and the file could not
  be written again. `{:error, :unwritable}` when it was not written, and the
  request stands.
  `{:error, :unknown}` when the process was lost, or did not get to the call in
  that time, and may still do so. `status/0` and the same call again tell.

  `:base_held` when the request is gone and the base configuration has an
  automatic owner for the name. It stays claimed until that owner is removed.
  `{:error, :unresolved}` when the name is not in the file and the file is not
  known to be durable, so that its absence says nothing.
  `{:error, :unreadable}` when the file cannot be used. While the value is
  unresolved as `:unreadable` or `:lost` no withdrawal is made or finished, so the
  answer is an error for every name, and never `:pending`.
  """
  @spec withdraw(String.t(), pos_integer()) ::
          :complete | :base_held | :pending | {:error, :not_requested | refusal()}
  def withdraw(fqdn, wait \\ @withdraw_wait) do
    name = normalize(fqdn)

    # The process can be busy with the gateway for longer than the wait. What it
    # published says whether the withdrawal lasts without an answer from it.
    # Before the first publication nothing is known to last.
    with {:error, :unknown} = error <- call({:withdraw, name, now() + wait}, wait) do
      value = last()
      if name in value.lasting and sticky(value) == nil, do: :pending, else: error
    end
  end

  # A call without an answer may have written, or may still write.
  defp call(message, timeout \\ :infinity) do
    GenServer.call(__MODULE__, message, timeout)
  catch
    :exit, {:noproc, _} -> {:error, :unreadable}
    :exit, _ -> {:error, :unknown}
  end

  defp now, do: System.monotonic_time(:millisecond)

  @doc "The rows of the file as this process holds them, in the order of admission."
  @spec list() :: [map()]
  def list, do: GenServer.call(__MODULE__, :list, :infinity)

  @doc """
  What this process holds and what the gateway last said about it: `:allow_list`,
  `:state`, `:value` (the state of the published value), `:claimed` (each name
  with its state), `:requested`, `:requested_count`, `:withdrawing` (each with
  what it still lacks), `:base_held` (each name that is withdrawn and held, with
  the issuer and the declarer that the base configuration has for it),
  `:outranked`, `:acknowledged` and `:durability`. While the value is unresolved
  a name that is in none of these may still have a claim.

  Under the reasons `:unreadable` and `:lost`, `:state` is a fault that says what
  the last look found, `:value` has the reason, and `:claimed` has the claims that
  were published before. They are no inventory: a name that only the damaged or
  missing file held is not among them.
  """
  @spec status() :: map()
  def status, do: GenServer.call(__MODULE__, :status, :infinity)

  @doc false
  # Observe now, and return when that is done.
  def observe, do: GenServer.call(__MODULE__, :observe, :infinity)

  # ── The allow-list ─────────────────────────────────────────────────────────

  @doc """
  Parse the setting: names separated by commas or whitespace. Returns the names
  that count and the entries that do not.
  """
  @spec parse_allow_list(String.t() | [String.t()] | nil, pos_integer()) ::
          {[String.t()], [String.t()]}
  def parse_allow_list(raw, max \\ @allow_max) do
    entries =
      case raw do
        raw when is_binary(raw) -> String.split(raw, ~r/[\s,]+/, trim: true)
        list when is_list(list) -> list
        _ -> []
      end

    {names, invalid} =
      Enum.split_with(entries, &(is_binary(&1) and Serving.hostname?(normalize(&1), 253)))

    {names, over} = names |> Enum.map(&normalize/1) |> Enum.uniq() |> Enum.split(max)
    {names, invalid ++ over}
  end

  # ── The process ────────────────────────────────────────────────────────────

  @impl true
  def init(opts) do
    %{allow: allow, ignored: ignored} = settings = settings(opts)

    for entry <- ignored do
      Logger.error(
        "Gateway.CertRequests: MJOLNIR_CERT_STORE_NAMES entry #{inspect(entry)} is ignored: " <>
          "not an exact hostname, or more than #{@allow_max} names"
      )
    end

    # From here on no look publishes, and the value is the one this begins with.
    {number, _} = change(fn {newest, shown} -> {newest + 1, shown} end)
    before = last()

    state = %{
      number: number,
      allow: allow,
      path: settings.path,
      rows_max: Keyword.get(opts, :rows_max, @rows_max),
      read_wait: settings.read_wait,
      serving: Keyword.get(opts, :serving, []),
      reload: Keyword.get(opts, :reload, &reload_gateway/0),
      fs: settings.fs,
      intervals: Map.merge(@intervals, Map.new(Keyword.get(opts, :intervals, []))),
      clock: Keyword.get(opts, :clock, fn -> System.monotonic_time(:millisecond) end),
      # Tests that own the clock observe by hand.
      timers: Keyword.get(opts, :timers, true),
      mode:
        cond do
          before.state == :dormant -> :dormant
          sticky(before) -> :fault
          true -> :active
        end,
      fault: if(sticky(before), do: "not read since the start"),
      # Whether the published value has been resolved by this process.
      resolved: false,
      # The file was there and was no list. Bytes that come after it are not taken
      # for ones that no earlier load can have read.
      damaged: false,
      # What this process last wrote or read. It holds a file when these are there,
      # also while they are not durable and after a look that failed.
      bytes: nil,
      sha256: nil,
      doc: empty(),
      # The file has to be written again before anything is judged on it.
      rewrite: false,
      durability: :ok,
      # The names of `withdrawing` that a crash of the host does not undo.
      settled: [],
      # Out of the file, and the write that took them out is not durable yet. The
      # process before this one can have been lost at that point.
      releasing: before.releasing,
      outranked: [],
      lacks: %{},
      acknowledged: {:unknown, "not asked yet"},
      agreed: nil,
      change_pending: true,
      reloaded_at: nil,
      tries: 0,
      waiters: [],
      timer: nil,
      # When the next observation is meant to be, and when the last one was.
      next: nil,
      observed: nil
    }

    Logger.info(
      "Gateway.CertRequests: #{state.mode}, MJOLNIR_CERT_STORE_NAMES holds " <>
        "[#{Enum.join(allow, ", ")}]"
    )

    {:ok, state, {:continue, :observe}}
  end

  defp default_path do
    env(:cert_requests_path, nil) || Path.join(Path.dirname(Config.base_path()), @file_name)
  end

  defp env(key, default), do: Application.get_env(:mjolnir, key, default)

  @impl true
  def handle_continue(:observe, state), do: {:noreply, run(state)}

  @impl true
  def handle_info({:observe, ref}, %{timer: {_, ref}} = state),
    do: {:noreply, run(state, state.next)}

  def handle_info({:waited, from}, state) do
    {over, waiters} = Enum.split_with(state.waiters, &(elem(&1, 0) == from))
    {:noreply, %{turn_away(%{state | waiters: over}, :pending) | waiters: waiters}}
  end

  def handle_info(_, state), do: {:noreply, state}

  @impl true
  def handle_call(:list, _from, state), do: {:reply, state.doc.names, state}
  def handle_call(:status, _from, state), do: {:reply, report(state), state}

  def handle_call(:observe, _from, state) do
    state = run(state)
    {:reply, report(state), state}
  end

  def handle_call({:request, name, info}, _from, state) do
    state = if name in state.allow, do: state |> look_at_file() |> resolve(), else: state
    {reply, state} = admit(state, name, info)

    if match?({:error, reason} when reason != :uncertain, reply),
      do: {:reply, reply, state},
      else: {:reply, reply, state, {:continue, :observe}}
  end

  def handle_call({:withdraw, name, deadline}, from, state) do
    state = state |> look_at_file() |> resolve()

    cond do
      state.mode == :fault ->
        {:reply, {:error, :unreadable}, state}

      name in state.doc.withdrawing or name in state.releasing ->
        {:noreply, state |> wait_for(name, from, deadline) |> repair() |> turn_away(),
         {:continue, :observe}}

      row(state, name) == nil ->
        absence =
          if state.resolved or state.mode == :dormant, do: :not_requested, else: :unresolved

        {:reply, {:error, absence}, state}

      true ->
        doc = %{
          state.doc
          | names: Enum.reject(state.doc.names, &(&1["name"] == name)),
            withdrawing: state.doc.withdrawing ++ [name]
        }

        case write(state, doc) do
          {:ok, state} ->
            Logger.info("Gateway.CertRequests: withdrawing #{name}")
            {:noreply, wait_for(state, name, from, deadline), {:continue, :observe}}

          {:uncertain, state} ->
            {:reply, {:error, :uncertain}, state, {:continue, :observe}}

          {:error, reason} ->
            {:reply, {:error, reason}, state}
        end
    end
  end

  defp wait_for(state, name, from, deadline) do
    Process.send_after(self(), {:waited, from}, max(deadline - now(), 0))
    %{state | waiters: [{from, name, deadline} | state.waiters]}
  end

  # Nobody waits for a withdrawal that is not durable: the caller is told so. To
  # those whose withdrawal is, `lasting` is the answer, if there is one now.
  defp turn_away(state, lasting \\ nil) do
    {keep, away} = Enum.split_with(state.waiters, &lasting?(state, elem(&1, 1)))
    for {from, _, _} <- away, do: GenServer.reply(from, {:error, undurable(state)})
    if lasting, do: for({from, _, _} <- keep, do: GenServer.reply(from, lasting))
    %{state | waiters: if(lasting, do: [], else: keep)}
  end

  defp lasting?(state, name), do: name in lasting(state)
  defp lasting(state), do: state.settled ++ state.releasing

  # What is known of a row or a withdrawal that this process holds.
  defp undurable(%{rewrite: true}), do: :unconfirmed
  defp undurable(%{durability: :owed}), do: :uncertain
  defp undurable(_), do: :unknown

  # ── Admission ──────────────────────────────────────────────────────────────

  defp admit(state, name, info) do
    cond do
      name not in state.allow ->
        {{:error, :not_listed}, state}

      state.mode == :fault ->
        {{:error, :unreadable}, state}

      name in state.doc.withdrawing or name in state.releasing ->
        {{:error, :withdrawal_in_progress}, state}

      row = row(state, name) ->
        admit_again(state, row, bound(info))

      # The bytes may come back that have the name, or its withdrawal.
      not state.resolved ->
        {{:error, :unresolved}, state}

      true ->
        with :ok <- room(state),
             :ok <- no_old_files(name),
             :ok <- no_directory(state, name) do
          row = Map.merge(bound(info), %{"name" => name, "requested_unix" => unix()})
          commit(state, %{state.doc | names: state.doc.names ++ [row]}, :added)
        else
          {:error, _} = refused -> {refused, state}
        end
    end
  end

  # No byte changes for the same binding. What may be owed is a sync.
  defp admit_again(state, row, bound) do
    if Map.merge(row, bound) == row do
      state = repair(state)
      {if(durable?(state), do: {:ok, :present}, else: {:error, undurable(state)}), state}
    else
      names =
        Enum.map(
          state.doc.names,
          &if(&1["name"] == row["name"], do: Map.merge(&1, bound), else: &1)
        )

      with {{:error, :unwritable}, state} <-
             commit(state, %{state.doc | names: names}, :updated),
           do: {{:error, :not_updated}, state}
    end
  end

  defp bound(info) do
    %{
      "binding" => info.binding,
      "binding_ref" => info.binding_ref,
      "requested_by" => info.requested_by
    }
  end

  defp commit(state, doc, word) do
    case write(state, doc) do
      {:ok, state} -> {{:ok, word}, state}
      {:uncertain, state} -> {{:error, :uncertain}, state}
      {:error, reason} -> {{:error, reason}, state}
    end
  end

  defp room(state) do
    used = length(state.doc.names) + length(state.doc.withdrawing) + length(state.releasing)
    if used < state.rows_max, do: :ok, else: {:error, :full}
  end

  # The one-shot of the old path makes its output directory before it speaks to
  # the CA and nothing removes it. Two names can share a slug, and then both are
  # refused.
  defp no_old_files(name) do
    slug = Certs.slugify(name)

    [
      env(:gateway_certs_dir, "/etc/mjolnir/certs"),
      env(:cert_issue_out_dir, "/var/lib/mjolnir-gateway/issued")
    ]
    |> Enum.map(&Path.join(&1, slug))
    |> Enum.find(&(File.lstat(&1) != {:error, :enoent}))
    |> case do
      nil -> :ok
      dir -> {:error, {:old_path_files, dir}}
    end
  end

  defp no_directory(state, name) do
    case ask(state, [host: name], host: name) do
      {:ok, %{answers: %{host: %{directory: false}}}} ->
        :ok

      {:ok, _} ->
        {:error, :stored_directory}

      no_answer ->
        Logger.warning(
          "Gateway.CertRequests: #{name} is not admitted, the store was not observed: " <>
            word(no_answer)
        )

        {:error, :store_unobserved}
    end
  end

  defp row(state, name), do: Enum.find(state.doc.names, &(&1["name"] == name))
  defp unix, do: System.system_time(:second)

  # ── Observation ────────────────────────────────────────────────────────────

  # A defect here must not count towards the restarts after which the supervisor
  # of this process gives up. `at` is when this observation was meant to be: the
  # next one is counted from there, and not from the end of the reads and the
  # reload that this one takes.
  defp run(state, at \\ nil), do: look(%{state | observed: at || state.clock.()})

  defp look(state) do
    turn(state)
  rescue
    error ->
      Logger.error("Gateway.CertRequests: observation failed: #{inspect(error.__struct__)}")
      schedule(state, state.intervals.period)
  end

  defp turn(%{mode: :dormant} = state), do: state

  defp turn(state) do
    case look_at_file(state) do
      %{mode: :dormant} = state ->
        state

      %{mode: :fault} = state ->
        schedule(%{state | acknowledged: {:unknown, "fault"}}, state.intervals.period)

      state ->
        state = repair(state)
        judge(state, ask(state, questions(state), []))
    end
  end

  # The process owns the file. It reads it before every decision, so that it
  # never writes over bytes it has not understood. What follows is the first that
  # applies in the table of D4, "A requests file that goes away".
  defp look_at_file(%{mode: :dormant} = state), do: state

  defp look_at_file(state) do
    found = read(state)
    value = last()

    if reason = sticky(value),
      do: still_stuck(state, reason, found),
      else: take(state, value, found)
  end

  # Nothing resolves this value, and nothing is written.
  defp still_stuck(state, reason, {:fault, fault}),
    do: if(damage?(fault), do: stick(state, reason, fault), else: state)

  defp still_stuck(state, _, :missing), do: stick(state, :lost, @gone)

  defp still_stuck(state, _, {:ok, _, _}),
    do: stick(state, :lost, @another)

  defp take(state, _, {:fault, reason}) do
    cond do
      damage?(reason) and not state.resolved -> stick(state, :unreadable, reason)
      state.fault == reason -> state
      true -> publish(fault(state, reason))
    end
  end

  defp take(%{bytes: nil} = state, value, :missing), do: absent(state, value)

  # What is written is what is held, and no name from `releasing` is added.
  defp take(state, _, :missing) do
    Logger.error("Gateway.CertRequests: #{state.path} is gone; it is written again")
    write_again(%{state | mode: :active, fault: nil, settled: []}, state.doc)
  end

  defp take(%{bytes: bytes, mode: :active} = state, _, {:ok, bytes, _}),
    do: if(state.rewrite, do: write_again(state, state.doc), else: state)

  # The first file that this process sees. Its directory may not be synced.
  defp take(%{bytes: nil, damaged: false} = state, _, {:ok, bytes, doc}) do
    state = %{hold(state, bytes, doc) | mode: :active, fault: nil}
    publish(%{state | rewrite: false, durability: :owed})
  end

  defp take(state, _, {:ok, bytes, doc}) do
    Logger.warning(
      "Gateway.CertRequests: #{state.path} was replaced by something else; its rows are taken over"
    )

    %{state | mode: :active, fault: nil, settled: []}
    |> hold(bytes, doc)
    |> write_again(doc)
  end

  # No file, and this process holds none.
  defp absent(state, value) do
    real = real_claims(value)

    cond do
      real == [] and state.allow == [] ->
        Logger.info("Gateway.CertRequests: dormant, there is no #{state.path}")
        with {timer, _} <- state.timer, do: Process.cancel_timer(timer)
        publish(%{state | mode: :dormant, fault: nil, timer: nil, next: nil})

      real == [] ->
        publish(%{state | mode: :active, fault: nil})

      # The file without these names is gone too. They are written as withdrawals
      # again, and end as such.
      real -- value.releasing == [] ->
        Logger.error(
          "Gateway.CertRequests: #{state.path} is gone; its withdrawals are written again"
        )

        state = %{state | mode: :active, fault: nil}
        write_again(state, %{state.doc | withdrawing: value.releasing})

      true ->
        stick(state, :lost, @gone)
    end
  end

  # Until this write is done the held bytes may be ones an earlier load has read.
  defp write_again(state, doc) do
    case write(state, doc) do
      {done, state} when done in [:ok, :uncertain] -> state
      {:error, _} -> publish(%{state | rewrite: true, durability: :owed})
    end
  end

  # From here to the next start of the controller the value has this reason or, after
  # `:unreadable`, `:lost`. Nobody goes on waiting for what cannot come.
  defp stick(state, reason, found) do
    if state.fault == found and sticky(last()) == reason do
      state
    else
      %{claims: claims, fallback: fallback} = last()
      stuck = put(fault(state, found), {:unresolved, reason}, claims, fallback)
      for {from, _, _} <- stuck.waiters, do: GenServer.reply(from, {:error, :unreadable})
      %{stuck | waiters: []}
    end
  end

  defp fault(state, reason) do
    Logger.error(
      "Gateway.CertRequests: #{state.path} cannot be used (#{reason}); #{advice(reason)}"
    )

    %{
      state
      | mode: :fault,
        fault: reason,
        damaged: state.damaged or damage?(reason),
        settled: [],
        acknowledged: {:unknown, "fault"}
    }
  end

  defp advice(reason) do
    if damage?(reason),
      do:
        "do not move or edit it while the controller runs: stop the controller and follow the " <>
          "by-hand procedure, \"Withdraw by hand\" in docs/runbooks/application-releases.md",
      else: "it is read again within a minute, leave the file alone"
  end

  # The bytes are there, and they are no list.
  defp damage?(reason), do: reason not in ["io", "timeout"]

  defp resolve(%{resolved: true} = state), do: state
  defp resolve(%{mode: :active} = state), do: repair(state)
  defp resolve(state), do: state

  defp repair(%{durability: :ok} = state), do: state
  defp repair(%{rewrite: true} = state), do: state
  defp repair(%{bytes: nil} = state), do: %{state | durability: :ok}

  defp repair(state) do
    with :ok <- state.fs.sync_file.(state.path),
         :ok <- state.fs.sync_dir.(Path.dirname(state.path)) do
      release(publish(%{state | durability: :ok, settled: state.doc.withdrawing}))
    else
      _ -> state
    end
  end

  defp durable?(state), do: state.durability == :ok and not state.rewrite

  defp questions(state) do
    [
      requests: true,
      names: state.doc.withdrawing,
      outranked: Enum.map(state.doc.names, & &1["name"]),
      missing: Enum.map(state.doc.names, & &1["name"]),
      others: Enum.map(state.doc.names, & &1["name"])
    ]
  end

  defp ask(state, questions, opts) do
    Serving.ask(questions, [op: :certificates] ++ opts ++ state.serving)
  end

  defp word(:absent), do: "absent"
  defp word(:bad_request), do: "bad_request"
  defp word({:unavailable, word}), do: word

  # What an observation decides for a name in `withdrawing` is the first of: the
  # file is not durable, a checked peer without the operation, no evidence, a
  # running turn, an automatic owner in the base configuration, clear.
  defp judge(state, {:ok, %{answers: answers}}) do
    agree? = agree?(state, answers.requests)

    if agree? and not whole?(state, answers),
      do: judge(state, {:unavailable, "contradiction"}),
      else: decide(state, answers, agree?)
  end

  # Nothing can be compared. A checked peer that lacks the operation reads no
  # requests file, so it orders no requested name.
  defp judge(state, no_answer) do
    reason = word(no_answer)

    if state.acknowledged != {:unknown, reason},
      do: Logger.warning("Gateway.CertRequests: the list in force is unknown: #{reason}")

    lack =
      if no_answer == :bad_request or not durable?(state),
        do: :durability,
        else: {:answer, reason}

    state = %{
      state
      | acknowledged: {:unknown, reason},
        agreed: nil,
        lacks: Map.new(state.doc.withdrawing, &{&1, lack})
    }

    state = if no_answer == :bad_request, do: finish(state, state.doc.withdrawing), else: state

    if state.change_pending,
      do: reload(state, state.intervals.period),
      else: schedule(state, state.intervals.period)
  end

  defp decide(state, answers, agree?) do
    state = %{state | outranked: answers.outranked}

    lacks =
      Map.new(state.doc.withdrawing, fn name ->
        {name,
         cond do
           not durable?(state) -> :durability
           not agree? -> :agreement
           # Whatever declares it by now: the base configuration can take over a
           # turn that a request began, and leave again.
           answers.names[name].running -> :turn_running
           owner = automatic_owner(answers.names[name].declared) -> {:base_held, owner}
           true -> :clear
         end}
      end)

    done = for {name, :clear} <- lacks, do: name

    lacks =
      Map.new(lacks, fn {name, lack} ->
        {name, if(lack == :clear, do: :durability, else: lack)}
      end)

    if agree? do
      first? = state.agreed != state.sha256 or not match?({:yes, _}, state.acknowledged)

      state =
        %{
          state
          | acknowledged: {:yes, DateTime.utc_now()},
            agreed: state.sha256,
            change_pending: false,
            tries: 0,
            lacks: lacks
        }

      before = state.sha256
      state = state |> held() |> finish(done)

      cond do
        state.sha256 != before -> reload(state, state.intervals.poll)
        first? -> schedule(state, state.intervals.again)
        true -> schedule(state, state.intervals.period)
      end
    else
      reported = Map.take(answers.requests, [:source, :sha256, :last_read, :last_kind])
      state = %{state | acknowledged: {:no, reported}, agreed: nil, lacks: lacks}
      slow? = state.tries >= state.intervals.tries

      reload(
        %{state | change_pending: true},
        if(slow?, do: state.intervals.period, else: state.intervals.poll)
      )
    end
  end

  # Idle, it says what the issuer does now and not what it does next.
  defp automatic_owner(%{issuer: issuer, declared_by: by})
       when issuer in ~w(dns-01 http-01) and by in ~w(pin domain),
       do: {issuer, by}

  defp automatic_owner(_), do: nil

  # Nothing more comes of waiting for a name that the base configuration orders.
  defp held(state) do
    {held, waiters} =
      Enum.split_with(state.waiters, &match?({:base_held, _}, state.lacks[elem(&1, 1)]))

    answer(held, :base_held)
    %{state | waiters: waiters}
  end

  # One who waited until the deadline has been told so.
  defp answer(waiters, word) do
    for {from, _, deadline} <- waiters,
        do: GenServer.reply(from, if(now() < deadline, do: word, else: :pending))
  end

  defp agree?(%{rewrite: true}, _), do: false

  defp agree?(%{bytes: nil}, report),
    do: report.source == "missing" and report.last_read == "missing"

  defp agree?(state, report) do
    report.source == "file" and report.sha256 == state.sha256 and report.last_read == "accepted"
  end

  # The gateway took every row of these bytes, has a word on each name, and has
  # no other that a request declares. An answer in which that is not so is not
  # about the list it says it is.
  defp whole?(%{bytes: nil}, _answers), do: true

  defp whole?(state, %{requests: report, missing: missing, others: others?}) do
    missing == [] and not others? and report.skipped == 0 and report.over_limit == 0 and
      report.count == length(state.doc.names)
  end

  # ── The end of a withdrawal ────────────────────────────────────────────────

  defp finish(state, []), do: state

  defp finish(state, names) do
    if durable?(state) do
      doc = %{state.doc | withdrawing: state.doc.withdrawing -- names}

      # Published first: a process that is lost after the rename leaves its
      # successor only this to tell that the names are not released.
      case write(publish(%{state | releasing: state.releasing ++ names}), doc) do
        # The names stay in the list and the next observation tries again.
        {:error, _} -> publish(state)
        {_, state} -> state
      end
    else
      state
    end
  end

  defp release(%{releasing: []} = state), do: state

  # The file without these names lasts, whichever write made it so. A name that
  # an edit by hand put back is not released.
  defp release(state) do
    names = state.releasing -- (state.doc.withdrawing ++ Enum.map(state.doc.names, & &1["name"]))

    for name <- names,
        do: Logger.info("Gateway.CertRequests: the withdrawal of #{name} is complete")

    {done, waiters} = Enum.split_with(state.waiters, &(elem(&1, 1) in names))

    answer(done, :complete)
    publish(%{state | releasing: [], waiters: waiters})
  end

  # ── Reloads ────────────────────────────────────────────────────────────────

  defp reload(state, next) do
    slow? = state.tries >= state.intervals.tries
    gap = if slow?, do: state.intervals.slow_gap, else: state.intervals.reload_gap
    due = state.reloaded_at && state.reloaded_at + gap

    if due == nil or due <= state.clock.() do
      state.reload.()

      schedule(
        %{state | reloaded_at: state.clock.(), tries: state.tries + 1, change_pending: false},
        next
      )
    else
      schedule(state, min(next, due - state.observed))
    end
  end

  # `after_ms` counts from the time this observation was meant for.
  defp schedule(state, after_ms) do
    after_ms = if state.waiters == [], do: after_ms, else: min(after_ms, state.intervals.poll)
    now = state.clock.()
    at = max(state.observed + after_ms, now)
    with {timer, _} <- state.timer, do: Process.cancel_timer(timer)

    timer =
      if state.timers do
        ref = make_ref()
        {Process.send_after(self(), {:observe, ref}, at - now), ref}
      end

    %{state | timer: timer, next: at}
  end

  defp reload_gateway do
    case Config.exec_group(["systemctl", "reload", "mjolnir-gateway"], []) do
      {:ok, _, _, 0} -> :ok
      {:ok, _, _, code} -> Logger.warning("Gateway.CertRequests: the reload exited #{code}")
      _ -> Logger.warning("Gateway.CertRequests: the reload could not be run")
    end
  end

  # ── What is published and reported ─────────────────────────────────────────

  # The first pass that read the path and has nothing left to sync resolves the
  # value. Until then every claim that was published before stays in it.
  defp publish(state) do
    state = %{state | resolved: state.resolved or (state.mode == :active and durable?(state))}
    ours = claims_of(state.doc.names, state.doc.withdrawing ++ state.releasing)
    %{claims: claims, fallback: fallback} = last()

    cond do
      state.mode == :dormant ->
        put(state, :dormant, %{}, [])

      # Damage is `stick/3`.
      not state.resolved and state.mode == :fault ->
        put(state, {:unresolved, :not_read}, claims, fallback)

      # A name that the file has is not there for the allow-list alone.
      not state.resolved ->
        fallback = Enum.reject(fallback, &is_map_key(ours, &1))
        put(state, {:unresolved, :not_durable}, Map.merge(claims, ours), fallback)

      # The last set still holds, and the operator's names join it.
      state.mode == :fault ->
        added = Enum.reject(state.allow, &is_map_key(claims, &1))
        put(state, :resolved, Map.merge(listed(state), claims), fallback ++ added)

      true ->
        put(state, :resolved, ours, [])
    end
  end

  defp listed(state), do: Map.new(state.allow, &{&1, :requested})

  defp claims_of(rows, leaving) do
    Map.merge(
      Map.new(rows, &{&1["name"], :requested}),
      Map.new(leaving, &{&1, :withdrawing})
    )
  end

  defp put(state, word, claims, fallback) do
    value = %{
      state: word,
      allow: state.allow,
      claims: claims,
      fallback: fallback,
      lasting: lasting(state),
      releasing: state.releasing
    }

    publish_as(state.number, fn _ -> value end)
    state
  end

  defp report(state) do
    requested = Enum.map(state.doc.names, & &1["name"])

    %{
      allow_list: state.allow,
      state: if(state.mode == :fault, do: {:fault, state.fault}, else: state.mode),
      value: last().state,
      claimed: Enum.sort(last().claims),
      requested: requested,
      requested_count: length(requested),
      withdrawing:
        for(
          name <- state.doc.withdrawing,
          lack = lack(state, name),
          not match?({:base_held, _}, lack),
          do: {name, lack}
        ) ++ Enum.map(state.releasing -- state.doc.withdrawing, &{&1, :durability}),
      base_held:
        for(
          name <- state.doc.withdrawing,
          {:base_held, {issuer, by}} <- [lack(state, name)],
          do: {name, issuer, by}
        ),
      outranked: Enum.filter(requested, &(&1 in state.outranked)),
      acknowledged: state.acknowledged,
      durability: state.durability
    }
  end

  defp lack(state, name), do: Map.get(state.lacks, name, :agreement)

  # ── The file ───────────────────────────────────────────────────────────────

  defp empty, do: %{rest: %{}, names: [], withdrawing: []}

  defp hold(state, bytes, doc) do
    %{state | bytes: bytes, sha256: sha256(bytes), doc: doc}
  end

  defp sha256(bytes), do: :crypto.hash(:sha256, bytes) |> Base.encode16(case: :lower)

  # A file system can stop answering, and the start of this process is behind its
  # first look. So another process looks, and the caller waits for a bounded time.
  # A reader that is stuck is not killed, and there is no second one beside it:
  # either would cost one more of the few threads that the VM has for files, until
  # the system answers. By its name the next owner of the file finds it too.
  defp bounded(wait, fun) do
    until = now() + wait

    with pid when is_pid(pid) <- Process.whereis(@reader),
         :timeout <- down(Process.monitor(pid), until) do
      :timeout
    else
      # What an earlier reader found is too old to be used.
      _ ->
        {_, ref} =
          spawn_monitor(fn ->
            Process.register(self(), @reader)
            exit({:done, fun.()})
          end)

        down(ref, until)
    end
  end

  defp read(%{path: path, rows_max: rows_max, fs: fs} = state) do
    case bounded(state.read_wait, fn -> read_file(path, rows_max, fs) end) do
      {:done, result} -> result
      :timeout -> {:fault, "timeout"}
      _ -> {:fault, "io"}
    end
  end

  defp down(ref, until) do
    receive do
      {:DOWN, ^ref, _, _, reason} -> reason
    after
      max(until - now(), 0) ->
        Process.demonitor(ref, [:flush])
        :timeout
    end
  end

  defp read_file(path, rows_max, fs) do
    case fs.stat.(path) do
      {:error, :enoent} -> :missing
      {:error, _} -> {:fault, "io"}
      {:ok, %{type: :regular}} -> read_bounded(path, rows_max)
      {:ok, _} -> {:fault, "not a regular file"}
    end
  end

  defp read_bounded(path, rows_max) do
    case File.open(path, [:read, :raw, :binary], &:file.read(&1, @bytes_max + 1)) do
      {:ok, {:ok, bytes}} when byte_size(bytes) > @bytes_max -> {:fault, "too large"}
      {:ok, {:ok, bytes}} -> parse(bytes, rows_max)
      {:ok, :eof} -> {:fault, "not JSON"}
      {:error, :enoent} -> :missing
      _ -> {:fault, "io"}
    end
  end

  # A row that the gateway would skip is one this process does not understand:
  # the two must agree on what a digest stands for. More rows than this process
  # may write are not taken either, or its next write would hold them.
  defp parse(bytes, rows_max) do
    with {:ok, decoded} <- Serving.decode(bytes),
         :ok <- Serving.unique_keys(decoded),
         true <- within?(decoded, @depth_max),
         {:ok, %{"version" => 1, "names" => names} = file} when is_list(names) <- plain(decoded),
         withdrawing when is_list(withdrawing) <- Map.get(file, "withdrawing", []),
         {:rows, true} <- {:rows, length(names) + length(withdrawing) <= rows_max},
         true <- Enum.all?(names, &row?/1),
         true <- Enum.all?(withdrawing, &Serving.hostname?(&1, 253)),
         all = Enum.map(names, & &1["name"]) ++ withdrawing,
         true <- Enum.uniq(all) == all do
      rest = Map.drop(file, ~w(version write names withdrawing))
      {:ok, bytes, %{rest: rest, names: names, withdrawing: withdrawing}}
    else
      {:unavailable, "json"} -> {:fault, "not JSON"}
      {:rows, false} -> {:fault, "more than #{rows_max} rows"}
      {:ok, %{"version" => version}} when version != 1 -> {:fault, "unsupported version"}
      _ -> {:fault, "not understood"}
    end
  end

  defp row?(%{"name" => name} = row) do
    Serving.hostname?(name, 253) and Map.get(row, "binding", "app") in ["app", "site"] and
      Enum.all?(~w(binding_ref requested_by), &(is_binary(row[&1]) or row[&1] == nil)) and
      (is_integer(row["requested_unix"]) or row["requested_unix"] == nil)
  end

  defp row?(_), do: false

  # A file that the gateway refuses would never be agreed on.
  defp within?(%Jason.OrderedObject{values: pairs}, left),
    do: left > 0 and Enum.all?(pairs, fn {_, value} -> within?(value, left - 1) end)

  defp within?(list, left) when is_list(list),
    do: left > 0 and Enum.all?(list, &within?(&1, left - 1))

  defp within?(number, _) when is_integer(number), do: abs(number) <= @number_max
  defp within?(_, _), do: true

  defp plain(decoded), do: {:ok, unwrap(decoded)}

  defp unwrap(%Jason.OrderedObject{values: pairs}),
    do: Map.new(pairs, fn {k, v} -> {k, unwrap(v)} end)

  defp unwrap(list) when is_list(list), do: Enum.map(list, &unwrap/1)
  defp unwrap(value), do: value

  defp write(state, doc) do
    with {:ok, bytes} <- encode(state, doc) do
      if replace(state, bytes) == :ok,
        do: written(state, bytes, doc),
        else: {:error, :unwritable}
    end
  end

  # Only bytes that this process would take back are written. A value from
  # elsewhere that is no text must not turn the file into one it refuses.
  defp encode(state, doc) do
    file =
      Map.merge(doc.rest, %{
        "version" => 1,
        "write" => Base.encode16(:crypto.strong_rand_bytes(16), case: :lower),
        "names" => doc.names,
        "withdrawing" => doc.withdrawing
      })

    with {:ok, json} <- Jason.encode(file),
         bytes = json <> "\n",
         {:size, true} <- {:size, byte_size(bytes) <= @bytes_max},
         {:ok, _, ^doc} <- parse(bytes, state.rows_max) do
      {:ok, bytes}
    else
      {:size, false} ->
        {:error, :full}

      _ ->
        Logger.error("Gateway.CertRequests: a list that could not be read back is not written")
        {:error, :unwritable}
    end
  end

  defp written(state, bytes, doc) do
    synced = state.fs.sync_dir.(Path.dirname(state.path))

    state =
      publish(%{
        hold(state, bytes, doc)
        | durability: if(synced == :ok, do: :ok, else: :owed),
          settled: if(synced == :ok, do: doc.withdrawing, else: state.settled),
          rewrite: false,
          acknowledged: {:unknown, "not asked since the last write"},
          agreed: nil,
          change_pending: true,
          tries: 0
      })

    if synced == :ok do
      {:ok, release(state)}
    else
      Logger.error("Gateway.CertRequests: #{state.path} is written and its directory not synced")
      {:uncertain, state}
    end
  end

  # Up to and with the rename. Any failure leaves the file as it was.
  defp replace(%{path: path, fs: fs}, bytes) do
    tmp = "#{path}.#{Base.encode16(:crypto.strong_rand_bytes(8), case: :lower)}.tmp"

    with :ok <- create(tmp, bytes),
         # The gateway's user has to read it.
         :ok <- fs.chown.(tmp, elem(@owner, 0), elem(@owner, 1)),
         :ok <- File.chmod(tmp, 0o640),
         :ok <- fs.sync_file.(tmp),
         :ok <- fs.rename.(tmp, path) do
      :ok
    else
      error ->
        _ = File.rm(tmp)
        Logger.error("Gateway.CertRequests: #{path} cannot be written: #{inspect(error)}")
        error
    end
  end

  # Closed to others before the user ids are in it.
  defp create(tmp, bytes) do
    with {:ok, io} <- :file.open(tmp, [:raw, :binary, :write, :exclusive]) do
      result = with :ok <- File.chmod(tmp, 0o600), do: :file.write(io, bytes)
      _ = :file.close(io)
      result
    end
  end

  defp default_fs do
    %{
      stat: &stat/1,
      sync_file: &sync(&1, [:raw, :read, :write]),
      sync_dir: &sync(&1, [:raw, :read, :directory]),
      rename: &File.rename/2,
      chown: &:file.change_owner/3
    }
  end

  # Raw, or a call that hangs would hold up the file server and every user of it.
  defp stat(path) do
    with {:ok, info} <- :file.read_file_info(path, [:raw]), do: {:ok, File.Stat.from_record(info)}
  end

  defp sync(path, modes) do
    with {:ok, io} <- :file.open(path, modes) do
      result = :file.sync(io)
      _ = :file.close(io)
      result
    end
  end
end
