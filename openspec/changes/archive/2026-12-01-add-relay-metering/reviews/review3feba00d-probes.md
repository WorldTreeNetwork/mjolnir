# Independent mint export probes: 3feba00d

Local Elixir/OTP, after independent `mix test test/mjolnir/relay` (71 passed). Reviewed source files were byte-identical to the target. No application startup or Rust compilation in the standalone probes. Run each script with `elixir -pa '_build/test/lib/*/ebin' SCRIPT.exs`; generation tests use a disposable temporary directory. The deliberately orphaned writer is killed by the probe.

## Lifecycle, identity, policy and integer bounds

```elixir
alias Mjolnir.Relay.{Quota, QuotaExport}
alias Mjolnir.Relay.QuotaExport.Assembler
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
{:ok,cfg} = Quota.config(env)
dir = Path.join(System.tmp_dir!(), "mint-review-#{System.unique_integer([:positive])}")
File.mkdir!(dir)
{:ok,q} = Quota.start_link(name: :review_quota)
owner = Mjolnir.Base58.encode(<<1::256>>)
{:ok,t} = GenServer.call(q, {:gate, owner, self(), cfg})
GenServer.call(q, {:settle,t,:ok})
start = fn extra ->
  {:ok,e} = QuotaExport.start_link(Keyword.merge([name: nil, period: :manual, quota: q, env: env, state_dir: dir, sink: {:fun, fn _ -> :ok end}],extra))
  Process.unlink(e)
  e
end
# Normal stop orphan
ex = start.([env: %{}])
w = :sys.get_state(ex).writer
GenServer.stop(ex, :normal)
IO.inspect(Process.alive?(w), label: "normal_stop_writer_alive")
Process.exit(w,:kill)
# Whole shutdown deadline excludes snapshot copy
ex = start.([])
:sys.suspend(q)
{us,_} = :timer.tc(fn -> GenServer.stop(ex,:shutdown,8000) end)
:sys.resume(q)
IO.inspect(us/1000,label: "shutdown_suspended_quota_ms")
# Current config marker paired with old buckets
copy = Quota.export_copy(q)
{:ok,lines} = QuotaExport.encode(copy,%{cfg | per_min: 1},1,1,0)
{:ok,nil,acc} = Assembler.push(Assembler.new(),hd(lines))
{:ok,snap,_} = Assembler.push(acc,List.last(lines))
IO.inspect({snap.complete["per_min"],hd(snap.owners)["success_burst"]},label: "current_policy_and_row_burst")
# Duplicate owner rows accepted
{:ok,dups} = QuotaExport.encode(%{copy | rows: copy.rows ++ copy.rows},cfg,1,2,0)
{:ok,nil,acc} = Assembler.push(Assembler.new(),hd(dups))
IO.inspect(Assembler.push(acc,List.last(dups)) |> elem(0),label: "duplicate_owners_result")
# Rollback a generation record whose clock floor is in the future
path=Path.join(dir,"quota-generation")
previous=System.os_time(:millisecond)+100_000
File.write!(path,"#{previous}\n")
File.chmod!(path,0o600)
{:ok,g1}=QuotaExport.next_generation(dir)
File.write!(path,"#{previous}\n")
{:ok,g2}=QuotaExport.next_generation(dir)
IO.inspect({g1,g2,g1==g2},label: "rollback_reuses_generation")
# Corrupt error isn't latched for incarnation
File.write!(path,"corrupt")
ex=start.([])
IO.inspect(QuotaExport.tick(ex),label: "corrupt_tick")
File.write!(path,"#{previous}\n")
IO.inspect(QuotaExport.tick(ex),label: "same_incarnation_after_record_repair")
GenServer.stop(ex,:shutdown)
# Copy heap sizes (valid owner rows)
{:ok,row}=case copy.rows do [{_,r}] -> {:ok,r} end
rows=for n<-1..4096,do: {Mjolnir.Base58.encode(<<n::256>>),row}
large=%{copy | rows: rows}
{:ok,lines}=QuotaExport.encode(large,cfg,1,3,0)
IO.inspect({:erts_debug.flat_size(large)*:erlang.system_info(:wordsize),Enum.sum(Enum.map(lines,&byte_size/1))},label: "flat_copy_bytes_encoded_bytes")
# UInt mismatch at rollover, before encoding row-size limit
huge=Map.put(row,:admitted,0x1_0000_0000_0000_0000)
{:ok,lines}=QuotaExport.encode(%{copy | rows: [{owner,huge}]},cfg,1,4,0)
IO.inspect(Assembler.push(Assembler.new(),hd(lines)) |> elem(0),label: "encoded_u64_overflow_consumer_result")
GenServer.stop(q)
File.rm_rf!(dir)
```

## Assembler sequence limits and malformed input

```elixir
alias Mjolnir.Relay.QuotaExport.Assembler
alias Mjolnir.Relay.QuotaExport
row = Enum.map_join(QuotaExport.row_keys(), ",", fn
 "owner" -> ~s("owner":"#{Mjolnir.Base58.encode(<<1::256>>)}")
 k -> ~s("#{k}":0)
end)
acc = Enum.reduce(0..1023, Assembler.new(),fn i,acc ->
 body = ~s({"format":1,"kind":"mint_quota","units":"mints","process_generation":1,"snapshot_id":1,"batch_index":#{i},"total_batches":1025,"owners":[{#{row}}]})
 line = body <> String.duplicate(" ",32768-byte_size(body))
 {:ok,nil,acc} = Assembler.push(acc,line)
 acc
end)
:erlang.garbage_collect()
IO.inspect(acc.count,label: "accepted_padded_row_batches")
IO.inspect(:binary.referenced_byte_size(hd(hd(acc.owners))["owner"]),label: "owner_backing_binary_bytes")
{:binary,bs}=Process.info(self(),:binary)
IO.inspect(Enum.sum(Enum.map(bs,fn {_,size,_}->size end)),label: "retained_process_binary_bytes")
for input <- [String.duplicate("[",16000)<>String.duplicate("]",16000), ~s({"a":)<>String.duplicate("9",30000)<>"}", <<123,34,255,34,58,48,125>>] do
 {us,result}=:timer.tc(fn -> Assembler.push(Assembler.new(),input) end)
 IO.inspect({byte_size(input),us,elem(result,0)},label: "invalid_predecode")
end
```

## Caller death and manual cancellation

```elixir
alias Mjolnir.Relay.Quota
{:ok,q}=Quota.start_link(name: :review_race_quota)
cfg=%{per_min: 10000,fail_per_min: 10000,fail_burst: 10000,inflight: 10000,inflight_global: 10000,max_owners: 4096}
owner=Mjolnir.Base58.encode(<<1::256>>)
for i<-1..1000 do
 caller=spawn(fn -> receive do :done -> :ok end end)
 {:ok,t}=GenServer.call(q,{:gate,owner,caller,cfg})
 if rem(i,2)==0 do
   Process.exit(caller,:kill)
   GenServer.call(q,{:settle,t,:cancel})
 else
   GenServer.call(q,{:settle,t,:cancel})
   Process.exit(caller,:kill)
 end
 GenServer.call(q,{:settle,t,:ok})
end
[{_,r}]=Quota.export_copy(q).rows
IO.inspect(Map.take(r,[:admitted,:ok,:failed,:cancelled,:inflight]),label: "down_cancel_duplicate_settle_1000")
GenServer.stop(q)
```