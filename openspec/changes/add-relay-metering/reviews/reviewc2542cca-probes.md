# Independent probes at c2542cca

Run locally with `MIX_ENV=test mix run --no-start /tmp/mjrc254-probe.exs`. No application start, production access, Rust build, or Framework job. Controlled IO devices and explicit process suspension model stalled services; the orphan IO probe uses a blocked receive, not a physical dirty syscall. The production supervision strategy is reproduced. The deadline probe uses the existing injected directory-sync callback to consume 1500 ms and suspend the slot before output.

```elixir
alias Mjolnir.Relay.{Quota, QuotaExport}
alias Mjolnir.Relay.QuotaExport.Slot
Process.flag(:trap_exit, true)
env = %{"MJOLNIR_RELAY_LIMITS" => "true", "MJOLNIR_RELAY_LIMITS_PHASE" => "owner_book", "MJOLNIR_RELAY_MINT_PER_MIN" => "120", "MJOLNIR_RELAY_MINT_FAIL_PER_MIN" => "60", "MJOLNIR_RELAY_MINT_FAIL_BURST" => "10", "MJOLNIR_RELAY_MINT_INFLIGHT" => "4", "MJOLNIR_RELAY_MINT_INFLIGHT_GLOBAL" => "32", "MJOLNIR_RELAY_MAX_OWNERS" => "4096", "MJOLNIR_RELAY_MAX_SESSIONS" => "64", "MJOLNIR_RELAY_MAX_PULLS" => "48", "MJOLNIR_RELAY_INGRESS_BPS" => "32000000", "MJOLNIR_RELAY_EGRESS_BPS" => "64000000", "MJOLNIR_RELAY_BURST_MS" => "2000", "MJOLNIR_RELAY_ROOM_BREAKOUT" => "64"}
{:ok, cfg} = Quota.config(env)
{:ok, q} = Quota.start_link(name: :review_quota)
{:ok, s} = Slot.start_link(name: nil)
{:ok, b} = Slot.run(s, fn -> receive do :release -> :ok end end, 1_000_000, 1000)
send(b, :go)
File.mkdir_p!("/tmp/mjrc254-state")
opts = [name: nil, quota: :review_quota, slot: s, env: env, period: :manual, final_deadline: 20, snapshot_deadline: 5000, state_dir: "/tmp/mjrc254-state", sink: {:fun, fn _ -> :ok end}]
{:ok, ex} = QuotaExport.start_link(opts)
:sys.get_state(q)
:sys.suspend(q)
for n <- 1..1000 do
  QuotaExport.tick(ex)
  if n in [100, 500, 1000], do: IO.inspect({n, Process.info(q, :message_queue_len)}, label: "SUSPENDED_QUOTA")
end
:sys.resume(q)
st = :sys.get_state(q)
IO.inspect({st.export.failures, map_size(st.export.open), map_size(st.export.exporters)}, label: "DRAINED")
# A quota-only restart is the production one_for_one supervisor behavior.
Process.exit(q, :kill)
Process.sleep(20)
{:ok, q2} = Quota.start_link(name: :review_quota)
# existing exporter starts an actual pending attempt after slot release
send(b, :release)
Process.sleep(20)
# Keep snapshot output pending, so exporter death must settle it.
GenServer.stop(ex, :normal)
{:ok, ex2} = QuotaExport.start_link(Keyword.put(opts, :sink, {:fun, fn _ -> receive do :release -> :ok end end}))
:sys.get_state(q2)
Process.exit(q2, :kill)
Process.sleep(20)
{:ok, q3} = Quota.start_link(name: :review_quota)
QuotaExport.tick(ex2)
Process.sleep(150)
IO.inspect(:sys.get_state(q3).export, label: "QUOTA_RESTART_BEFORE_DEATH")
Process.exit(ex2, :kill)
Process.sleep(30)
IO.inspect(:sys.get_state(q3).export, label: "QUOTA_RESTART_AFTER_DEATH")
# Counter boundary: max-u64 is valid, max+1 must refuse encode.
:sys.replace_state(q3, fn st -> put_in(st.export.failures, 0xFFFF_FFFF_FFFF_FFFF) end)
{:ok, copy} = Quota.export_copy(q3, cfg, 1000)
IO.inspect(elem(QuotaExport.encode(copy, cfg, 1), 0), label: "MAX_U64")
:sys.replace_state(q3, fn st -> put_in(st.export.failures, 0x1_0000_0000_0000_0000) end)
{:ok, copy} = Quota.export_copy(q3, cfg, 1000)
IO.inspect(QuotaExport.encode(copy, cfg, 1), label: "OVER_U64")
# Same permanent/one_for_one slot supervision as application. Device never receives.
device = spawn(fn -> receive do :release -> :ok end end)
{:ok, sup} = Supervisor.start_link([{Slot, [name: :review_slot]}], strategy: :one_for_one, max_restarts: 20)
for n <- 1..4 do
  slot = Process.whereis(:review_slot)
  {:ok, _} = Slot.write(slot, {:device, device}, "review line\n", 1000)
  Process.sleep(20)
  %{pid: writer} = Slot.output(slot)
  Process.exit(slot, :kill)
  Process.sleep(30)
  IO.inspect({n, Process.alive?(writer), Process.info(device, :message_queue_len)}, label: "SLOT_RESTART")
end
Supervisor.stop(sup)
Process.exit(device, :kill)
# Old file-IO worker also outlives a slot restart; no real dirty syscall needed.
{:ok, sup} = Supervisor.start_link([{Slot, [name: :review_slot]}], strategy: :one_for_one, max_restarts: 20)
me = self()
ios = for _ <- 1..3 do
  slot = Process.whereis(:review_slot)
  {:ok, build} = Slot.run(slot, fn -> Slot.io(slot, fn -> send(me, {:io, self()}); receive do :release -> :ok end end, System.monotonic_time(:millisecond)+1000) end, 1_000_000, 1000)
  send(build, :go)
  io = receive do {:io, pid} -> pid after 2000 -> raise "no IO" end
  Process.exit(slot, :kill)
  Process.sleep(30)
  io
end
IO.inspect(Enum.count(ios, &Process.alive?/1), label: "ORPHAN_IO_WORKERS")
Enum.each(ios, &send(&1, :release))
Supervisor.stop(sup)
:sys.replace_state(q3, fn st -> put_in(st.export.failures, 0) end)
{:ok, deadline_slot} = Slot.start_link(name: nil)
File.mkdir_p!("/tmp/mjrc254-deadline")
{:ok, deadline_ex} = QuotaExport.start_link(Keyword.merge(opts, slot: deadline_slot, final_deadline: 2000, write_timeout: 2000, state_dir: "/tmp/mjrc254-deadline", dir_sync: fn _ -> Process.sleep(1500); :sys.suspend(deadline_slot); :ok end))
{us, :ok} = :timer.tc(fn -> GenServer.stop(deadline_ex, :normal, 6000) end)
IO.inspect(div(us, 1000), label: "ABSOLUTE_2000_STOP_MS")
:sys.resume(deadline_slot)
```

Final run output (compiler warnings omitted):

```text
SUSPENDED_QUOTA: {100, {:message_queue_len, 200}}
SUSPENDED_QUOTA: {500, {:message_queue_len, 1000}}
SUSPENDED_QUOTA: {1000, {:message_queue_len, 2000}}
DRAINED: {1000, 0, 1}
QUOTA_RESTART_BEFORE_DEATH: %{
  open: %{{#Reference<0.3516137340.3363831809.118715>, 1} => true},
  failures: 0,
  exporters: %{}
}
QUOTA_RESTART_AFTER_DEATH: %{
  open: %{{#Reference<0.3516137340.3363831809.118715>, 1} => true},
  failures: 0,
  exporters: %{}
}
MAX_U64: :ok
OVER_U64: {:error, :counter_overflow}
SLOT_RESTART: {1, false, {:message_queue_len, 1}}
SLOT_RESTART: {2, false, {:message_queue_len, 2}}
SLOT_RESTART: {3, false, {:message_queue_len, 3}}
SLOT_RESTART: {4, false, {:message_queue_len, 4}}
ORPHAN_IO_WORKERS: 3
ABSOLUTE_2000_STOP_MS: 3505
```
