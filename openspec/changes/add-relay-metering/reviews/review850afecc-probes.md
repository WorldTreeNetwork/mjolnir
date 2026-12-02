# Independent verification of 850afecc

Exact source `850afecc7afafb452a00979689f2f3642a8ab05b`. All commands local, no source edits or Rust/Framework build.

## Relay suite

`mkdir -p /tmp/mjr850` then `TMPDIR=/tmp/mjr850 mix test test/mjolnir/relay`: 114 passed, seed 748333, 18.5 s. Log `/tmp/mjr850-relay.log` (local scratch, not a durable artifact).

## Pre-fix red control

Extract `git show 1e0e3118:lib/mjolnir/relay/quota_export.ex` to `/tmp/mjr850/pre.ex`. Copy the exact current `test/mjolnir/relay/quota_export_test.exs` to `/tmp/mjr850/red_test.exs`, adding only `d1_late: true` to the `@tag timeout: 30_000` immediately before the generated D1 late-Quota tests. Run the following in a separate VM with `TMPDIR=/tmp/mjr850 MIX_ENV=test mix run --no-start /tmp/mjr850/red.exs`:

```elixir
Code.compiler_options(ignore_module_conflict: true)
Code.compile_file("/tmp/mjr850/pre.ex")
ExUnit.start(exclude: [:test], include: [:d1_late], seed: 850)
Code.require_file("/tmp/mjr850/red_test.exs")
```

This replaces only the loaded modules in that VM, not source or compiled files on disk. Result: 0/2 passed, 55 excluded, exit 2. Both default 2 s shutdown and 100 ms tick variants fail the empty-directory assertion with `["quota-generation"]`. Local log `/tmp/mjr850-red.log`.

## Additional live-body and latch probe

Run in a fresh VM with `TMPDIR=/tmp/mjr850 MIX_ENV=test mix run --no-start /tmp/mjr850/probe.exs`. The worker checks keep the process alive after the body returns, so a name cannot disappear merely through process exit. For the latch case, suspend the build while generation is in its sync callback; let IO finish, suspend exporter callback processing while keeping it alive, then resume the build after its deadline. Inspect the queued result before resuming the exporter. This exercises the returned latch and the existing stale-result guard, without changing production source. The sync callback is an existing test seam; real generation-file allocation still runs.

Observed exit 0: all four expired/orphaned worker bodies return unclaimed with no operation; allocated generation equals the file; exporter ends with issued 1, failures 1, sent 0, open 0 and last_failure `:build_timeout`. No stale output. Local log `/tmp/mjr850-probe.log`.

```elixir
alias Mjolnir.Relay.{Quota, QuotaExport}
env =     %{
      "MJOLNIR_RELAY_LIMITS" => "true",
      "MJOLNIR_RELAY_LIMITS_PHASE" => "owner_book",
      "MJOLNIR_RELAY_MINT_PER_MIN" => "120",
      "MJOLNIR_RELAY_MINT_FAIL_PER_MIN" => "60",
      "MJOLNIR_RELAY_MINT_FAIL_BURST" => "10",
      "MJOLNIR_RELAY_MINT_INFLIGHT" => "4",
      "MJOLNIR_RELAY_MINT_INFLIGHT_GLOBAL" => "32",
      "MJOLNIR_RELAY_MAX_OWNERS" => "4096",
      "MJOLNIR_RELAY_MAX_SESSIONS" => "64",
      "MJOLNIR_RELAY_MAX_PULLS" => "48",
      "MJOLNIR_RELAY_INGRESS_BPS" => "32000000",
      "MJOLNIR_RELAY_EGRESS_BPS" => "64000000",
      "MJOLNIR_RELAY_BURST_MS" => "2000",
      "MJOLNIR_RELAY_ROOM_BREAKOUT" => "64"
    }

me = self()
now = fn -> System.monotonic_time(:millisecond) end
for kind <- [:io, :out], expired <- [true, false] do
  dead = spawn(fn -> :ok end)
  mon = Process.monitor(dead)
  receive do {:DOWN, ^mon, _, _, _} -> :ok end
  work = %{exporter: if(expired, do: me, else: dead), until: now.() + if(expired, do: -1, else: 10000)}
  name = :"review_#{kind}_#{expired}"
  worker = spawn(fn ->
    result = case kind do
      :io -> QuotaExport.io_worker(work, name, fn -> send(me, :unexpected_action) end)
      :out -> QuotaExport.out_worker(work, name, {:fun, fn _ -> send(me, :unexpected_action) end}, "x")
    end
    send(me, {:checked, self(), result, Process.whereis(name)})
    receive do :release -> :ok end
  end)
  receive do
    {:checked, ^worker, {:error, :deadline}, nil} -> IO.inspect({kind, expired}, label: "unclaimed while worker still alive")
  after 2000 -> raise "worker failed" end
  receive do :unexpected_action -> raise "action ran" after 0 -> :ok end
  send(worker, :release)
end
{:ok, q} = Quota.start_link(name: :review_latch_quota)
names = %{build: :review_latch_build, io: :review_latch_io, out: :review_latch_out}
dir = "/tmp/mjr850/latch-#{System.unique_integer([:positive])}"
File.mkdir_p!(dir)
sync = fn _ ->
  send(me, {:sync_enter, self()})
  receive do :finish_sync -> :ok end
end
{:ok, ex} = QuotaExport.start_link(name: :review_latch_export, quota: q, names: names, env: env, state_dir: dir, period: :manual, snapshot_deadline: 1000, final_deadline: 1, dir_sync: sync, sink: {:fun, fn _ -> send(me, :unexpected_output); :ok end})
Process.unlink(ex)
QuotaExport.tick(ex)
io = receive do {:sync_enter, pid} -> pid after 3000 -> raise "no sync" end
build = Process.whereis(names.build)
:erlang.suspend_process(build)
:sys.suspend(ex)
send(io, :finish_sync)
ref = Process.monitor(io)
receive do {:DOWN, ^ref, _, _, _} -> :ok after 2000 -> raise "io did not finish" end
Process.sleep(1100)
:erlang.resume_process(build)
ref = Process.monitor(build)
receive do {:DOWN, ^ref, _, _, _} -> :ok after 2000 -> raise "build did not finish" end
{:messages, messages} = Process.info(ex, :messages)
{:build_result, ^build, {_tag, {:error, :deadline, {nonce, generation}}}} = Enum.find(messages, &match?({:build_result, _, _}, &1))
true = QuotaExport.nonce?(nonce)
true = generation == String.to_integer(String.trim(File.read!(Path.join(dir, "quota-generation"))))
IO.inspect(generation, label: "post-generation expiry preserves allocated latch")
:sys.resume(ex)
stats = QuotaExport.stats(ex)
0 = stats.sent
1 = stats.failures
0 = stats.open
receive do :unexpected_output -> raise "stale output" after 0 -> :ok end
IO.inspect(stats, label: "late result cannot succeed")
GenServer.stop(ex)
GenServer.stop(q)
```
