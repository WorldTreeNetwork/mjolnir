# Independent partial-feasibility code review

**Exact submission `a6131ae10129c5896c80e058325e1b6e4d967aac`: SEND-BACK.** Partial acceptance of linear Permit storage, bounded observation aggregation, and complete patch reproduction; no full-meter, real transport, or integration acceptance.

Read repository/OpenSpec AGENTS, bd prime and `mjolnir-rurh.4`, accepted metering design, prior three blockers in review commit `bdf9721ae28cb2160268fc5418818b7f46ea4fd8`, and the exact patch/note. Initial bd prime reported a database lock; subsequent bead reads succeeded. No agents, implementation, product pin, deployment, or other authors' files changed. References below are applied patch postimage paths/line numbers under upstream base `4a6f522483168ace392718d68b58a402533c897d`.

## R1 — receipt resolution is not bound to issuer or full reservation identity (high)

`rs/moq-net/src/hook_spike.rs:888–940`: `Book::bump` and `abandon` validate slot, generation and account only. Each independent Accounts book starts slot generations at 1. Neither receipt nor permit carries an issuer identity; range and direction are ignored. `Accounts::adapter()` exposes these callbacks through public Reserve.

Concrete exact-source probe: reserve account 7, range 10, Egress 20 in book A; reserve account 7, range 99, Ingress 20 in book B. Pass A's receipt to B's release callback for 10. B refunds 10 and consumes its own unrelated reservation. Safe public API can obtain the same receipts through `Reserve::reserve` and `Permit::receipt`; no private-field forgery is required. `park` likewise can discard the wrong observation into debt. A copied receipt also permits repeated partial callbacks while remaining credit exists; bounded remaining prevents exceeding the reservation but does not establish callback uniqueness. The normal Delivery owner spends its private remainder correctly; that does not make the exposed receipt a non-consuming capability.

Additionally, `stats.rs:2133–2138` removed the previous returned-permit tuple validation entirely. An adapter forwarding a permit from another reservation can now have it admitted as the requested frame. Non-Clone alone does not establish account/range/length/direction provenance. Restore boundary validation and bind resolution to the actual issuing account book, without lifetime ID history. Define observer callbacks as trusted notifications if that is intended, but do not claim receipts themselves prevent forged refund or duplicate consumption.

## R2 — generation exhaustion wraps and admits again (medium, explicit gate blocker)

`hook_spike.rs:901,938` uses `wrapping_add(1)` on abandonment and completion. `Accounts::open` (663–682) accepts every empty slot regardless of generation. Exact-source probe sets a slot to `u64::MAX`, releases its reservation, and successfully opens generation 0. This fails the requested fail-closed exhaustion contract; enough subsequent reuse reintroduces stale identities. Retire an exhausted slot or refuse further reservations with checked generation progression. Ordinary cap-full refusal is correct and does not debit residue; keep that separate from byte-rate credit.

## R3 — the external Reserve implementation proof was removed (high)

`stats.rs:1547–1580`: both Permit constructors are `pub(crate)` and all fields private. An external application cannot create a successful tracked permit for its own Reserve implementation. `rs/hook-ext/src/main.rs` now imports `hook_spike::Accounts`, gets its in-crate Adapter, and only drives that adapter. Both the real account book and `impl Reserve for Adapter` are in `moq-net/src/hook_spike.rs:573–724`, behind `hook-spike`. This tests external use of a fixture, not the required external account-owner implementation. Outside the spike feature no public account book/issuer replaces the inaccessible constructors.

Provide a reviewed public issuance/ownership boundary and exercise an actual external `impl Reserve` using it. It must support the issuer binding in R1 without making permits Clone/Copy or relying on private test construction. Keeping Writer construction in an in-crate driver is reasonable; keeping the only functioning issuer there defeats this feasibility proof.

## R4 — ordinary unhooked stream byte accounting regresses to zero (high)

`stats.rs:1548–1560,2133–2135,2330–2352`: a normal Meter without a Reserve hook returns `Permit::untracked()` with remaining=0. `Delivery::deliver` computes covered payload, calls `spend(covered)`, then adds **spent** to the existing `Meter::bytes` counters. Every such delivery contributes zero bytes, though frames advance. This affects pre-existing registry-backed statistics without the optional hook. The exact-source probe confirms untracked.spend(40)==0; source inspection connects it directly to the byte accumulator. Preserve ordinary covered-payload statistics independently of how many tracked reservation bytes are settled. This is not an objection to zero quota callbacks for an untracked permit.

## Accepted repairs and limits

Permit has neither Clone nor Copy. Delivery owns it in HeldFrame, moves with Writer/Closing/Terminal, and spends private remaining before settle/release; terminal results remain fused. Model accept paths hold one local permit and take one commit/release branch. No historical reservation-ID set remains.

Accounts retains its Arc through a designated process owner. The in-crate bounded_accounts fixture drops all session/writer/terminal/adapter handles before reconnect, preserving both settled total and aggregate debt. Completion removes observation state into fixed totals. Abandonment releases an observation slot and aggregates remaining debt without refund or settlement; transport observation is intentionally lost. Refill adds capped residue without erasing debt or reducing capacity. These are valid bounded-account mechanics on the exercised normal path, subject to R1/R2. Refill is injected credit arithmetic, not a monotonic-clock test.

The stale-receipt fixture is weak: it retains the receipt for slot 1, then reopens first-free slot 0, so it does not prove same-slot generation reuse. The ordinary generation comparison exists in source, but add the actual same-slot stale settle/release/park case when repairing R2. Feature-gated Ledger events/refusal histories are unbounded test instrumentation; they are not production storage or evidence of a bounded production pull implementation. The Accounts adapter itself does not append those histories. No hidden historical byte-reservation map was found.

The note's old paragraph saying parked debt remains a ledger row is stale: this revision aggregates and forgets the observation. Update it with the repair; this wording alone is not another blocking finding.

## Independent verification

The exact committed patch is byte-identical to scratch `git diff HEAD --binary`. Applied it to fresh copies of the base versions of every affected file: **all 18 postimages match** the scratch files, including `hook_stream.rs`, `hook_spike.rs`, both manifests and Cargo.lock. Base HEAD matches the documented full hash. The external package is covered by the workspace layout; its hook-spike feature and the required-feature binary declaration are included. Previous missing-source blocker is repaired.

Free disk was only 1.7 GiB. Ran no Cargo invocation, dependency rebuild, new Cargo fingerprint, cache cleanup, or full build. Directly executed the two pre-existing cached binaries (both dated 19:51); both exited 0:

```text
bounded slots=2 cycles=8 debt=100 settled=18 active=0 stale_generation_ignored=1
hook-spike pin=4a6f52248 matrix=asserted completed_debt=0
hook-ext settled=48 book_survived=1 slots=4
```

This is cached execution plus exact source/artifact inspection, not an independently rebuilt binary attestation. Separately compiled a tiny std-only extraction of the exact Flow/Receipt/Permit and Accounts/Book algorithms with rustc (no Cargo). It reproduces cross-book wrong-range/direction refund, repeated partial receipt notification, generation-MAX reopening at zero, and untracked spend=0. Temporary probe: `/tmp/a6131ae-adversarial.rs`; clean application used a temporary directory. No runtime network exercised.

Retain the existing real transport/protocol gate: actual WebTransport setup ownership remains uncompiled/unproved (pending cancel, setup error/timeout, drain/run close, once-only session release independent of late byte ownership, mixed Iroh); actual serve/fetch machines; delegated datagram success/oversize/queue failure; datagram-only/raced/coalesced pulls; weak abort; buffered partial cancellation/scatter/Pending; canonicalization/revalidation failure; large-frame chunk behavior; real relay group fanout to two sessions. Known-N is mock-transport Writer execution and independent writers, not real network fanout. Those limitations are already disclosed and are not new scope demands for this repair. `mjolnir-rurh.4` remains open; no pin move, integration, close, or fold follows.
