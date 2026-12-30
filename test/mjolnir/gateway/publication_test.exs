defmodule Mjolnir.Gateway.PublicationTest do
  @moduledoc """
  How a publication is confirmed, on a simulated gateway: tasks C2, C5a and C5f,
  the places of an answer in C5b and C5c, and the choice of a path in C5g.

  In a publication that writes, the first question is the one of the unchanged
  pass, the second is the note after the rename, and later ones are the wait.
  """

  use ExUnit.Case, async: false

  import ExUnit.CaptureLog

  alias Mjolnir.Gateway.Publisher
  alias Mjolnir.Gateway.RouteReconciler
  alias Mjolnir.Test.GatewayCutover, as: Cutover
  alias Mjolnir.Test.GatewayReplies, as: Replies
  alias Mjolnir.Test.GatewaySim, as: Sim

  @domain "app.example.com"

  setup do
    dir = Path.join(System.tmp_dir!(), "publication-#{Mjolnir.VmId.generate()}")
    on_exit(fn -> File.rm_rf(dir) end)
    %{sim: Sim.start!(dir), dir: dir}
  end

  defp row(app, vm, domain),
    do: %{app_name: app, service_vm_id: vm, custom_domain: domain, port: 3000}

  # The app is on B; `ip` moves it.
  defp publish(sim, opts \\ []) do
    {ip, opts} = Keyword.pop(opts, :ip, "10.0.0.2")

    Sim.opts(sim)
    |> Keyword.merge(
      registry_entries: [row("app", "vm-b", @domain)],
      running_vm_ids: ["vm-b"],
      extra_domains: [],
      ip_resolver: fn _ -> ip end
    )
    |> Keyword.merge(opts)
    |> Publisher.render()
  end

  # What a publication left behind on disk and in the live table.
  defp published!(sim, opts \\ []) do
    assert {:ok, _, {:confirmed, _, {:socket, _, _, _}}} = publish(sim, opts)
    Sim.clear(sim)
  end

  defp kind({:ok, _, {:confirmed, _}}), do: :inference
  defp kind({:ok, _, {:confirmed, _, omitted}}) when is_list(omitted), do: :inference
  defp kind({:ok, _, {:confirmed, _, {kind, _, _, _}}}), do: kind
  defp kind({:ok, _, {:confirmed, _, _, {kind, _, _, _}}}), do: kind
  defp kind({:ok, _, :pending}), do: :pending

  defp body({:ok, _, confirmed}), do: elem(confirmed, 1)

  defp hosts(result),
    do: for(host <- body(result)["hosts"], do: {host["fqdn"], host["backend"]})

  # The calls, without the repeats of a wait.
  defp calls(sim) do
    sim
    |> Sim.events()
    |> Enum.map(fn
      {:check, %{replace: _}} -> :candidate
      {kind, _} -> kind
    end)
    |> Enum.dedup()
  end

  defp held(sim, changes), do: Sim.set(sim, [reloads: :held] ++ changes)

  defp ask_at(sim, at, fun),
    do: Sim.hook(sim, :ask, fn n -> if n == at, do: fun.(), else: :answer end)

  # ── C5a ───────────────────────────────────────────────────────────────────

  describe "C5a, order and judgement" do
    test "the note is taken when the candidate is in place and before the reload", %{sim: sim} do
      parent = self()

      Sim.hook(sim, :check, fn {call, _n, result} ->
        with %{replace: {_, candidate}} <- call,
             do: send(parent, {:candidate, File.read!(candidate)})

        result
      end)

      assert kind(publish(sim)) == :socket
      assert_receive {:candidate, candidate}

      [first, note | _] = for {:ask, ask} <- Sim.events(sim), do: ask
      assert first.generated == nil
      assert note.generated == candidate

      assert calls(sim) == [:check, :ask, :candidate, :ask, :reload, :ask, :generated, :check]
    end

    # Wrong: the digest without the counter; a generation equal to the count.
    test "a load that ended before the note does not confirm, whatever it holds", %{sim: sim} do
      # As the real sequence: another signal arrives between rename and note.
      ask_at(sim, 2, fn ->
        Sim.begin(sim)
        Sim.finish(sim)
        :answer
      end)

      held(sim, [])

      log =
        capture_log(fn -> assert kind(publish(sim, confirm_timeout: 100)) == :pending end)

      assert log =~ "no reload after the rename"

      note = Enum.at(for({:ask, ask} <- Sim.events(sim), do: ask.head), 1)
      assert note.generation == note.started
      assert note.digest == Sim.load!(sim).digest

      # Everything else agreed: digest, marker, and the id in the file.
      assert Sim.get(sim, :applied) == note.digest
      assert Sim.count(sim, :ask) > 5
      assert Sim.count(sim, :marker) == 0
      after_reload = Sim.events(sim) |> Enum.drop_while(&(elem(&1, 0) != :reload))
      refute Enum.any?(after_reload, &(elem(&1, 0) in [:check, :generated]))
    end

    test "the same, and then a reload of the same bytes confirms", %{sim: sim} do
      held(sim, [])

      Sim.hook(sim, :ask, fn
        2 ->
          Sim.begin(sim)
          Sim.finish(sim)
          :answer

        # A round has been answered at the noted count; the next load is new.
        5 ->
          refute Enum.any?(
                   Enum.drop_while(Sim.events(sim), &(elem(&1, 0) != :reload)),
                   &(elem(&1, 0) == :check)
                 )

          Sim.begin(sim)
          Sim.finish(sim)
          :answer

        _ ->
          :answer
      end)

      assert {:ok, _, {:confirmed, _, {:socket, _, 2, digest}}} = publish(sim)
      heads = for {:ask, ask} <- Sim.events(sim), do: ask.head
      assert Enum.map(heads, & &1.generation) == [0, 1, 1, 1, 2]
      assert Enum.at(heads, 1).digest == digest
    end

    # Wrong: the counter without the digest.
    test "a file saved after the load holds the confirmation until it is loaded", %{sim: sim} do
      # The first check after a load reads a file that load did not.
      Sim.hook(sim, :check, fn {call, n, result} ->
        if call == %{} and n == 3 do
          Sim.save!(sim, "gateway.d/x.toml", Sim.route("x.example.com", "10.0.0.8:80"))
          Sim.check(sim, call)
        else
          result
        end
      end)

      Sim.hook(sim, :ask, fn n ->
        if n == 6, do: Sim.signal(sim)
        :answer
      end)

      result = publish(sim)
      assert {:ok, _, {:confirmed, body, {:socket, _, 2, digest}}} = result
      assert body["digest"] == digest
      assert {"x.example.com", "10.0.0.8:80"} in hosts(result)

      # The body is the one of the last check, and there was one per load.
      after_rename = Enum.drop_while(Sim.events(sim), &(elem(&1, 0) != :reload))
      assert body["mark"] == Sim.get(sim, :counts).check
      assert Enum.count(after_rename, &(elem(&1, 0) == :generated)) == 2
    end

    test "a file with an older id does not confirm", %{sim: sim} do
      Sim.hook(sim, :ask, fn
        3 ->
          text = File.read!(sim.path)
          File.write!(sim.path, String.replace(text, ~r/publication: \d+/, "publication: 1"))
          Sim.signal(sim)
          :answer

        _ ->
          :answer
      end)

      assert kind(publish(sim, confirm_timeout: 80)) == :pending
      # The gateway has loaded exactly what is on disk.
      assert Sim.head(sim).digest == Sim.load!(sim).digest
    end

    defp at_five(sim) do
      for _ <- 1..5, do: Sim.signal(sim)
      held(sim, [])
      Sim.clear(sim)
    end

    # From the third question on, the state of `change`.
    defp then_at(sim, change) do
      Sim.hook(sim, :ask, fn n ->
        if n == 3, do: change.()
        :answer
      end)
    end

    test "a refused reload above the note ends the wait", %{sim: sim} do
      at_five(sim)

      then_at(sim, fn ->
        Sim.begin(sim)
        Sim.finish(sim)
        Sim.save!(sim, "gateway.d/x.toml", "BROKEN = s3cret")
        Sim.begin(sim)
        Sim.finish(sim)
      end)

      log = capture_log(fn -> assert kind(publish(sim, budget: 5_000)) == :pending end)

      assert log =~ "(reload attempt 7 refused, parse; see the journal of mjolnir-gateway)"
      refute log =~ "s3cret"
      assert [_, note, last] = for({:ask, ask} <- Sim.events(sim), do: ask.head)
      assert {note.started, last.generation, last.rejected["attempt"]} == {5, 6, 7}
    end

    # Wrong: waiting on after the refusal, to the deadline or for a round more.
    test "the wait ends within two poll intervals of the refusal", %{sim: sim} do
      at_five(sim)
      parent = self()

      # Attempt 6 is applied and 7 is in flight when the third question is
      # answered. It is refused a moment later, between two rounds.
      then_at(sim, fn ->
        load(sim)
        Sim.save!(sim, "gateway.d/x.toml", "BROKEN")
        Sim.begin(sim)

        spawn_link(fn ->
          Process.sleep(100)
          Sim.finish(sim)
          send(parent, {:refused_at, System.monotonic_time(:millisecond)})
        end)
      end)

      poll = 400
      opts = [confirm_poll: poll, budget: 10_000]
      log = capture_log(fn -> assert kind(publish(sim, opts)) == :pending end)
      returned = System.monotonic_time(:millisecond)

      assert log =~ "(reload attempt 7 refused, parse;"
      assert_received {:refused_at, refused}
      assert (returned - refused) in 0..(2 * poll)
      assert [_, _, in_flight, last] = for({:ask, ask} <- Sim.events(sim), do: ask.head)
      assert {in_flight.started, in_flight.finished} == {7, 6}
      assert {last.generation, last.rejected["attempt"]} == {6, 7}
    end

    # Wrong: an answer compared with the note alone. Generation 6 is above it.
    test "an answer below one already seen decides nothing", %{sim: sim} do
      at_five(sim)

      Sim.hook(sim, :ask, fn
        # Generation 7, and the check that follows does not agree with it.
        3 -> for(_ <- 1..2, do: load(sim)) && :answer
        4 -> Sim.set(sim, started: 6, finished: 6, generation: 6) && :answer
        _ -> :answer
      end)

      Sim.hook(sim, :check, fn
        {call, 3, {:ok, body}} when call == %{} -> {:ok, %{body | "digest" => "other"}}
        {_, _, result} -> result
      end)

      log = capture_log(fn -> assert kind(publish(sim, confirm_timeout: 80)) == :pending end)
      assert log =~ "(generation)"
      heads = for {:ask, ask} <- Sim.events(sim), do: ask.head
      assert [5, 5, 7, 6 | _] = Enum.map(heads, & &1.generation)
      # All else agreed at 6.
      assert List.last(heads).digest == Sim.load!(sim).digest
      assert Sim.count(sim, :generated) == 1
    end

    test "attempt 6 refused and 7 applied goes on to the digests", %{sim: sim} do
      at_five(sim)

      then_at(sim, fn ->
        Sim.save!(sim, "gateway.d/x.toml", "BROKEN")
        Sim.begin(sim)
        Sim.remove!(sim, "gateway.d/x.toml")
        Sim.finish(sim)
        Sim.begin(sim)
        Sim.finish(sim)
      end)

      assert {:ok, _, {:confirmed, _, {:socket, _, 7, _}}} = publish(sim)
    end

    test "a reload in flight decides nothing", %{sim: sim} do
      for first <- [:refused, :applied] do
        Sim.set(sim, reloads: :auto)
        Sim.restart(sim)
        at_five(sim)

        then_at(sim, fn ->
          if first == :refused, do: Sim.save!(sim, "gateway.d/x.toml", "BROKEN")
          Sim.begin(sim)
          if first == :refused, do: Sim.remove!(sim, "gateway.d/x.toml")
          Sim.finish(sim)
          Sim.begin(sim)
        end)

        log =
          capture_log(fn ->
            assert kind(
                     publish(sim,
                       ip: "10.0.0.#{if first == :applied, do: 3, else: 4}",
                       confirm_timeout: 80
                     )
                   ) == :pending
          end)

        assert log =~ "(reload in flight)"
        after_reload = Enum.drop_while(Sim.events(sim), &(elem(&1, 0) != :reload))
        refute Enum.any?(after_reload, &(elem(&1, 0) == :check))
        assert Enum.count(after_reload, &(elem(&1, 0) == :ask)) > 3
      end
    end

    test "after a restart the count starts again and the gateway is signalled again", %{sim: sim} do
      published!(sim, ip: "10.0.0.9")

      # The new process started on the new files, and that does not confirm.
      Sim.hook(sim, :ask, fn n ->
        if n == 3, do: Sim.restart(sim)
        :answer
      end)

      Sim.set(sim, reloads: :dropped)
      assert kind(publish(sim, confirm_timeout: 80)) == :pending
      assert Sim.count(sim, :reload) == 2
      assert Sim.head(sim).digest == Sim.load!(sim).digest

      # The same, and the second signal is delivered.
      Sim.set(sim, reloads: :held)
      Sim.clear(sim)

      Sim.hook(sim, :ask, fn n ->
        if n == 3, do: Sim.restart(sim)
        if n == 4, do: load(sim)
        :answer
      end)

      assert {:ok, _, {:confirmed, _, {:socket, instance, 1, _}}} = publish(sim, ip: "10.0.0.3")
      assert instance == Sim.get(sim, :instance)
      assert Sim.count(sim, :reload) == 2
    end

    test "a copy that loaded the old file and answers late does not confirm", %{sim: sim} do
      published!(sim, ip: "10.0.0.9")
      old = Sim.load!(sim)

      Sim.hook(sim, :ask, fn n ->
        if n == 3, do: Sim.restart(sim, old)
        :answer
      end)

      Sim.set(sim, reloads: :dropped)
      assert kind(publish(sim, confirm_timeout: 80)) == :pending
      assert Sim.head(sim).digest == old.digest
      after_reload = Enum.drop_while(Sim.events(sim), &(elem(&1, 0) != :reload))
      refute Enum.any?(after_reload, &(elem(&1, 0) == :check))
    end

    test "a gateway that never reloads: unconfirmed, and the marker is not read", %{sim: sim} do
      Sim.set(sim, reloads: :dropped)
      assert kind(publish(sim, confirm_timeout: 80)) == :pending
      assert Sim.count(sim, :reload) == 1
      assert Sim.count(sim, :marker) == 0
    end

    test "a socket that goes silent after the note: unconfirmed at the deadline", %{sim: sim} do
      {_, socket} = Sim.listen(sim)
      Sim.hook(sim, :ask, fn n -> if n > 2, do: [:hang], else: :answer end)
      opts = Keyword.drop(Sim.opts(sim), [:serving, :unit_pids]) ++ socket

      {us, result} =
        :timer.tc(fn ->
          Publisher.render(
            Keyword.merge(opts,
              registry_entries: [row("app", "vm-b", @domain)],
              running_vm_ids: ["vm-b"],
              ip_resolver: fn _ -> "10.0.0.2" end,
              budget: 600
            )
          )
        end)

      assert kind(result) == :pending
      assert us < 1_500_000
      assert Sim.count(sim, :marker) == 0
      # The gateway did load it.
      assert Sim.head(sim).generation == 1
    end

    test "a failed reload command is waited for like any other", %{sim: sim} do
      reload = fn ->
        Sim.signal(sim)
        raise_free_error()
      end

      assert kind(publish(sim, reload: reload)) == :socket
    end

    defp raise_free_error, do: {:error, 1}
  end

  # ── C5b and C5c, at three of the four places ──────────────────────────────

  describe "C5b and C5c, where an answer is used" do
    test "a listener outside the process list, at each place", %{sim: sim} do
      for {at, expected} <- [{1, :socket}, {2, :pending}, {:wait, :pending}] do
        # The list is read before and after each question.
        {:ok, reads} = Agent.start_link(fn -> 0 end)

        pids = fn ->
          n = Agent.get_and_update(reads, &{div(&1, 2) + 1, &1 + 1})
          if n == at or (at == :wait and n > 2), do: {:ok, [1]}, else: {:ok, [4242]}
        end

        Sim.clear(sim)
        ip = "10.0.0.#{if at == :wait, do: 3, else: at + 3}"

        log =
          capture_log(fn ->
            assert {at, kind(publish(sim, ip: ip, unit_pids: pids, confirm_timeout: 80))} ==
                     {at, expected}
          end)

        if expected == :pending, do: assert(log =~ "(peer)")
        assert Sim.count(sim, :marker) == 0
        assert Sim.count(sim, :reload) == 1
      end
    end

    # At the unchanged check a bad answer forces the write, and the publication
    # can still be confirmed. At the note it is unconfirmed. In one round of the
    # wait it decides nothing, and the next good round confirms.
    test "each reply that is no answer, at each place", %{sim: sim} do
      {_, socket} = Sim.listen(sim)

      opts = fn ip ->
        Sim.opts(sim)
        |> Keyword.drop([:serving, :unit_pids])
        |> Keyword.merge(socket)
        |> Keyword.merge(
          registry_entries: [row("app", "vm-b", @domain)],
          running_vm_ids: ["vm-b"],
          extra_domains: [],
          ip_resolver: fn _ -> ip end,
          budget: 5_000
        )
      end

      assert kind(Publisher.render(opts.("10.0.0.2"))) == :socket
      ip = fn n -> "10.1.#{div(n, 250)}.#{rem(n, 250) + 1}" end
      replies = Replies.refused("10.0.0.1")

      capture_log(fn ->
        for {{label, _, build}, i} <- Enum.with_index(replies), at <- [1, 2, 3] do
          # At the unchanged check the good answer would have been unchanged.
          if at == 1, do: Sim.hook(sim, :ask, nil), else: Sim.clear(sim)
          address = ip.(if at == 1, do: max(3 * i - 1, 0), else: 3 * i + at)

          if at == 1 do
            assert kind(Publisher.render(opts.(address))) in [:socket, :unchanged]
            Sim.clear(sim)
          end

          ask_at(sim, at, fn -> build.(Sim.answer(sim), head(sim)) end)
          expected = if at == 2, do: :pending, else: :socket
          assert {label, at, kind(Publisher.render(opts.(address)))} == {label, at, expected}
          assert {label, at, Sim.count(sim, :marker)} == {label, at, 0}
          assert {label, at, Sim.count(sim, :reload)} == {label, at, 1}

          # What came right after the reply that is no answer, in full.
          events = Enum.map(Sim.events(sim), &step/1)
          assert {label, at, events} == {label, at, after_no_answer(at)}
        end
      end)
    end

    defp step({:ask, %{n: n}}), do: {:ask, n}
    defp step({:check, %{replace: _}}), do: :candidate
    defp step({kind, _}), do: kind

    # The unchanged check goes on to the write, without the file and the check
    # that only an answer leads to. The note ends the publication. In the wait
    # the round of question 3 reads and checks nothing, and the valid round of
    # question 4 reads and checks once.
    defp after_no_answer(1),
      do: [:check, {:ask, 1}, :candidate, {:ask, 2}, :reload, {:ask, 3}, :generated, :check]

    defp after_no_answer(2), do: [:check, {:ask, 1}, :candidate, {:ask, 2}, :reload]

    defp after_no_answer(3),
      do:
        [:check, {:ask, 1}, :candidate, {:ask, 2}, :reload] ++
          [{:ask, 3}, {:ask, 4}, :generated, :check]

    test "another digest at a generation already seen, at the note and in the wait", %{sim: sim} do
      {_, _, build} = Replies.contradiction()

      for {at, expected} <- [{2, :pending}, {4, :socket}] do
        Sim.clear(sim)
        published!(sim, ip: "10.0.0.#{at}1")

        # Something must be held: in the wait, the answer of the round before.
        held(sim, [])

        Sim.hook(sim, :ask, fn n ->
          if n == 6, do: load(sim)
          if n == at, do: hd(build.(Sim.answer(sim), head(sim))), else: :answer
        end)

        log =
          capture_log(fn ->
            assert {at, kind(publish(sim, ip: "10.0.0.#{at}2"))} == {at, expected}
          end)

        if at == 2, do: assert(log =~ "(contradiction)")
        assert Sim.count(sim, :marker) == 0
        Sim.hook(sim, :ask, nil)
        Sim.set(sim, reloads: :auto)
      end
    end

    defp head(sim), do: Sim.head(sim)

    defp load(sim) do
      Sim.begin(sim)
      Sim.finish(sim)
    end
  end

  # ── D7, what the log says of a budget ─────────────────────────────────────

  describe "C1 and C2, a budget that an answer passed is in the log" do
    setup do
      Logger.put_module_level(Publisher, :info)
      on_exit(fn -> Logger.delete_module_level(Publisher) end)
    end

    # Each really passes its budget. They are given to the client's own reader.
    defp over(word) do
      case word do
        "too_large" -> ~s({"v":1,"error":"too_large"}\n)
        "frame" -> String.duplicate(" ", 8 * 1024 * 1024)
        "heap" -> "[" <> String.duplicate("[1],", 2_000_000) <> "1]\n"
        "deadline" -> Process.sleep(1_200) && :answer
      end
    end

    # The one line that ends the publication, without its number.
    defp ending(sim, opts) do
      opts = Keyword.merge([budget: 6_000], opts)
      log = capture_log(fn -> send(self(), {:result, publish(sim, opts)}) end)
      assert_received {:result, result}
      assert [[line]] = Regex.scan(~r/publication \d+ (.*)$/m, log, capture: :all_but_first)
      {kind(result), line}
    end

    @tail "; an answer was outside a budget: "

    for word <- ~w(too_large frame heap deadline) do
      test "#{word}", %{sim: sim} do
        word = unquote(word)
        published!(sim, ip: "10.0.0.9")

        # At the unchanged check, and recovered from.
        ask_at(sim, 1, fn -> over(word) end)
        assert {:socket, line} = ending(sim, ip: "10.0.0.3")
        assert line =~ ~r/^confirmed by socket at generation \d+; an answer/
        assert String.ends_with?(line, @tail <> word <> " at the unchanged check")

        # At the note. It is the reason itself.
        Sim.clear(sim)
        ask_at(sim, 2, fn -> over(word) end)
        assert {:pending, line} = ending(sim, ip: "10.0.0.4")
        assert line == "was not confirmed (#{word}); leaving both generations running"

        # In one round of the wait, and recovered from.
        Sim.clear(sim)
        ask_at(sim, 3, fn -> over(word) end)
        assert {:socket, line} = ending(sim, ip: "10.0.0.5")
        assert line =~ ~r/^confirmed by socket at generation \d+; an answer/
        assert String.ends_with?(line, @tail <> word <> " at the wait")

        # In each round of the wait, to its end.
        Sim.clear(sim)
        Sim.hook(sim, :ask, fn n -> if n >= 3, do: over(word), else: :answer end)
        assert {:pending, line} = ending(sim, ip: "10.0.0.6", confirm_timeout: 700)
        assert line =~ "was not confirmed (#{word}); leaving both"
        assert String.ends_with?(line, @tail <> word <> " at the wait")

        # And nothing is left of it in the next publication.
        Sim.clear(sim)
        Sim.hook(sim, :ask, nil)
        assert {:socket, line} = ending(sim, ip: "10.0.0.7")
        refute line =~ "budget"
      end
    end

    # Wrong: one more question when no time is left. It can only say `deadline`.
    test "the end of the publication does not hide the reason", %{sim: sim} do
      Sim.hook(sim, :ask, fn n ->
        if n in [1, 2], do: :answer, else: over("too_large")
      end)

      # The wait and the publication end together, and a poll is longer than the
      # time that is left.
      {us, {kind, line}} =
        :timer.tc(fn -> ending(sim, budget: 500, confirm_poll: 350) end)

      assert kind == :pending
      assert line =~ "was not confirmed (too_large)"
      assert us in 450_000..800_000

      Sim.clear(sim)

      {us, {:pending, line}} =
        :timer.tc(fn -> ending(sim, ip: "10.0.0.3", budget: 300, confirm_poll: 60_000) end)

      assert line =~ "(too_large)"
      assert us < 800_000
    end

    test "a question that the end cuts short does not hide the reason either", %{sim: sim} do
      Sim.hook(sim, :ask, fn n ->
        cond do
          n in [1, 2] -> :answer
          n == 3 -> over("too_large")
          true -> Process.sleep(2_000) && :answer
        end
      end)

      assert {:pending, line} = ending(sim, budget: 500)
      assert line =~ "was not confirmed (too_large)"
      assert String.ends_with?(line, @tail <> "too_large and deadline at the wait")
    end

    # Wrong: a deadline that counts only when the question had its whole second.
    test "a last question that is cut short and gets part of a reply is named", %{sim: sim} do
      {_, socket} = Sim.listen(sim)
      held(sim, [])

      Sim.hook(sim, :ask, fn
        n when n in [1, 2] -> :answer
        3 -> Sim.begin(sim) && :answer
        _ -> [{:send, ~s({"v":1,)}, :hang]
      end)

      opts = [serving: nil, budget: 700] ++ socket
      assert {:pending, line} = ending(sim, opts)

      assert line ==
               "was not confirmed (reload in flight); leaving both generations running" <>
                 @tail <> "deadline at the wait"

      # The one question that failed is the fourth, with less than a second left.
      assert [_, _, %{started: 1, finished: 0}, _] =
               for({:ask, ask} <- Sim.events(sim), do: ask.head)
    end

    test "a later limit replaces an earlier one and its deadline", %{sim: sim} do
      Sim.hook(sim, :ask, fn n ->
        case n do
          3 -> over("too_large")
          4 -> over("deadline")
          5 -> over("frame")
          _ -> :answer
        end
      end)

      assert {:socket, line} = ending(sim, [])
      assert String.ends_with?(line, @tail <> "frame at the wait")
    end

    test "each place keeps its own reason, also when the marker decides", %{sim: sim} do
      Sim.hook(sim, :ask, fn n ->
        case n do
          1 -> over("frame")
          2 -> :answer
          _ -> over("too_large")
        end
      end)

      assert {:pending, line} = ending(sim, confirm_timeout: 60)

      assert String.ends_with?(
               line,
               @tail <> "frame at the unchanged check, too_large at the wait"
             )

      Sim.clear(sim)
      ask_at(sim, 1, fn -> over("frame") end)
      serving = looks(sim, [:socket, :absent])
      assert {:inference, line} = ending(sim, ip: "10.0.0.3", serving: serving)
      assert line == "confirmed by inference" <> @tail <> "frame at the unchanged check"

      Sim.clear(sim)
      ask_at(sim, 1, fn -> over("frame") end)
      serving = looks(sim, [:socket, :absent])
      opts = [ip: "10.0.0.4", serving: serving, read_applied: fn -> {:error, :enoent} end]
      assert {:pending, line} = ending(sim, opts ++ [confirm_timeout: 60])

      assert line ==
               "was not confirmed; leaving both generations running" <>
                 @tail <> "frame at the unchanged check"
    end
  end

  describe "a reload that does not return in time" do
    # Wrong: "apps.toml unchanged", which is only true before the rename.
    test "is said to have come after the write", %{sim: sim} do
      published!(sim, ip: "10.0.0.9")

      for mode <- [:auto, :off] do
        before = File.read!(sim.path)
        ip = if mode == :auto, do: "10.0.0.3", else: "10.0.0.4"
        slow = fn -> Process.sleep(1_000) end
        opts = [ip: ip, reload: slow, budget: 300, gateway_serving_query: mode]

        log =
          capture_log(fn -> assert publish(sim, opts) == {:error, :deadline} end)

        assert log =~ ~r/publication \d+ is written to apps.toml, and the reload did not return/
        assert log =~ "leaving both generations running"
        refute log =~ "unchanged"
        refute File.read!(sim.path) == before
        assert File.read!(sim.path) =~ ip
        assert Path.wildcard(sim.path <> ".*") == []
      end

      # Refused before the rename, the file is as it was.
      Sim.save!(sim, "gateway.d/x.toml", "BROKEN")
      before = File.read!(sim.path)
      log = capture_log(fn -> assert {:error, _} = publish(sim, ip: "10.0.0.5") end)
      assert log =~ "publication refused"
      assert log =~ "apps.toml unchanged"
      assert File.read!(sim.path) == before
    end

    test "and still says what the note was told", %{sim: sim} do
      ask_at(sim, 2, fn -> ~s({"v":1,"error":"too_large"}\n) end)
      slow = fn -> Process.sleep(1_000) end

      log =
        capture_log(fn ->
          assert publish(sim, reload: slow, budget: 300) == {:error, :deadline}
        end)

      assert log =~ "did not return (:deadline, too_large)"
    end
  end

  # ── C5f ───────────────────────────────────────────────────────────────────

  describe "C5f, unchanged" do
    test "an app left out for good is written once and reloads nothing afterwards", %{sim: sim} do
      hand = Sim.route("taken.example.com", "10.0.0.8:80")
      Sim.save!(sim, "gateway.d/hand.toml", hand)

      for left_out <- ["app.elsewhere.org", "taken.example.com"] do
        entries = [row("app", "vm-b", @domain), row("out", "vm-b", left_out)]

        assert {:ok, _, {:confirmed, _, [^left_out], first}} =
                 publish(sim, registry_entries: entries)

        assert elem(first, 0) ==
                 if(left_out == "app.elsewhere.org", do: :socket, else: :unchanged)

        stat = File.stat!(sim.path)
        text = File.read!(sim.path)
        generation = Sim.head(sim).generation

        for _ <- 1..2 do
          Sim.clear(sim)

          assert {:ok, _, {:confirmed, body, [^left_out], {:unchanged, _, ^generation, digest}}} =
                   publish(sim, registry_entries: entries)

          assert calls(sim) == [:check, :ask, :generated, :check]
          assert Sim.count(sim, :check) == 2
          assert body["mark"] == 2
          assert body["digest"] == digest
          assert File.stat!(sim.path).inode == stat.inode
          assert File.read!(sim.path) == text
          assert Sim.head(sim).generation == generation
        end
      end
    end

    defp changed(sim, opts \\ []) do
      Sim.clear(sim)
      before = File.read!(sim.path)
      result = publish(sim, opts)
      refute kind(result) == :unchanged
      assert Sim.count(sim, :reload) >= 1
      refute File.read!(sim.path) == before
      result
    end

    test "a reload in flight writes", %{sim: sim} do
      published!(sim)
      held(sim, [])
      Sim.begin(sim)
      changed(sim, confirm_timeout: 30)
    end

    test "a file that differs in a route writes", %{sim: sim} do
      published!(sim)
      text = File.read!(sim.path)
      File.write!(sim.path, text <> Sim.route("old.example.com", "10.0.0.9:80"))
      changed(sim)

      # And one that differs only in its id does not.
      File.write!(sim.path, String.replace(text, ~r/publication: \d+/, "publication: 7"))
      Sim.signal(sim)
      Sim.clear(sim)
      assert kind(publish(sim)) == :unchanged
      assert Sim.count(sim, :reload) == 0
    end

    test "a live table without a generated route, or with one more, writes", %{sim: sim} do
      published!(sim)

      for change <- [
            fn hosts -> Enum.reject(hosts, &(&1["fqdn"] == @domain)) end,
            fn hosts ->
              [host | _] = hosts
              hosts ++ [%{host | "fqdn" => "more.example.com"}]
            end
          ] do
        live = Sim.get(sim, :live)
        Sim.set(sim, live: %{live | hosts: change.(live.hosts)})
        changed(sim)
      end
    end

    test "a refused reload writes", %{sim: sim} do
      published!(sim)
      Sim.save!(sim, "gateway.d/x.toml", "BROKEN")
      Sim.signal(sim)
      Sim.remove!(sim, "gateway.d/x.toml")
      assert Sim.head(sim).rejected
      changed(sim)
    end

    test "a peer outside the unit writes", %{sim: sim} do
      published!(sim)
      changed(sim, unit_pids: fn -> {:ok, [1]} end)
    end

    test "a later check with another digest writes, and everything else agrees", %{sim: sim} do
      published!(sim)

      Sim.hook(sim, :check, fn
        {_, 2, {:ok, body}} -> {:ok, %{body | "digest" => String.duplicate("0", 64)}}
        {_, _, result} -> result
      end)

      Sim.clear(sim)
      result = publish(sim)
      assert kind(result) == :socket
      assert Enum.take(calls(sim), 5) == [:check, :ask, :generated, :check, :candidate]
    end

    test "the check after the answer is under the publication's deadline", %{sim: sim} do
      published!(sim)

      Sim.hook(sim, :check, fn {_, n, result} ->
        if n == 2, do: Process.sleep(250)
        result
      end)

      assert capture_log(fn -> assert kind(publish(sim, budget: 200)) == :pending end) =~
               "confirmed after the deadline"

      assert Sim.count(sim, :reload) == 0
    end

    # Wrong: the digest of the check of step 1.
    test "a saved file that was not loaded: the first pass loads it, the second is unchanged", %{
      sim: sim
    } do
      for {saved, n} <- [{:after_the_first_check, 1}, {:before_the_pass, 2}] do
        published!(sim, ip: "10.0.0.#{n}0")
        edit = Sim.route("x#{n}.example.com", "10.0.0.8:80")
        save = fn -> Sim.save!(sim, "gateway.d/x#{n}.toml", edit) end

        if saved == :before_the_pass, do: save.()

        Sim.hook(sim, :check, fn {_, n, result} ->
          if n == 1 and saved == :after_the_first_check, do: save.()
          result
        end)

        first = publish(sim, ip: "10.0.0.#{n}0")
        assert {saved, kind(first)} == {saved, :socket}
        assert {"x#{n}.example.com", "10.0.0.8:80"} in hosts(first)
        assert Sim.count(sim, :reload) == 1
        Sim.hook(sim, :check, nil)

        Sim.clear(sim)
        assert kind(publish(sim, ip: "10.0.0.#{n}0")) == :unchanged
        assert Sim.count(sim, :reload) == 0
      end
    end

    test "a shadow that is gone from disk is reloaded away on the first retry", %{sim: sim} do
      registry = [
        registry_entries: [row("app", "vm-b", @domain), row("x", "vm-b", "x.example.com")]
      ]

      extra = [extra_domains: [%{vm_id: "vm-b", fqdn: "x.example.com", port: 3000}]]

      for {names, n} <- [{registry, 1}, {extra, 2}] do
        Sim.save!(sim, "gateway.d/hand.toml", Sim.route("x.example.com", "10.0.0.8:80"))
        ip = "10.0.0.#{n + 1}"
        assert {:ok, _, {:confirmed, _, ["x.example.com"], _}} = publish(sim, [ip: ip] ++ names)

        # Nobody signals. The table still has the shadow.
        Sim.remove!(sim, "gateway.d/hand.toml")
        Sim.clear(sim)
        result = publish(sim, [ip: ip] ++ names)
        assert {:ok, _, {:confirmed, _, {:socket, _, _, _}}} = result
        assert Sim.count(sim, :reload) == 1

        assert [%{"source" => "gateway.d/apps.toml", "backend" => backend}] =
                 Enum.filter(Sim.get(sim, :live).hosts, &(&1["fqdn"] == "x.example.com"))

        assert backend == ip <> ":3000"
      end
    end
  end

  # ── C5g ───────────────────────────────────────────────────────────────────

  describe "C5g, which path" do
    test "no entry at the path, under the three settings", %{sim: sim} do
      Sim.set(sim, socket: :absent)

      log = capture_log(fn -> assert {:ok, _, {:confirmed, _}} = publish(sim) end)
      assert log =~ "serving socket absent"
      assert log =~ "confirming by inference"
      assert Sim.count(sim, :marker) > 0
      Sim.clear(sim)

      log =
        capture_log(fn ->
          assert kind(publish(sim, ip: "10.0.0.3", gateway_serving_query: :required)) == :pending
        end)

      assert log =~ "(absent)"
      assert Sim.count(sim, :marker) == 0
      Sim.clear(sim)

      # The entry is there again, and `off` does not look.
      Sim.set(sim, socket: :socket)
      never = fn _ -> flunk("the socket was looked at") end

      log =
        capture_log(fn ->
          assert {:ok, _, {:confirmed, _}} =
                   publish(sim, ip: "10.0.0.4", gateway_serving_query: :off, serving: never)
        end)

      refute log =~ "serving socket absent"
      assert Sim.count(sim, :marker) > 0
    end

    test "an entry that is not a working socket is never the fallback", %{sim: sim, dir: dir} do
      closed = Sim.socket_path()
      {:ok, listener} = :gen_tcp.listen(0, ifaddr: {:local, closed})
      :gen_tcp.close(listener)

      silent = Sim.socket_path()
      Sim.listener!(silent, fn -> [:hang] end)
      failing = Sim.socket_path()
      Sim.listener!(failing, fn -> [~s({"v":1,"error":"internal"}\n)] end)

      file = Path.join(dir, "file")
      File.write!(file, "")
      link = Path.join(dir, "link")
      File.ln_s!(failing, link)
      dangling = Path.join(dir, "dangling")
      File.ln_s!(Path.join(dir, "gone"), dangling)
      File.ln_s!(System.tmp_dir!(), Path.join(dir, "linked"))
      File.mkdir!(Path.join(dir, "shut"))
      File.chmod!(Path.join(dir, "shut"), 0o000)

      # Root may search any directory, so for root the refusal is a seam's.
      root? = System.cmd("id", ["-u"]) == {"0\n", 0}
      shut = Path.join([dir, "shut", "s.sock"])
      refused = fn :lstat -> {:unavailable, "permission"} end

      cases =
        [
          {"connect", closed},
          {"deadline", silent},
          {"error", failing},
          {"not_socket", file},
          {"link", link},
          {"link", dangling},
          {"link", Path.join([dir, "linked", "none.sock"])},
          {"permission", shut}
        ]

      for {{word, path}, i} <- Enum.with_index(cases) do
        Sim.clear(sim)

        log =
          capture_log(fn ->
            result =
              publish(sim,
                ip: "10.0.1.#{i + 1}",
                serving: if(root? and path == shut, do: refused),
                socket: path,
                unit_pids: fn -> {:ok, [Sim.os_pid()]} end,
                budget: 3_000
              )

            assert {word, kind(result)} == {word, :pending}
          end)

        assert log =~ "(#{word})"
        assert Sim.count(sim, :marker) == 0
      end

      File.chmod!(Path.join(dir, "shut"), 0o700)

      # A directory that does not exist is no entry.
      Sim.clear(sim)

      assert {:ok, _, {:confirmed, _}} =
               publish(sim,
                 ip: "10.0.1.99",
                 serving: nil,
                 socket: Path.join(dir, "none/serving.sock")
               )
    end

    # The path is looked at once for the unchanged pass, once for the note, and
    # once for each round of the wait.
    defp looks(sim, answers) do
      {:ok, n} = Agent.start_link(fn -> 0 end)
      seam = Sim.serving(sim)[:serving]

      fn
        :lstat ->
          at = Agent.get_and_update(n, &{&1, &1 + 1})
          Enum.at(answers, at, List.last(answers))

        request ->
          seam.(request)
      end
    end

    test "the note decides, and nothing after it", %{sim: sim} do
      # An answer first and no entry at the note.
      result = publish(sim, serving: looks(sim, [:socket, :absent]))
      assert kind(result) == :inference
      assert Sim.count(sim, :marker) > 0

      # No entry first and an answer at the note.
      Sim.clear(sim)

      assert kind(publish(sim, ip: "10.0.0.3", serving: looks(sim, [:absent, :socket]))) ==
               :socket

      assert Sim.count(sim, :marker) == 0

      # An answer at the note and no entry afterwards.
      Sim.clear(sim)
      serving = looks(sim, [:socket, :socket, :absent])

      log =
        capture_log(fn ->
          assert kind(publish(sim, ip: "10.0.0.4", serving: serving, confirm_timeout: 60)) ==
                   :pending
        end)

      assert log =~ "(absent)"
      assert Sim.count(sim, :marker) == 0
    end

    test "with routes disabled nothing is asked", %{sim: sim} do
      opts =
        Sim.opts(sim)
        |> Keyword.delete(:check)
        |> Keyword.merge(
          routes_enabled: false,
          serving: fn _ -> flunk("asked") end,
          unit_pids: fn -> flunk("asked") end,
          registry_entries: [],
          running_vm_ids: [],
          apexes: ["example.com"]
        )

      assert {:ok, []} = Mjolnir.Gateway.Routes.render_and_reload(opts)
      assert Sim.count(sim, :ask) == 0
    end
  end

  # ── C2 ────────────────────────────────────────────────────────────────────

  describe "C2, the result on its way to the deploy" do
    setup do
      %{ctx: Cutover.start!() |> Cutover.on_a!()}
    end

    test "the term reaches the caller, and only a name left out is retried", %{ctx: ctx} do
      Cutover.seed!(ctx, "app", ctx.b, @domain)
      name = Cutover.reconciler!(ctx, retry_ms: 400)
      digest = fn -> Sim.head(ctx.sim).digest end

      assert {:ok, :confirmed, %{"hosts" => [_]}, [], {:socket, _, 2, socket}} =
               RouteReconciler.publish(name, 5_000)

      assert socket == digest.()
      assert {:ok, :confirmed, _, [], {:unchanged, _, 2, ^socket}} = RouteReconciler.publish(name)
      Sim.clear(ctx.sim)
      Process.sleep(900)
      assert Sim.events(ctx.sim) == []

      # With a name left out: retried, and each retry is unchanged.
      Cutover.seed!(ctx, "out", ctx.b, "out.elsewhere.org")

      assert {:ok, :confirmed, _, ["out.elsewhere.org"], {:unchanged, _, 2, ^socket}} =
               RouteReconciler.publish(name)

      # The second retry is over, and the next one is a whole period away. It must
      # not come between the row below and the publication that writes it.
      Sim.clear(ctx.sim)
      assert retried?(ctx.sim, 2)
      Process.sleep(50)
      assert Sim.count(ctx.sim, :ask) >= 2
      assert Sim.count(ctx.sim, :check) >= 2 * (Sim.count(ctx.sim, :ask) - 1)
      assert Sim.count(ctx.sim, :reload) == 0

      # A write with a name left out carries both, and is retried too.
      Cutover.seed!(ctx, "new", ctx.b, "new.example.com")

      assert {:ok, :confirmed, _, ["out.elsewhere.org"], {:socket, _, 3, _}} =
               RouteReconciler.publish(name)
    end

    defp retried?(sim, times, left \\ 1_000) do
      cond do
        Sim.count(sim, :ask) >= times -> true
        left == 0 -> false
        true -> Process.sleep(5) && retried?(sim, times, left - 1)
      end
    end

    test "an unconfirmed publication is retried", %{ctx: ctx} do
      Cutover.seed!(ctx, "app", ctx.b, @domain)
      Sim.set(ctx.sim, reloads: :dropped)
      name = Cutover.reconciler!(ctx, retry_ms: 40, render: [confirm_timeout: 30])
      assert {:ok, :pending} = RouteReconciler.publish(name)
      Sim.set(ctx.sim, reloads: :auto)
      Process.sleep(250)
      assert Sim.head(ctx.sim).digest == Sim.load!(ctx.sim).digest
    end

    test "inference keeps the tuples of the deployed controller", %{ctx: ctx} do
      Cutover.seed!(ctx, "app", ctx.b, @domain)
      Sim.set(ctx.sim, socket: :absent)
      name = Cutover.reconciler!(ctx)
      assert {:ok, :confirmed, %{}} = RouteReconciler.publish(name)
      Cutover.seed!(ctx, "out", ctx.b, "out.elsewhere.org")
      assert {:ok, :confirmed, %{}, ["out.elsewhere.org"]} = RouteReconciler.publish(name)
    end

    test "the mode is logged when the reconciler starts, and not again", %{ctx: ctx} do
      log =
        capture_log(fn ->
          name = Cutover.reconciler!(ctx, render: [gateway_serving_query: "sometimes"])
          for _ <- 1..2, do: RouteReconciler.publish(name)
        end)

      assert length(Regex.scan(~r/serving query mode is required/, log)) == 1
      assert log =~ "is not auto, off or required"
    end

    test "one line says how a publication ended", %{ctx: ctx} do
      Logger.put_module_level(Publisher, :info)
      on_exit(fn -> Logger.delete_module_level(Publisher) end)
      Cutover.seed!(ctx, "app", ctx.b, @domain)
      name = Cutover.reconciler!(ctx, render: [confirm_timeout: 60])

      line = fn ->
        log = capture_log(fn -> RouteReconciler.publish(name) end)
        assert [line] = Regex.scan(~r/publication \d+ (.*)$/m, log, capture: :all_but_first)
        hd(line)
      end

      assert line.() =~ "confirmed by socket at generation 2"
      assert line.() =~ "confirmed by unchanged at generation 2"
      Sim.set(ctx.sim, reloads: :dropped)
      Cutover.seed!(ctx, "new", ctx.b, "new.example.com")
      assert line.() =~ "was not confirmed (no reload after the rename)"
      Sim.set(ctx.sim, reloads: :auto, socket: :absent)
      Cutover.seed!(ctx, "new2", ctx.b, "new2.example.com")
      assert line.() =~ "confirmed by inference"
    end
  end
end
