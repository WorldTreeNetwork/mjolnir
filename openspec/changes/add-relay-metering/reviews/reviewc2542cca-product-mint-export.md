# Product re-review: mint export at c2542cca

Disposition: **SEND-BACK — mint stage only.** Exact source: `c2542cca3add895f97536b85d288d06c99d6dbd9`. Fresh independent review of M1–M3 from `687b83e8` / review `64c94530`, plus regressions introduced by these repairs. No source fixes, enablement, deployment, delegates, fold, or issue closure. Accepted nonce, policy projection, assembler, and relay-export boundaries remain accepted. Full product audit remains downstream of mint-stage acceptance.

## Findings

### M1a — P1: capped attempt state does not bound Quota's mailbox

`quota_export.ex:157,405–406,434–437` sends registration, opening and settlement casts without acknowledgement or credit. `quota.ex:567–596` caps only the already-processed open map at 64. A suspended Quota cannot execute that cap. Every slot-busy tick still sends an open and a failed settlement. The new path therefore transfers an unbounded retained queue into the process that owns mint decisions.

Independent probe: hold the build slot, suspend Quota, and issue ordinary synchronous `QuotaExport.tick/1` calls. At 100, 500 and 1000 calls, Quota held 200, 1000 and 2000 messages. On resumption these correctly became 1000 failures with no open attempts; eventual correct counting does not repair the memory bound. Periodic ticks produce the same unbounded growth at a slower rate. Exporter restarts also enqueue registration casts and do not erase the backlog. Existing “blocked quota … bounded mailbox” coverage inspects the **exporter** mailbox, not Quota's.

Bound the entire accounting transport, including registration and death handling, across stalled Quota and repeated exporter restarts. Do not replace this queue with an unbounded attempt/registration registry. The current monitor map is cleaned on exporter DOWN when registration is intact; there is no justification for alleging a leak in an ordinary serial restart after Quota drains. Tracked on .4.14 and .4.10.

### M1b — P1: Quota-only restart loses the surviving exporter's monitor

Registration happens only in `QuotaExport.init/1`. The application uses `:one_for_one` (`application.ex:123–124,144`), so Quota can restart while its exporter survives. New open casts are accepted by `quota.ex:572` even though the new Quota has no registration for that exporter. Its death then produces no export-accounting DOWN and does not settle its open attempts.

Independent probe with a named Quota: start an exporter, restart only Quota, start an attempt whose sink blocks, then kill the exporter. Before and after death the new quota state has one open attempt, zero failures and **zero exporter monitors**. That failed attempt remains uncounted until possible cap eviction. This is a supported supervised lifecycle, not forged protocol input. Registration must be re-established for the new quota incarnation before accepting attempts, without duplicate monitors or an unbounded retry queue. Tracked on .4.14.

### M3 — P1: supervised slot restart loses residual ownership

The single writer repair works across exporter-only restarts, but `Slot` is itself a permanent child under the application's one-for-one supervisor. Its writer is linked (`quota_export_slot.ex:237`), while file-IO workers are unlinked (`:179`). Restart initializes empty ownership state (`:132`). A slot death therefore kills the writer while leaving its actual IO-server request queued, and abandons any surviving file-IO worker. The replacement slot accepts new work in both classes.

Independent probe using the same permanent/one-for-one supervision: block an Erlang IO device, send one line, kill/restart Slot, repeat. All former writer PIDs die; the device retains 1, 2, 3, then 4 exporter-origin requests. A separate blocked-operation probe leaves three old file-IO workers alive after three slot restarts. That probe demonstrates lost ownership with a receive; it does not newly measure dirty scheduler occupancy. With the already-established raw FIFO/fsync mechanism, those orphaned workers can each retain a blocked syscall. Restart-intensity limits do not create a lifetime bound: spaced restarts can continue indefinitely, and rapid escalation still does not cancel the IO-server requests.

The carry's statement that this is “the slot's lifetime” describes the gap but does not satisfy the bounded export contract. This application actually supports slot restart without restarting the node or IO server. Preserve ownership or fail closed through that lifecycle; do not kill blocked file-IO workers to simulate release. Tracked on .4.11 and .4.10.

### Regression — P1: synchronous Slot.write escapes the absolute shutdown deadline

`finish_sync/2` calls `pump/1` before checking its outer deadline (`quota_export.ex:990–1005`). Pump sets a fresh snapshot deadline (`:934`); `send_line/1` now performs a synchronous `Slot.write/4` call using that deadline and the 2000 ms write timeout (`:949–955`). Neither receives the shutdown deadline. The receive timeout afterwards cannot undo time already spent in this call. The same issue affects subsequent lines dispatched through `line_done/3`.

Independent probe: use the existing directory-sync seam to consume 1500 ms of a final build, suspend the slot immediately before returning from that seam, and stop the exporter with the production 2000 ms final and write timeouts. Stop took **3505 ms**. No writer syscall or quota stall was needed. This is a deterministic missing-deadline propagation defect, not scheduler jitter. Pass the remaining outer budget through every synchronous output handoff and stop dispatching when it expires. Tracked on .4.10.

## Accepted repairs and scope

- **M1 ordinary exporter lifecycle:** failure totals now belong to Quota and complete markers no longer reset on exporter-only restart. The independent suite reran the mixed 20-restart, pending-death (three attempts), stale-settlement, sent/off/failed, timeout and drop cases. Open-only settlement prevents repeated settlements; failure markers are still snapshots at copy time. The defects above concern transport bounds and a missing supported incarnation transition.
- **Counter boundary:** an independently injected failure total of `2^64−1` encodes; `2^64` refuses with `:counter_overflow`. The count does not wrap or saturate. Export-copy currently returns that oversized scalar and encode refuses it; no output is emitted and no mint row or gate outcome depends on it. Snapshot-id/generation exhaustion policies remain unchanged.
- **M2 accepted:** raw `read_capped/2` requests at most 4096 bytes per read and at most cap+1 overall. It checks excess before flattening/parsing: env cap 65536, generation cap 32. Chunk accumulation and the final copy are bounded by these constants, including growing files/FIFOs. The rerun covers exact-cap input, a 24 MiB env through Slot IO, the measured binary/memory bounds, an endless FIFO stream and a 1 MiB generation record. Oversized env is counted as failed, not off; generation overflow refuses allocation. Existing missing/unreadable-env off semantics are retained. Results go directly to the requester; Slot retains operation identifiers rather than result buffers. This accepts per-operation allocation bounds, not the separate slot-restart lifetime bug.
- **M3 exporter-only lifecycle accepted:** the 100-restart controlled-device test passes with one actual outstanding request and recovery through the same writer. Matching request references protect release; IO-server death and a raising function sink release their own operation. Reply-to-exporter and release-to-slot can race across senders, conservatively refusing an attempt; that does not permit a second held request. The supported slot lifecycle and shutdown regression remain blockers.
- **Prior boundaries retained:** no new identity, policy, assembler, relay-export, crypto-integrity, or shared-Logger scope. Raw IO remains outside Quota and the global file server. Existing FIFO tests confirm unrelated node file IO progresses and exporter-only restart does not kill the blocked IO worker.

## Validation and historical uncertainty

Independent local runs at the exact source head:

- `TMPDIR=/tmp/mjrc254 mix test test/mjolnir/relay`: **104 passed**, 10.4 s.
- `TMPDIR=/tmp/mjrc254 mix test`: **2072 passed, 82 excluded**, 66.0 s.
- Independent lifecycle/counter/deadline probes: [script and output](reviewc2542cca-probes.md).
- No Rust or Framework build, no production access. Existing compiler warnings remain.

The carry records one historical worst-case build failure with a 10 s deadline before build-kill logging was enabled. Its cause remains **unidentified**. The separate 1 s timeout and subsequent passing repetitions do not establish its root cause. This review observed no recurrence. Logging improves future diagnosis; it is not proof that a worst-case build always fits the backstop. A claimed guaranteed fit still has a meaningful unresolved evidence gap; retain that uncertainty under .4.12 rather than silently attributing it to timing or heap pressure.

Keep .4 and .4.9–.4.14 open. M2 and the retained prior boundaries are accepted at review level only. M1, M3 and the shutdown regression prevent mint-stage acceptance; do not advance to enablement or the downstream full product gate audit. Review changes are documentation and bead comments only.
