# Independent partial-feasibility code review

**Verdict: SEND-BACK for two concrete boundary defects; accept the demonstrated subset of repairs as PARTIAL evidence.** Exact submission: `4f2ed35eb990c8a936939faeb6db2ac8d26fccc0`, against moq `4a6f522483168ace392718d68b58a402533c897d`. This does not accept the full feasibility/integration gate or full metering. Accepted architecture `c95a5f28` and partial mint/Iroh `3cf09e91` remain accepted. `mjolnir-rurh.4` stays open.

Read AGENTS, OpenSpec instructions, bd context/.4 history, accepted metering design/review, prior hook review `71422953` of `9b74cd91`, exact patch, scratch postimages, actual stream callers and WT setup/decider. No agents, product/pin/vendor edits, remote builds, load, deployment or production fork. Only this review and a .4 comment are authored; other work is preserved.

## Minimal send-back

### R1 — pending drop still has no reachable terminal observer

`coding/writer.rs:480–486,514–532` samples once, calls `Delivery::park`, then destroys Billing, acknowledgement offsets and the stream handle. `stats.rs:2279–2287` drains the held-frame records and supplies only a permit to `Reserve::park`; the default implementation does nothing. The hook receives no transport observation handle, range progress or terminal driver. Its ledger can preserve a debt number, but cannot discover later delivery/reset of that writer from this API.

`hook_spike.rs:deliberate_pending` uses `Pipe::hold`, whose `poll_acked` **always** returns Pending, then explicitly calls `Reserve::settle` on a permit recovered from the fixture ledger. This is an accounting injection, not terminal progress. The session created immediately before dropping the writer is also a different observer account from the temporary session used by `meter(&owner)` to bill that writer. Dropping it proves no actual session/stream ownership transition. `writer_identity` likewise manually settles the first writer's 12-byte debt.

No false refund occurs in these cases, which is a useful repair. But the accepted terminal-lifetime requirement is still unmet: retained ownership must be able to observe delivery or confirmed reset of the same range. Merely labelling the old stranded hold as debt does not resolve it. The fixture caps cumulative used bytes rather than implementing a refilling bucket, so it also cannot demonstrate bounded pending-record growth/recovery in a long-lived refilling owner. Completed rows are never pruned, and zero-byte reserves bypass the hook while still adding Delivery frame records; no general record bound is established.

Minimal repair: retain a bounded terminal observation owner with the transport/range state, and drive Pending → Delivered or confirmed reset **after** the writer/session owner is dropped. Assert the reservation equation and exactly-once outcome without directly injecting ledger settlement. Define explicit exhaustion behavior. Do not refund on FIN/drop. Also cover cancellation before any write: current drop parks even known-unwritten reservations, whereas direct/buffered transport errors correctly release their unwritten tail.

### R2 — a downstream observer cannot mint the proposed permit

`stats.rs:1485–1498` exports `Permit`, but its `tracked` field and both constructors are crate-private. The public `Reserve::reserve` requires `Option<Permit>`. An external quota implementation cannot construct its first successful tracked reservation in safe Rust. The in-crate Ledger hides this integration defect.

Fresh metadata-only compiler probe against the cached patched moq-net rlib:

```rust
pub fn mint() -> moq_net::stats::Permit {
    moq_net::stats::Permit::tracked(1)
}
```

Result: **E0624, associated function `tracked` is private**. Struct construction cannot substitute because `tracked` is private. Provide an intentional external minting API while keeping hook/account ownership explicit, then compile a tiny observer in a separate crate. No product fork is needed to prove this.

## Exact evidence and remaining matrix

| Boundary | Accepted evidence | Remaining before integration |
|---|---|---|
| Stream refusal | Lite `buffer_frame_info` and IETF `buffer_object` return Cancel; every inspected actual call propagates it before payload writes. FetchGroupWrite and FetchPayloadWrite now check frame refusal too. Helper fixture records zero bytes on denial. | Fixture drops writers without flushing; it does not execute complete serve/fetch state machines or a real relay. Drive these paths with Pending/partial transport behavior. Whole-frame egress reservation still rejects a frame above capacity even when ingress accepted admissible chunks; do not claim the chunk-granular contract for egress. |
| Permit identity | Hook allocates distinct IDs; matching Meter routes operations back to that hook. Same-offset writer fixture leaves the first writer's debt untouched while the second settles 40; repeated full settlement is rejected. Explicit ingress/egress datagram flows exist. | External minting R2. Row account/range are stored but never validated; no adversarial foreign-hook/wrong-direction permit test. The ID is only hook-local, not a globally authenticated capability. |
| Ingress and locks | Whole-frame reserve/release now occur outside track/group guards. Frame chunk reserve precedes write_chunk; commit follows success; failure releases. Datagram producer does the same around insertion. | `ModelHold` is selective instrumentation, not instrumentation of every model mutex. `fail_next_chunk` returns before actual write_chunk; it proves a synthetic post-reserve refund, not canonicalization conflict or concurrent revalidation. Weak abort is only a recorded account in the fixture, not an executed crossing-session close. |
| Writer terminal accounting | Direct and buffered errors release known-unwritten tails. with_version/Closing preserve billing. Pending/drop does not create free credit. | R1: no actual late observer, bound/recovery proof, or post-drop transport settlement. Buffered partial error/cancellation variants need assertions. |
| Known N and fanout | Actual producer writes commit 16 + 16. Independent mock writers settle 16 each; denied reader settles zero. Ledger equations hold and non-debt held bytes are zero. | `known_n_debt()` literally returns 0; printed debt=0 is not a measured sum. `assert_settled_books` explicitly excludes debt. This is neither a single completed N transfer nor a real group fanned out through two relay sessions. Assert zero total held/debt in the completed case directly. |
| Pulls | Real model subscribes invoke fallible admission before returning Subscriber; fixture has two operations/one slot, last-drop release, fetch-drop rollback and refused fetch before group exposure. Fetch guard follows returned meters. | Slot aggregation is the fixture Ledger mutex policy; session_pull edge notifications use separate atomics/callbacks and are not a serialized admission primitive. Race/coalesced/failed/resumed/mixed demand proofs remain. Datagram Consumer has no pull guard/admission at all, so datagram-only subscription remains a real unmetered pull path. |
| Datagrams | Producer commits ingress 8. Local reader takes/commits egress 8. Denied reader returns Cancel twice without cursor advance. Delegated take does not charge locally. | No delegated wire take was executed. Lite send and IETF emit have reserve/commit-or-release wiring but still require success/oversize/queue-failure/streaming path tests and subscription admission. Actual caller attachment is unproved. |
| Batched ingress | write_frames is cfg(any(test, feature="fuzz")); excluded from ordinary relay builds. | This exclusion does not excuse real batched/streaming egress, which uses the inspected helpers and still needs execution coverage. |
| WT/relay attachment | No new proof; explicitly absent. | Verified owner context before SETUP OK; pending cancellation/error/timeout, live close/drain, weak overrun abort, registry-free observer propagation and real two-reader fanout. |

The missing datagram pull guard was already identified in the prior review and is not repaired by the new track subscribe/fetch guards. Keep it explicit in the remaining integration gate rather than interpreting the pull fixture as coverage of all demand.

## WT source-constraint decision for the parent

**Recommend the accepted setup-owned admission context, not a decider counter.** Product `native/mjolnir_relay/src/lib.rs:160–198` checks a grant and hands out `moq_auth::lease::Consumer::fixed(grant)`; it owns neither request.ok nor the session. At exact upstream `rs/moq-relay/src/connection.rs:105–189`, admission is awaited, its context is destructured, stats/origins attach, lease preparing/quic-limit setup can fail, request.ok races drain, and only success transfers into supervise plus driver. `supervise` at 412 onward waits for close/end-report. Those are the required pending-to-live ownership boundaries.

Carry a guard/observer from verified admission through setup into supervision, with Drop rollback on every pre-success exit and once-only live release while terminal byte ownership survives. An existing decider integration is acceptable only if it proves this actual lifetime end to end; incrementing there or borrowing the Iroh shape without a WT ownership carrier cannot do so. This is a source constraint and recommendation, not authorization to create a production fork. Parent retains the dependency-carry decision.

## Reproduction and scope

All **15** scratch files match patch postimage hashes; reverse-apply check succeeds; scratch HEAD is the exact base. Submitted spike artifacts match `4f2ed35` unchanged. Existing `native/mjolnir_relay/target/debug/hook_stream` runs successfully and prints matrix=asserted debt=0 and its three gate lines. This is cached executable reproduction.

Disk was 3.2 GiB free. The documented offline Cargo run reused the existing target with one job and incremental disabled, but rebuilt dependencies (starting zlib-rs) and reached moq-net compilation. I terminated my Cargo process (exit 143) to avoid another low-space build; **no freshly rebuilt hook binary or full tests are claimed**. The metadata-only external-permit probe independently reproduced E0624 without linking. No second target, cache cleanup, Framework/remote work or heavy run occurred.

Accept the proven partial repairs above. Repair R1/R2 in isolation and retain the explicit remaining matrix before positive integration acceptance. Full payload/pull/WT metering, export, dependency carry, deployment, .4 closure and fold are not accepted by this review.
