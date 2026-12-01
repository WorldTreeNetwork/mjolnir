# Independent probes at 64c94530

Run locally from the repository with `MIX_ENV=test mix run --no-start /tmp/mj-review64.exs`. Save the following script at that path. It creates isolated quota/exporter/slot processes, uses a unique temporary directory and removes its files. It does not start the application or access production. The IO-allocation probe uses the same public slot and file reader as the exporter, with instrumentation inside the IO callback; the blocked-output probe is an Erlang IO protocol device, not a physical terminal.

```elixir
alias Mjolnir.Relay.{Quota, QuotaExport}
alias Mjolnir.Relay.QuotaExport.{Slot, Assembler}
env = %{"MJOLNIR_RELAY_LIMITS" => "true", "MJOLNIR_RELAY_LIMITS_PHASE" => "owner_book",
"MJOLNIR_RELAY_MINT_PER_MIN" => "120", "MJOLNIR_RELAY_MINT_FAIL_PER_MIN" => "60",
"MJOLNIR_RELAY_MINT_FAIL_BURST" => "10", "MJOLNIR_RELAY_MINT_INFLIGHT" => "4",
"MJOLNIR_RELAY_MINT_INFLIGHT_GLOBAL" => "32", "MJOLNIR_RELAY_MAX_OWNERS" => "4096",
"MJOLNIR_RELAY_MAX_SESSIONS" => "64", "MJOLNIR_RELAY_MAX_PULLS" => "48",
"MJOLNIR_RELAY_INGRESS_BPS" => "32000000", "MJOLNIR_RELAY_EGRESS_BPS" => "64000000",
"MJOLNIR_RELAY_BURST_MS" => "2000", "MJOLNIR_RELAY_ROOM_BREAKOUT" => "64"}
dir = "/tmp/mj-review64-#{System.unique_integer([:positive])}"
File.mkdir_p!(dir)
{:ok, q} = Quota.start_link(name: nil)
{:ok, slot} = Slot.start_link(name: nil)
{:ok, store} = Agent.start_link(fn -> {true, []} end)
sink = {:fun, fn line -> Agent.get_and_update(store, fn
  {true, lines} -> {{:error, :probe}, {true, lines}}
  {false, lines} -> {:ok, {false, [line | lines]}}
end) end}
opts = [name: nil, quota: q, slot: slot, sink: sink, env: env, state_dir: dir,
period: :manual, final_deadline: 100, snapshot_deadline: 500]
run = fn ex -> QuotaExport.tick(ex); QuotaExport.settle(ex) end
{:ok, ex} = QuotaExport.start_link(opts)
Process.unlink(ex)
IO.inspect(run.(ex), label: "failed attempt")
Agent.update(store, fn {_, l} -> {false, l} end)
IO.inspect(run.(ex), label: "before restart")
Process.exit(ex, :kill)
Process.sleep(20)
{:ok, ex2} = QuotaExport.start_link(opts)
Process.unlink(ex2)
IO.inspect(run.(ex2), label: "after restart")
Agent.get(store, fn {_, lines} -> Enum.reverse(lines) end)
|> Enum.each(fn line ->
  {:ok, s, _} = Assembler.feed(Assembler.new(), String.trim_trailing(line, "\n"))
  IO.inspect({s.process_nonce, s.snapshot_id, s.complete["export_failures"]}, label: "identity and failures")
end)
GenServer.stop(ex2, :normal)

# Exercise the same uncapped IO worker and read_env function used by configuration/1.
path = Path.join(dir, "relay.env")
File.write!(path, "IGNORED=" <> :binary.copy("x", 24 * 1024 * 1024))
caller = self()
{:ok, worker} = Slot.run(slot, fn ->
  Slot.io(slot, fn ->
    {:ok, map} = QuotaExport.read_env(path)
    bytes = byte_size(map["IGNORED"])
    info = Process.info(self(), [:memory, :binary, :max_heap_size])
    send(caller, {:allocation, bytes, info})
    :ok
  end, System.monotonic_time(:millisecond) + 5000)
end, div(8 * 1024 * 1024, 8), 1000)
send(worker, :go)
receive do
  {:allocation, bytes, info} -> IO.inspect({bytes, info}, label: "IO read allocation")
after 6000 -> raise "IO probe timeout"
end
Process.sleep(20)

# A blocked IO server retains requests even after the sending writer is reaped.
device = spawn(fn -> receive do :stop -> :ok end end)
for _ <- 1..4 do
  {:ok, e} = QuotaExport.start_link(Keyword.merge(opts, sink: {:device, device}, write_timeout: 20))
  Process.unlink(e)
  run.(e)
  writer = :sys.get_state(e).writer
  GenServer.stop(e, :normal)
  IO.inspect({Process.alive?(writer), Process.info(device, :message_queue_len)}, label: "reaped writer / residual IO requests")
end
send(device, :stop)
for {label, input} <- [
  {"depth", String.duplicate("[", 16000) <> String.duplicate("]", 16000)},
  {"integer", "{\"x\":" <> String.duplicate("9", 30000) <> "}"},
  {"utf8", <<255>>}
] do
  {us, result} = :timer.tc(fn -> Assembler.push(Assembler.new(), input) end)
  IO.inspect({label, byte_size(input), us, result}, label: "parser refusal")
end
File.rm_rf!(dir)
```

## Observed output

Existing compiler warnings omitted. Addresses, nonce and timings vary.

```text
failed attempt: %{
  pending: 0,
  off: 0,
  sent: 0,
  failures: 1,
  building: false,
  issued: 1,
  transmitting: false,
  writer_busy: false
}
before restart: %{
  pending: 0,
  off: 0,
  sent: 1,
  failures: 1,
  building: false,
  issued: 2,
  transmitting: false,
  writer_busy: false
}
after restart: %{
  pending: 0,
  off: 0,
  sent: 1,
  failures: 0,
  building: false,
  issued: 1,
  transmitting: false,
  writer_busy: false
}
identity and failures: {"30c63a84da83333b12a42d6754b8af23", 2, 1}
identity and failures: {"30c63a84da83333b12a42d6754b8af23", 3, 0}
IO read allocation: {25165824,
 [
   memory: 2944,
   binary: [{4611473448, 25165832, 1}],
   max_heap_size: %{
     error_logger: true,
     include_shared_binaries: false,
     kill: true,
     size: 0
   }
 ]}
reaped writer / residual IO requests: {false, {:message_queue_len, 1}}
reaped writer / residual IO requests: {false, {:message_queue_len, 2}}
reaped writer / residual IO requests: {false, {:message_queue_len, 3}}
reaped writer / residual IO requests: {false, {:message_queue_len, 4}}
parser refusal: {"depth", 32000, 611,
 {:error, :schema,
  %Mjolnir.Relay.QuotaExport.Assembler{
    current: nil,
    next: 0,
    owners: [],
    count: 0,
    bytes: 0,
    last_owner: nil
  }}}
parser refusal: {"integer", 30006, 76,
 {:error, :schema,
  %Mjolnir.Relay.QuotaExport.Assembler{
    current: nil,
    next: 0,
    owners: [],
    count: 0,
    bytes: 0,
    last_owner: nil
  }}}
parser refusal: {"utf8", 1, 4,
 {:error, :schema,
  %Mjolnir.Relay.QuotaExport.Assembler{
    current: nil,
    next: 0,
    owners: [],
    count: 0,
    bytes: 0,
    last_owner: nil
  }}}
```
