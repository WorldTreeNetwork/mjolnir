# Mint export lifecycle plan (review c9b2e0b4 of c2542cca)

Status: **accepted at 398ff288 (review 5c58faea), implemented; see "Implementation and evidence" at the end.** It answers the four blockers of c9b2e0b4:
- M1a: the accounting casts are unbounded
- M1b: a Quota-only restart loses the exporter's registration
- M3: a Slot restart loses ownership of the writer and IO workers
- the shutdown deadline escapes through the synchronous `Slot.write`

M2 (capped reads), nonce/format 2, the compact copy, the assembler, and the relay are unchanged.

## Why the repairs kept leaking

Each repair moved ownership of outstanding work into some process's state: the exporter, then Slot, then registration messages to Quota. That owner's own restart then lost it. Every new owner was one more lifetime to cover.

This plan stops keeping ownership in process state. Two rules:

1. **Outstanding work is owned by a node-level registered name, held by the process that has the work outstanding.** The process registers the name before it sends its request or makes its syscall, and keeps it until it exits. Our code never kills it, so its exit means the request was answered or the syscall returned. A name that is taken means "something is still outstanding": the new attempt fails closed and is counted. There is no state to lose, because the name dies only with the real holder. The rule does not assume that a killed process's syscall was cancelled; it never kills one.
2. **Accounting needs no messages.** Quota publishes, once per incarnation, a counter block and its nonce. The exporter updates those counters directly. Quota's mailbox gets nothing from accounting, there is no registration to lose, and a stale counter block is simply the old incarnation's.

The result is fewer processes, not more:
- **`QuotaExport.Slot` is deleted:** no slot, no persistent writer, no registration, no settlement casts.
- **The exporter makes no synchronous call at all.** Every wait is a `receive` bounded by the remaining deadline.

## Processes and ownership

```
Mjolnir.Supervisor (one_for_one, unchanged)
├── Mjolnir.Relay.Quota          mint decisions; per incarnation: nonce + export counters
│        publishes {nonce, counters} under persistent_term {Quota, :export, name}
└── Mjolnir.Relay.QuotaExport    ticks, attempt state machine, pending/transmitting queue
         spawns, unlinked, never links to any of them:

   build worker  ── holds name :mjolnir_quota_export_build   (≤ 1 node-wide)
       │  GenServer request to Quota (export_copy), waits for the reply or Quota's death
       │  encode (heap backstop 8 MiB; may be killed only by that backstop)
       └─ spawns, unlinked:
          io worker   ── holds name :mjolnir_quota_export_io  (≤ 1 node-wide)
                         raw capped reads/writes/fsync (M2), never killed

   out worker (one per line) ── holds name :mjolnir_quota_export_out (≤ 1 node-wide)
                         one IO.binwrite request to the group leader, never killed
```

- **Name holders.** Each name is held only by its worker, never by the exporter or by Quota. In tests the three names come from an option (a unique namespace per test), so `async` tests do not collide. Production uses the fixed atoms above.
- **One exporter per Quota incarnation.** Production enforces this by structure: one registered `Mjolnir.Relay.Quota` and one registered `Mjolnir.Relay.QuotaExport` per node. Tests keep exporters on one quota sequential, which they already do.

## Accounting (replaces register/open/settle casts)

**Counters.** `Quota.init` creates `:atomics.new(2, signed: false)`: `opened` and `succeeded`, where succeeded means sent or off. It publishes `{nonce, ref}` before it handles any message. A Quota restart publishes a new pair, so there is a new nonce and counting starts from zero.

**Exporter, on each attempt:**
1. Read the published pair. Absent or `:failed` nonce: fail the attempt locally (no counters).
2. `opened += 1`.
3. Remember the attempt as open locally, under that nonce.
4. Settle it exactly once:
   - **sent or off:** `succeeded += 1`
   - **failed:** nothing; it simply stays not-succeeded

The local state machine is the only writer for its attempts. An attempt of a dead exporter is never touched again.

**Exported value.** At launch, the exporter computes `export_failures = opened − succeeded − open_local(nonce)` and passes it into the build, which writes it into that attempt's marker. The build checks that the copy's nonce equals the launch nonce; otherwise the attempt fails as stale.

| Event | opened | succeeded | open_local | export_failures |
|---|---|---|---|---|
| attempt requested | +1 | | +1 | unchanged |
| sent / off | | +1 | −1 | unchanged |
| failed (busy, timeout, drop, error) | | | −1 | +1 |
| exporter dies with k open | | | k → 0 (new exporter) | +k, once |
| Quota restarts | new block | new block | old-nonce attempts are stale | new incarnation: 0 |

The value never decreases within a nonce. Each attempt counts at most once, because `opened` is incremented once and `succeeded` at most once. A stale settlement after a Quota restart lands in the old block, which nobody reads.

**Overflow.** At `opened = 2^64 − 1` the exporter refuses new attempts (fail closed); `failures ≤ opened`. That is unreachable at one attempt a minute, but defined.

## Bounded admission (no outstanding message without a holder)

**Messages to Quota:**
- Export sends at most one `export_copy` request node-wide, issued only by the holder of the build name.
- The build worker waits for the reply or Quota's `DOWN`, with no timeout, so it never leaves a request queued behind it.
- While Quota is stalled the build name stays held, so every attempt fails closed and is counted.
- Export-origin messages in Quota's mailbox: ≤ 1, across any number of exporter restarts.

**Requests to the IO server:** at most one, from the holder of the out name. It exits only after its reply, or when the IO server dies (`IO.binwrite` returns an error). A function sink that raises ends its own write with an error.

**Dirty IO threads:** at most one used by export, held by the io name holder, for every raw read, write, and fsync.

**Exporter mailbox:**
- one periodic timer
- ≤ 1 result per build or out worker, of which there is ≤ 1 each node-wide
- ≤ 1 stale result from an abandoned build and ≤ 1 from an out worker
- `tick/1` stays a call, and it does no IO

## The one absolute deadline

There are no synchronous calls left in the exporter. Starting a worker is `spawn_opt` (unlinked, monitored). The workers check their names themselves (`Process.register` fails when the name is taken) and answer `busy` at once.

**Ordinary attempt:** one deadline from the tick covers the build result and every line of that snapshot. The snapshot's lines start no later than that deadline. A line already handed over may finish later, still owned by its out worker.

**`terminate/2`:**
1. `until = now + 2000`, computed once.
2. Abandon the build: forget it, never kill it, settle the attempt as failed.
3. Drain the current and pending snapshots, dispatching a line only if `remaining(until) > 0`. Each line waits at most `remaining(until)`.
4. Run the final build only if time remains, waiting at most `remaining(until)`.
5. Settle what is left as failed: a local counter update, no messages.

So the stop returns within the deadline plus scheduler latency.

`stop_writer` and its literal 100 ms fallback are deleted. There is no writer to stop.

## Lifecycle matrix

| Event | What is outstanding | Who owns it after | New export work | Counting | Mint |
|---|---|---|---|---|---|
| Exporter restart (stop, kill, backstop) | its build, io, and out workers keep running | the same workers, via their names | fails closed (busy) until each name frees | its open attempts become failures once (arithmetic) | unaffected |
| Quota-only restart | a build waiting on the old Quota gets `DOWN` and exits; io/out workers keep running | names | resumes with the new nonce and new counters | attempts under the old nonce are stale and land in the old block | the new Quota decides as before |
| Both restart | as above | names | as above | as above | unaffected |
| Former "Slot restart" | n/a: there is no slot. Names belong to the workers, which no supervisor links. | | | | |
| Quota mailbox stalled (suspended or slow) | ≤ 1 export request, held by the build name | build worker | every attempt fails busy, counted locally and in the counters | no messages queued | mint callers wait on Quota as they always did; export adds ≤ 1 message |
| Unkillable raw IO (hung fsync, FIFO) | ≤ 1 syscall, ≤ 1 dirty thread | io worker, never killed | generation IO is refused until it returns; config reads too | counted | unaffected (mint's own `relay.env` read is out of scope, unchanged) |
| IO server not answering | ≤ 1 request | out worker, never killed | lines are refused until the reply or the server's death | snapshot failed, counted | unaffected |
| Shutdown (2 s) | whatever is outstanding stays with its name holder | names | none | unsent → failed, settled locally | unaffected |
| Node or VM exit | everything ends with the VM | | | | |

**Fail closed.** If an outstanding operation never completes, its name is never freed, and export of that class stays disabled until the operation returns (or the node restarts). Mint continues. There is no automatic "release": nothing claims a killed process cancelled anything.

## Retained limitations (stated, not fixed)

- **No cross-node or cross-VM claim.** The names are node-local.
- **One exporter per Quota incarnation.** Production structure enforces it; no lock enforces it.
- **Build backstop phase is explicit.** Spawn the build worker with no killing heap cap. It claims its registered name before submitting the Quota request and retains that name while the request is outstanding. Enable the 8 MiB killing heap backstop only after the actual Quota reply has arrived (or the monitored Quota has died, ending that request); never infer safety from expected heap growth. Timeout does not kill the pending worker. Encoding may then hit the backstop without abandoning a Quota request. Its raw IO child is separately unlinked, uncapped, and keeps its own name until its call and descriptor cleanup return.
- **Shared stdout.** Logger and others are not bounded by this (the narrowed claim stands). The out worker bounds only export-origin requests.
- **The mint's own per-request `relay.env` read** is unchanged and still unbounded against a filesystem stall.
- **The historical worst-case build failure** (10 s deadline, before build-kill logging) is unexplained and stays open under `.4.12`. No guaranteed fit is claimed.
- **`persistent_term` update cost.** Publishing a new counter block makes the VM scan processes for the old literal once per Quota restart: an infrequent restart-time cost dependent on VM population and retained references. Supervisor intensity bounds rapid bursts, not the lifetime number of restarts. One stable publication key and bounded live references prevent an unbounded per-incarnation registry; reclamation is not instantaneous.

## Minimal code changes

1. **`quota.ex`:**
   - `init` creates the counter block and publishes `{nonce, ref}`
   - delete `export` state, register/open/settle casts, and the exporter `DOWN` clause
   - `export_copy` no longer returns `export_failures`
2. **`quota_export_slot.ex`:** delete. Remove it from `application.ex`.
3. **`quota_export.ex`:**
   - a `Locks` helper (three names; an option for tests)
   - workers via `spawn_opt` with `Process.register` first
   - build worker: monitor-based request to Quota with no timeout; spawns the io worker for the config read and generation IO
   - out worker per line
   - the counters and `export_failures` at launch
   - abandon means forget, never kill
   - `terminate` passes one `until` to every dispatch and wait
   - delete `stop_writer`, `Slot.*`, and the register/open/settle casts
4. **Tests:**
   - Replace the Slot-specific tests with name-holder tests.
   - Add the reviewer's four probes as regression tests:
     - a suspended Quota: its mailbox stays ≤ 1 over 1000 ticks
     - a Quota-only restart with a surviving exporter that then dies: its attempt is counted once
     - repeated restarts of the former slot role: a blocked device stays at ≤ 1 request, and blocked io workers stay at 1
     - a 1500 ms final build: stop ≤ 2000 ms plus a scheduler margin
   - All existing behavioral tests stay.

## Implementation and evidence

Implemented as planned, including review 74997e55's precision rules and the 5c58faea amendment. The full test suite (`mix test`) is green.

**Workers.** `Mjolnir.Relay.QuotaExport.Slot` is deleted, and removed from `application.ex`.
- The three workers (build, io, out) are `spawn_monitor`'d by the exporter, unlinked.
- Each claims its fixed name with `Process.register/2` before it acts. `claim/1` returns `:busy` without acting when the name is taken.
- The names are an option, so `async` tests use their own namespace.

**The build worker:**
- calls one resolved Quota pid with `:infinity`
- turns on its killing 8 MiB heap backstop only after the reply (`cap_heap/1`)
- fails the attempt as `:stale_incarnation` if the copy's nonce differs from the one captured at launch

**The io and out workers** have no killing cap and are never killed or messaged by the exporter.
- **Output target.** The default `:standard_io` sink is resolved once, at exporter start, to the exporter's group leader.
- **Before writing.** An out worker checks the deadline before writing.

**Accounting:**
- `Quota.init` publishes `{nonce, :atomics.new(2, signed: false)}` under `Quota.export_key/1` (`{Quota, :export, name}`); a failed nonce publishes `:failed`.
- The exporter alone writes O (cell 1) and S (cell 2) of the block it captured per attempt.
- O is checked against the u64 maximum before it is incremented (`:attempts_exhausted`).
- `F = O − S − L` is computed in the exporter's callback and passed to the build.
- Only a locally open attempt can succeed, and only once.
- Quota has no export state, casts, monitors, or `DOWN` clause for export, and `export_copy` no longer carries failures.

**Deadlines:**
- A snapshot keeps its attempt's deadline through queue residence; `pump` never resets it.
- `terminate/2` computes `until` once and passes it to every dispatch and wait (`finish_sync/2`, `pump/2`, `build_now/2`).
- The exporter makes no synchronous call.

**Tests** (`test/mjolnir/relay/quota_export_test.exs`). The four c2542cca probes:
1. **Suspended Quota, 500+ ticks, 50 exporter restarts:**
   - Quota's mailbox never exceeds 1, and its only message is the one `export_copy` request.
   - The build holder is the same pid throughout.
   - After resume, the name frees, and the next marker's `export_failures` equals O.
2. **Quota-only restart** (a named Quota, the exporter surviving):
   - The new nonce comes with a new block with O = 0.
   - The old attempt's late success lands in the old block only.
   - The exporter's death changes nothing in the new block.
   - The next snapshot is new-nonce, id 1, failures 0.
3. **The production supervision shape** (Quota and exporter siblings, one_for_one, the exporter's group leader a blocking IO server):
   - 30 kills of the exporter or Quota while a raw FIFO read is stuck: the same single io holder throughout, and no growth in export processes.
   - After recovery, 30 exporter kills with output blocked at the real group leader: the IO server's queue stays ≤ 1, with the same out holder.
4. **The 3505 ms shutdown repro** (final-build IO 1500 ms, sink 1000 ms per line, production 2000 ms final and write timeouts): the stop returns within 2000 + 250 ms.

**Further tests:**
- **Late results never succeed:**
  - a line that times out and then lands
  - a build that times out on a suspended Quota and then completes
- **Exhaustion:** O at the u64 maximum refuses the attempt and touches no cell.
- **Restarts:** the 100-restart blocked group-leader test, run with the real `:standard_io` path, counts exactly 201 failures.
- **Killed exporter:** an exporter killed with 3 open attempts makes F = 3 by arithmetic, and the next marker carries it.

**Runs:**
- `TMPDIR=/tmp/mjt mix test test/mjolnir/relay`: 109 passed, four consecutive runs before the process-count fix below, and two after it.
- `TMPDIR=/tmp/mjt mix test`:
  - first full run: **2076 of 2077**. The failure was mine: the stall test compared VM-wide `Process.list()` counts, which other async modules change (+40). Every such assertion now counts only processes with a `QuotaExport` frame on their stack, after transient workers exit; the blocked holder is checked to be counted.
  - second full run: **2077 passed**.
- Both full-run logs are kept in the session scratchpad.

## D1 repair (review dd688585 of 1e0e3118)

**Finding.** An expired build started new raw IO (generation) after a late Quota reply, after its exporter had stopped.

**Rule.** An expired or orphaned attempt starts no new phase. An operation already submitted still completes and cleans up; nothing is killed.

**The check.** `dispatch_allowed/1` passes only when the attempt's deadline has not passed and its exporter is still alive. The parent's fix f44f3df9 applies it:
- in the build: before the Quota request, after the reply, and before encoding
- in the io worker: before spawning it, and inside it both before claiming its name and before acting

`finish_sync/2` also clamps the transmitting snapshot's deadline to the shutdown bound before any further line is dispatched.

**This commit:**
- **Latch kept.** An expiry after generation still reports the allocated latch. Before, it was dropped; that was harmless, but it was not the latch that had been allocated.
- **Output worker.** It now follows the same expired-or-orphaned rule as the io worker (it checked only the deadline, and only after claiming its name).
- **Testable worker bodies.** Both are now `io_worker/3` and `out_worker/4`.

**Tests:**
- **Late Quota reply.** Two variants: the default 2 s shutdown, and a 100 ms tick followed by a stop.
  - The test traces calls to `next_generation/2`, `encode/3`, and `io_worker/3` in the exporter and everything it spawns. A control test shows the tracing sees all three in an ordinary attempt.
  - The stop returns within bound + 250 ms.
  - The pending build stays alive, uncapped (`max_heap_size` 0), and unlinked until Quota resumes.
  - Then it ends with no traced call, no io or out holder, no output, and an empty state directory.
  - Against the pre-fix source 1e0e3118, both variants fail with `quota-generation` created: the reviewer's D1.
- **Delayed worker start.** Both worker bodies are run with an expired deadline and with a dead exporter: no operation runs and no name is claimed. Live and in time, they claim the name first, then act.
- **Multi-line shutdown.** A 4096-owner snapshot (about 35 lines, sink at 100 ms per line) in flight, then a stop with a 500 ms bound: the stop returns within 750 ms, at most the one handed-over line completes afterwards, and the snapshot is never finished.

**Runs:**
- `TMPDIR=/tmp/mjt mix test test/mjolnir/relay`: 114 passed, three consecutive runs.
- `TMPDIR=/tmp/mjt mix test`: 2082 passed.
- The reviewer's unrelated `PublishedPortsTest` flake is tracked separately as mjolnir-6d1y; it did not recur here.
