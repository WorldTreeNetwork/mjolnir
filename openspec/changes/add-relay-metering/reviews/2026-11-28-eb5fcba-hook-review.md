# Independent partial-feasibility code review

**Exact submission: `eb5fcba450b897ce54e8a46b7d508cb9454bd57f`. Verdict: PARTIAL ACCEPT of external minting and retained-terminal late settlement; SEND-BACK on safe permit rejection and bounded terminal/debt ownership. Full feasibility/integration gate remains open.** Base moq is `4a6f522483168ace392718d68b58a402533c897d`. Accepted contract `c95a5f28`, staged mint/Iroh acceptance, and prior `bbc130e8` review of `4f2ed35` remain in force.

Fresh reader, no agents. Read AGENTS/OpenSpec instructions, bd prime/.4, accepted contract and prior review; inspected exact patch and scratch sources. Concurrent unrelated commits advanced main during review; the reviewed hook artifacts remain byte-identical to eb5fcba. No product, pin, deployment, closure or fold changes. The later separate `1e9b29d9` wt-setup-owned model is outside this exact-hash review and supplies no real WT/moq-relay evidence here.

## Concrete findings

### R1 — mismatch rejection can release another reservation (high)

Patched `rs/moq-net/src/stats.rs:2091–2101`: binding comparison checks account/range/length/flow, but failure calls `hook.release(permit, requested_len)` on the very permit it rejected. A copied old permit is not proof that this reserve acquired any new credit. Replaying one from another account therefore releases the old account's reservation; replaying a settled permit requests a second release. A wrong-length permit can be released for more than its entire issued length.

Fresh external probes against the freshly compiled library reproduced:

- Use one observer in both positions of `run_external`. Its first reserve issues/stores a 40-byte permit; the actual retained terminal settles it. On the second reserve return the stored permit without acquiring anything. Meter rejects the new account/8-byte request but invokes release on the settled permit: `rejected replay requests release=8 against already settled permit remaining=0`.
- Change only the external fixture's mismatching reserve to issue/store length 1 for the request of length 8. `run_external` panics at the observer's `assert!(*left >= len)` in release, exit 101. This is not safe refusal.

The replay probe records the erroneous callback rather than crediting it; a correct ledger can reject the operation, while a naive refund implementation can over-credit. This is an observer/API-contract defect, not a demonstrated remote tenant exploit against a trusted observer. `Permit` is Copy, and the meter has no consumed/claimed-ID state. Even a replay with identical account/range/length/flow passes `binds`; different writers can start at the same offset. Fresh `issue` IDs solve honest issuance collisions, not replay.

Required next proof: reject foreign/reused permits without modifying their existing rows, and make rollback refer to a uniquely owned reservation actually acquired by this call. Test wrong account, direction, range, shorter/longer length, same-tuple reuse and already-completed reuse. Do not replace requested length with permit length and call that fixed: it still refunds a foreign reservation. The observer is trusted to enforce quota, but ownership/idempotence must be explicit and the claimed defensive boundary must work.

### R2 — debt retention still has no demonstrated bounded owner lifetime (gate blocker)

`coding/writer.rs:519–599` correctly transfers stream and Billing into `Terminal`, releases unwritten tails, and prevents the consumed Writer from resetting that stream. `Terminal::poll` drives the actual stream's `poll_acked`, through Billing and Delivery, into settlement. `MeterTail` retains the actual observer Arc. This repairs the prior manual-settlement demonstration. Neither spike calls `Reserve::settle` directly to erase debt.

Ordinary Writer drop samples, releases only unwritten bytes, parks written remainder and resets. The 40-byte ordinary-drop case explicitly asserts settled=0, released=0, debt=40. It has no late observer. Closing drop and Terminal drop also park and discard observation state. Retention is then entirely the observer's responsibility (`Reserve::park` defaults to a no-op); dropping its last Arc drops the fixture's ledger. Keeping a row while a test variable lives is not a process-owner lifetime or memory bound.

`hook_spike.rs:385–423,499–528` retains every row. Repeated reserve then unwritten cancellation grows released rows indefinitely even with fixed cap; zero-byte Delivery records bypass quota. The cap also counts cumulative committed/settled bytes and has no refill. It cannot prove a bounded long-lived rate bucket. The external observer also keeps completed rows. These fixture limitations are not evidence of a production leak, but they leave the specifically requested bound unproved.

Required next isolated proof: bound records and terminal drivers with explicit exhaustion behavior, retain outstanding obligations/cumulatives across last session/observer drop and reconnect, and demonstrate cancellation after partial write, late delivery, and terminal failure without forced refunds. Exercise actual transport-observation ownership with no spare observer Arc except the intended process/account owner. A driver must actually be polled; constructing a Terminal or a future does not schedule it. No production integration is required to establish this proof.

### R3 — failed terminal becomes successful on a later poll (medium)

`coding/writer.rs:547–563`: ACK error parks debt, sets `billing=None`, and returns `Ready(false)`. The next poll takes the no-billing branch and returns `Ready(true)`, documented as delivery of the written prefix. Debt is not falsely settled, but the terminal result can falsely report success. Preserve terminal outcome and add error → repeat-poll coverage. The success branch's repeated-poll exactly-once assertion does not cover this case. This is source-confirmed; no added internal transport fixture was built for it.

## Accepted rate-budget invariant and unresolved-debt policy

The accepted design at 97–118 specifies **rate credit**, not a lifetime byte cap or an outstanding-byte semaphore:

1. Accrue ordinary monotonic refill into residue, capped at configured capacity. A successful reserve deducts its length once, before payload acceptance/handoff.
2. Settlement adds only observed delivery to cumulative bytes; it does not debit residue again. Ingress commit likewise requires successful insertion.
3. A justified release returns only that reservation's never-delivered/unwritten remainder, once, clamped after refill. Drop/FIN is not such proof. Released bytes must never later settle.
4. Per reservation: `reserved = settled + terminally_released + outstanding`; unresolved debt is part of outstanding, not settled delivery. Refill changes rate residue, not that equation or delivery cumulatives.

Thus unresolved bytes can remain spent (no refund) while ordinary time-based refill restores rate credit. Report/retain the outstanding obligation separately. Observer drop/reconnect must not silently erase it or explicitly reset residue to a fresh burst; reaching full capacity through normal refill is permitted. A late ACK then changes outstanding and cumulative delivery, without another credit deduction.

A proposed process-owned row may address lifetime, but `used_capacity = held + debt` permanently deducted until restart is **not accepted by this contract**. Repeated normal cancellations can exhaust that allowance and permanently lock a tenant even after ample refill time. An independently bounded in-flight/observation resource could be a separately reviewed policy; it must not quietly replace the accepted rate bucket. Nor may debt be falsely billed as observed delivery to retire it. No zero-overshoot claim follows from permanent stop, forged settlement or the standalone WT model. Zero overshoot requires every accepted payload range to have a prior unique reservation, with no refund/settle overlap. Bounded conservative aggregation and any loss of future observation need explicit semantics and proof; this review does not approve a policy amendment.

## Preserved repairs and remaining gates

External `rs/hook-ext` compiles and uses public `Permit::issue(account,range,len,flow)`. Fields and arbitrary-ID construction remain private; IDs are process-counter minted (no counter-wrap exhaustion handling). The external happy path settles 40 exactly once via a retained mock transport, not a ledger injection. The supplied account-shift case rejects payload and rolls back its newly minted row; it does not prove foreign-row safety (R1). The external fixture keeps its original session/observer alive; the in-crate terminal path drops its temporary session but retains the test's owner Arc. Neither proves last-observer-drop persistence.

`completed_debt=0` now measures the known-N books separately from ordinary-drop debt; the known-N equation plus zero debt excludes unexplained held bytes there. Those books still represent publisher 32, an exhausted reader, a 16-byte reader and two independent 16-byte writers, not one real relay group fanned to two sessions. Keep that scope.

Source inspection retains the previous fixes: Lite/IETF frame helpers and fetch writers propagate reserve refusal before payload; direct/scatter `poll_write_buf` and buffered writes reserve via frame ranges and release unwritten tails on error; frame chunks commit only after write_chunk; whole-frame group callbacks occur outside model guards with rollback; datagram insertion and local take reserve before acceptance, with refused local cursor unchanged; delegated Lite send/IETF emit commit on successful handoff and release on failure. No new regression to these repaired paths was found. FetchPayloadWrite is a `kio::machine`: its pre-wait reserve is not evidence of repeated reservation on every resumed poll. These are source conclusions, not executed complete relay/fetch/datagram state machines.

The prior full-gate matrix still applies: buffered partial cancellation and scatter/Pending behavior, true canonicalization/revalidation failure, large-frame chunk behavior (egress still reserves whole frames), datagram-only pull admission, raced/coalesced/resumed pulls, actual weak session abort, delegated datagram success/oversize/queue failure, real fetch and real relay fanout. Selective ModelHold instrumentation is not all-lock coverage.

WT remains a setup-owned verified-grant context through actual `connection::start` → `request.ok` → `supervise`/joined driver, not a web-decider counter. After budget semantics are resolved, prove pending cancel before SETUP OK, handshake/setup error and timeout, drain/run close, separate once-only session release, retained byte ownership and mixed Iroh use. The actual upstream connection source carries those ownership boundaries; neither this patch nor the new standalone model implements/proves them. Dependency carry remains a parent decision after isolated proof, with production integration a later gate.

## Reproduction

All 18 scratch postimages match patch hashes, reverse-apply check passes, scratch HEAD is the exact moq base. Both commands freshly completed offline with one job and the existing `native/mjolnir_relay/target`, without changing incremental settings:

```text
cargo run --offline -p hook-ext
hook-ext settled=40 settle_calls=1 mismatch_released=8
cargo run --offline --bin hook_stream -p moq-net --features hook-spike
hook-spike pin=4a6f52248 matrix=asserted completed_debt=0
unresolved_drop_debt stays debt; it is not settled known-N
```

Cargo reused dependencies and compiled local kio/moq crates (about 32s), then hook_stream (under 1s). Free disk went from 2.7 to about 1.9 GiB. No heavy dependency rebuild, second target or cache cleanup. Existing binaries were also reproduced before the fresh build. External adversarial probes linked the fresh rlib using its Rust 1.98.1 toolchain; an initial default-compiler mismatch was corrected without rebuilding dependencies. Warnings were unused helpers/missing docs. No full Cargo test suite or real network/WT run is claimed.

Only this fresh review and an additive comment on open `mjolnir-rurh.4` are authored. No full-meter acceptance, closure or fold.
