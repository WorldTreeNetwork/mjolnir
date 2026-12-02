# Independent probes of 1e0e3118

Local Elixir/Mix only, exact source `1e0e31184d4edbd177d511eb2dd5e648e28680d0`. No production or Rust/Framework work. Run in a fresh Mix VM with `TMPDIR=/tmp/mjr1e MIX_ENV=test mix run --no-start /tmp/mjr1e-final-probe.exs`; create `/tmp/mjr1e` first and use a fresh `/tmp/mjr1e/final` directory. The script uses production default worker names in that isolated VM, real Quota, and ordinary filesystem generation IO. The function sink returns :ok and is never reached.

```elixir
alias Mjolnir.Relay.{Quota, QuotaExport}
env = %{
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
wait = fn fun -> Enum.find(1..1000, fn _ -> fun.() || (Process.sleep(2); false) end) || raise "wait failed" end
{:ok, q} = Quota.start_link(name: :review_quota)
Process.unlink(q)
:sys.suspend(q)
{:ok, ex} = QuotaExport.start_link(name: :review_export, quota: :review_quota, period: :manual, env: env, state_dir: "/tmp/mjr1e/final", snapshot_deadline: 100, final_deadline: 2_000, sink: {:fun, fn _ -> :ok end})
Process.unlink(ex)
File.mkdir_p!("/tmp/mjr1e/final")
{us, :ok} = :timer.tc(fn -> GenServer.stop(ex, :normal, 5_000) end)
IO.inspect(div(us, 1000), label: "default final stop milliseconds")
build = Process.whereis(:mjolnir_quota_export_build)
IO.inspect(Process.info(build, [:links, :max_heap_size]), label: "pending build after stop")
IO.inspect({Process.alive?(ex), File.exists?("/tmp/mjr1e/final/quota-generation")}, label: "before reply: exporter alive, generation exists")
:sys.resume(q)
wait.(fn -> File.exists?("/tmp/mjr1e/final/quota-generation") end)
IO.inspect({Process.alive?(ex), File.exists?("/tmp/mjr1e/final/quota-generation")}, label: "after late reply: exporter alive, NEW generation exists")
wait.(fn -> Process.whereis(:mjolnir_quota_export_io) == nil end)
GenServer.stop(q)
```

Observed (exit 0):

```text
default final stop milliseconds: 2001
pending build after stop: [
  links: [],
  max_heap_size: %{error_logger: true, include_shared_binaries: false, kill: true, size: 0}
]
before reply: exporter alive, generation exists: {false, false}
after late reply: exporter alive, NEW generation exists: {false, true}
```

Heap size zero means the killing heap cap is disabled, despite the default kill field being true. This is correct during the pending request.

A first variant used a 100 ms ordinary snapshot deadline and 100 ms final deadline, ticked while Quota was suspended, waited for failures == 1, stopped the exporter, and then resumed Quota. It produced the same before `{false, false}` / after `{false, true}` result. Both runs wait for the raw worker name to release normally before stopping Quota. No worker is killed. Initial scratch-script compilation failed because an extracted env helper still referred to `phase`; corrected to the literal owner_book before either successful run. That harness error is not a product finding.

The generation record appears only after the exporter has died and the late copy request has returned. This specifically demonstrates a new raw operation after expiry; it does not claim that stop itself exceeded its bound or that failure accounting accepted a late success.

## Suite evidence

Relay: seed 842786, 109 passed in 14.3 s.

Full Mix: seed 615983, max_cases 20, 2076/2077 passed and 82 excluded in 66.6 s. Sole failure:

```text
1) test VM.spawn/1 refuses published ports before any VM process starts (Mjolnir.PublishedPortsTest)
   test/mjolnir/published_ports_test.exs:627
   Assertion with == failed
   code: assert Registry.count(Mjolnir.VMRegistry) == before
   left: 0
   right: 2
   test/mjolnir/published_ports_test.exs:639
```

`TMPDIR=/tmp/mjr1e mix test test/mjolnir/published_ports_test.exs:627 --seed 615983`: 1 passed, 30 excluded, 0.1 s. Follow-up mjolnir-6d1y. This is not the historical mint worst-build failure and not the builder's earlier export worker population assertion. Existing compiler warnings occurred. Local full logs were `/tmp/mjr1e-relay.log`, `/tmp/mjr1e-full.log`, `/tmp/mjr1e-published.log`, `/tmp/mjr1e-probe.log`, and `/tmp/mjr1e-final-probe.log`.
