defmodule Mjolnir.Deploy.Stop do
  @moduledoc """
  The stop of the previous VM of a routed deploy, after its publication is confirmed.

  `previous/1` runs one decision and says what came of it. The deploy calls it, waits
  in it, and classifies there. Two processes do the rest:

    * the **worker** takes the VM's lock, reads every condition in a fixed order, and
      sends one stop request that expires. It holds the lock until the VM has
      answered, has ended, or the request is void;
    * the **keeper** ends the worker at one time, which lies after every expiry. It
      has no part in the result.

  So nothing here ends a worker while the VM could still accept its request, and an
  adoption of the VM waits that long.

  The results: `:stopped`, when the VM accepted and then ended normally. `{:kept,
  word}`, when no request was sent or the VM refused it. `{:unknown, word}`,
  otherwise. The words are a closed list.
  """

  require Logger

  alias Mjolnir.Gateway.Hosts

  @kept ~w(process state untyped points served veto base registry count deadline stale
           expired not_running)
  @unknown ~w(abnormal ending gone no_answer)

  # The worker's wait for an answer past the expiry, and the slack before the end.
  @grace_ms 1_000
  @longest_ms 3_600_000

  @type word :: String.t()
  @type result :: :stopped | {:kept, word()} | {:unknown, word()}

  @typedoc """
  What a decision is made on.

    * `:vm_id` - the previous VM: its lock, its state, its write count, its stop.
    * `:address` - the address in a VM's state, or `nil`.
    * `:body` - the check body that confirmed the publication.
    * `:serves` - whether that body serves the domain at the new VM alone and has no
      route to the address given.
    * `:veto` - the same question to the running gateway.
    * `:generation` - reads the write count and the epoch of a VM id.
    * `:displaced` - the count and the epoch at the write that displaced the VM.
    * `:note` - `BaseFile.activity/0` from before the publication was asked for.

  For tests: `:at` is called with a step before it is made, `:now` is the clock and
  `:lock` takes the lock.
  """
  @type input :: %{
          required(:vm_id) => String.t(),
          required(:address) => (term() -> String.t() | nil),
          required(:body) => map(),
          required(:serves) => (String.t() -> boolean()),
          required(:veto) => (String.t() -> boolean()),
          required(:generation) => (String.t() -> {:ok, map()} | {:error, term()}),
          required(:displaced) => %{count: term(), epoch: term()},
          required(:note) => term(),
          optional(:at) => (4..9 | :announced -> term()),
          optional(:now) => (-> integer()),
          optional(:lock) => (String.t(), (-> term()) -> term())
        }

  defguardp is_result(result)
            when result == :stopped or
                   (is_tuple(result) and tuple_size(result) == 2 and
                      ((elem(result, 0) == :kept and elem(result, 1) in @kept) or
                         (elem(result, 0) == :unknown and elem(result, 1) in @unknown)))

  # ── The deploy ─────────────────────────────────────────────────────────────

  @doc """
  Decide about the previous VM, and stop it when every condition holds.

  Returns when the worker has reported or ended, and otherwise when it handles the
  one wake-up it armed for the cutoff. It has no other limit and computes none.
  """
  @spec previous(input()) :: result()
  def previous(input) do
    input =
      Map.merge(
        %{at: fn _ -> :ok end, now: &clock/0, lock: &Mjolnir.Deploy.VmLock.transact/2},
        input
      )

    times = times(input.now.(), settings())
    ref = make_ref()
    timer = Process.send_after(self(), {ref, :clock, :wake_up}, times.cutoff, abs: true)
    keeper = spawn(fn -> keep(times.end) end)
    deploy = self()

    # Monitored from its first instant, so everything it sends is here before its DOWN.
    {worker, monitor} =
      spawn_monitor(fn ->
        work(keeper, Map.merge(input, %{times: times, tell: &send(deploy, {ref, self(), &1})}))
      end)

    decision = %{ref: ref, worker: worker, monitor: monitor, now: input.now, end: times.end}
    result = await(decision)

    Process.cancel_timer(timer)
    Process.demonitor(monitor, [:flush])
    forget(ref)
    result
  end

  defp await(%{ref: ref, worker: worker, monitor: monitor} = decision) do
    receive do
      {^ref, ^worker, {:report, result}} when is_result(result) -> result
      {:DOWN, ^monitor, :process, _, _} -> lost(decision)
      {^ref, :clock, :wake_up} -> look(decision)
    end
  end

  # What is here now counts, whenever it came. What comes later does not. A worker
  # that the keeper did not end is killed then, also one that has reported and hangs
  # in the release of the lock, and its end is not waited for.
  defp look(%{ref: ref, worker: worker, monitor: monitor} = decision) do
    result =
      receive do
        {^ref, ^worker, {:report, result}} when is_result(result) -> result
        {:DOWN, ^monitor, :process, _, _} -> lost(decision)
      after
        0 -> {:unknown, "unproven"}
      end

    Process.exit(worker, :kill)
    result
  end

  # The worker ended without a report. It announces a request before it sends it.
  defp lost(%{ref: ref, worker: worker} = decision) do
    word = if decision.now.() >= decision.end, do: "deadline", else: "died"

    receive do
      {^ref, ^worker, {:announced, _expiry}} -> {:unknown, word}
    after
      0 -> {:kept, word}
    end
  end

  defp forget(ref) do
    receive do
      {^ref, _, _} -> forget(ref)
    after
      0 -> :ok
    end
  end

  @doc """
  Write the line of a decision to the journal, from a process of its own: a log
  handler under load answers late, and the deploy does not wait for it.
  """
  @spec journal(String.t(), String.t(), result() | {:kept | :unknown, word()}) :: :ok
  def journal(app_name, vm_id, result) do
    {level, what} =
      case result do
        :stopped -> {:info, "stopped"}
        {kind, word} -> {:warning, "#{kind} (#{word})"}
      end

    line = "Deploy.Runtime: #{app_name} previous VM #{vm_id} #{what}"
    spawn(fn -> Logger.log(level, line) end)
    :ok
  end

  # ── The times ──────────────────────────────────────────────────────────────

  @doc """
  The limits of a decision that starts at `t0`, from the settings as `settings/0`
  gives them.

  `decide` is before `end` by the accept window and more, and an expiry is a time
  before `decide` plus that window. So the end is after every expiry.
  """
  @spec times(integer(), map()) :: map()
  def times(t0, settings) do
    decide = t0 + settings.decide
    ending = decide + settings.accept + @grace_ms + settings.stop + @grace_ms

    %{
      decide: decide,
      evidence: settings.evidence,
      accept: settings.accept,
      stop: settings.stop,
      end: ending,
      cutoff: ending + settings.cleanup
    }
  end

  @doc """
  The five settings in milliseconds, each from zero to one hour. A value that is not
  an integer is not used: the setting then has its default.
  """
  @spec settings() :: map()
  def settings do
    %{
      decide: setting(:stop_decide_ms, 15_000),
      evidence: setting(:stop_evidence_ms, 3_000),
      accept: setting(:stop_accept_ms, 2_000),
      stop: setting(:vm_stop_timeout_ms, 10_000),
      cleanup: setting(:stop_cleanup_ms, 1_000)
    }
  end

  defp setting(name, default) do
    case Application.get_env(:mjolnir, name, default) do
      ms when is_integer(ms) -> ms |> max(0) |> min(@longest_ms)
      _ -> default
    end
  end

  defp clock, do: System.monotonic_time(:millisecond)

  # ── The keeper ─────────────────────────────────────────────────────────────

  # The worker is linked and does not trap exits, so it ends with this process. The
  # keeper does not watch the deploy: a worker that outlives it finishes. A worker that
  # ends normally before the exits are trapped is not seen here, and the keeper then
  # stays, without a lock, until its timer.
  defp keep(ending) do
    Process.flag(:trap_exit, true)
    ref = make_ref()
    Process.send_after(self(), ref, ending, abs: true)

    receive do
      ^ref -> exit(:end_of_decision)
      {:EXIT, _worker, _reason} -> :ok
    end
  end

  # ── The worker ─────────────────────────────────────────────────────────────

  # Without a keeper it ends here, before it has read anything. The report goes out
  # under the lock, and the deploy does not wait for its release.
  @doc false
  def work(keeper, d) do
    Process.link(keeper)
    d.lock.(d.vm_id, fn -> d.tell.({:report, decide(d)}) end)
  end

  # The first condition that fails gives the word, and nothing after it is read. The
  # count is read last of the evidence: what comes before it can take time, and an
  # app may be given this VM in the meantime.
  defp decide(d) do
    with {:ok, pid} <- resolve(d.vm_id),
         {:ok, state} <- read_state(pid, d.times.stop),
         :ok <- same_process(d.vm_id, pid),
         {:ok, ip} <- running_at(state, d.address),
         :ok <- served(d, ip),
         t_e = at(d, 4),
         :ok <- passed(d.veto.(ip)),
         _ = d.at.(5),
         :ok <- undisturbed(d.note, Mjolnir.Gateway.BaseFile.activity()),
         _ = d.at.(6),
         :ok <- count_holds(d),
         _ = d.at.(7),
         :ok <- same_process(d.vm_id, pid),
         t_c = at(d, 8),
         :ok <- in_time(t_c, t_e, d.times) do
      d.at.(9)
      stop(d, pid, t_c + d.times.accept)
    end
  end

  # The step's seam first, and then its reading of the clock.
  defp at(d, step) do
    d.at.(step)
    d.now.()
  end

  defp resolve(vm_id) do
    case Mjolnir.VM.registered_process(vm_id) do
      nil -> {:kept, "process"}
      pid -> {:ok, pid}
    end
  rescue
    # The registry of the processes is restarting. The VM can outlive it.
    ArgumentError -> {:kept, "process"}
  end

  defp same_process(vm_id, pid) do
    if resolve(vm_id) == {:ok, pid}, do: :ok, else: {:kept, "process"}
  end

  # From the one process, not by the id.
  defp read_state(pid, timeout) do
    {:ok, GenServer.call(pid, :get_state, timeout)}
  catch
    :exit, _ -> {:kept, "state"}
  end

  defp running_at(state, address) do
    with %{state: :running} <- state,
         ip when is_binary(ip) <- address.(state) do
      {:ok, ip}
    else
      _ -> {:kept, "state"}
    end
  end

  # The check decides. What it is called is asked only after it failed.
  defp served(d, ip) do
    if d.serves.(ip) == true, do: :ok, else: {:kept, unserved(Hosts.from_check(d.body), ip)}
  end

  defp unserved({:ok, table}, ip) do
    cond do
      Hosts.untyped?(table) -> "untyped"
      Hosts.points_to?(table, ip) -> "points"
      true -> "served"
    end
  end

  # Of a body that cannot be used, every address may be routed.
  defp unserved({:error, _}, _ip), do: "points"

  defp passed(true), do: :ok
  defp passed(_), do: {:kept, "veto"}

  # No edit of the base configuration was in flight at the note, and none has begun
  # since: the same counters, with the same numbers.
  defp undisturbed({ref, n, n}, {ref, n, n}), do: :ok
  defp undisturbed(_note, _now), do: {:kept, "base"}

  defp count_holds(%{vm_id: vm_id, displaced: %{count: count, epoch: epoch}} = d) do
    case d.generation.(vm_id) do
      {:ok, %{count: ^count, epoch: ^epoch}} -> :ok
      {:error, :incomplete_load} -> {:kept, "registry"}
      _ -> {:kept, "count"}
    end
  catch
    _, _ -> {:kept, "count"}
  end

  defp in_time(t_c, t_e, times) do
    cond do
      t_c >= times.decide -> {:kept, "deadline"}
      t_c - t_e >= times.evidence -> {:kept, "stale"}
      true -> :ok
    end
  end

  # One request, to the process whose state was read, and never a second one.
  defp stop(d, pid, expiry) do
    d.tell.({:announced, expiry})
    d.at.(:announced)
    monitor = Process.monitor(pid)
    request = :gen_server.send_request(pid, {:stop_by, expiry})

    case answer(d, request, expiry + @grace_ms) do
      {:reply, :accepted} -> ended(monitor, d.times.stop)
      {:reply, {:refused, :expired}} -> {:kept, "expired"}
      {:reply, {:refused, :not_running}} -> {:kept, "not_running"}
      {:error, _} -> {:unknown, "gone"}
      :timeout -> {:unknown, "no_answer"}
    end
  end

  # Given up only when the clock says that the request is void, by a reading made
  # after the wait. The lock is held until then.
  defp answer(d, request, limit) do
    left = limit - d.now.()

    if left > 0 do
      with :timeout <- :gen_server.wait_response(request, left), do: answer(d, request, limit)
    else
      :gen_server.wait_response(request, 0)
    end
  end

  defp ended(monitor, timeout) do
    receive do
      {:DOWN, ^monitor, :process, _, :normal} -> :stopped
      {:DOWN, ^monitor, :process, _, _} -> {:unknown, "abnormal"}
    after
      timeout -> {:unknown, "ending"}
    end
  end
end
