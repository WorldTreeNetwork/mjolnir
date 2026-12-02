# Carry architecture re-review

> **ADVISE:** accept
> **READER:** gpt-6-astra, fresh user-designated review sub-agent
> **TARGET:** eb88c59b528ae96d7c07ab08c0c5ead95e616e55
> **SCOPE:** C1–C3 from review9b9304ea-architecture-advise.md, landed at 10c20c7d; architecture only

No remaining blocking architecture gap in C1–C3. This accepts the amended plan, not a runtime artifact or product implementation. The accepted finite hook matrix stays closed; no new hook proof is requested.

## C1 — Accepted

`carry/proposal.md` Packaging and `carry/runtime-vs-fixture.md` Crate identity specify the repository-contained runtime patch over public immutable base `4a6f522483168ace392718d68b58a402533c897d`. Clean CI acquires that base, rejects mismatch/dirty state, applies the checked patch without fuzz, and redirects every package requesting the git source, including transitives. One package identity per shared crate is a gate, including dependencies reached through unchanged iroh-live `747b1bd` / iroh 1.4.1. The only webrtc path retains the vendored ingest delta; the patch cannot replace upstream rs/moq-webrtc into the graph. Feature-off and integrated scratch-consumer compilation, base/patch/tree hashes, and reviewed artifact acceptance precede production Cargo changes.

`runtime.patch` does not exist yet. Construction requires parent authorization; missing implementation is not a plan blocker. The evidence script is explicitly not that artifact gate. Rollback and retirement preserve the compatible graph and webrtc delta. The old parent task saying “private moq rev” is superseded by the explicit amended carry/ADR decision and grants no fork publication authority.

## C2 — Accepted, including the fail-closed saturation tradeoff

`carry/design.md:23–53` preserves reservation conservation across settled, terminally released, live outstanding and parked debt. Session/pull release changes none of those byte terms. Late live observation settles once without another debit; only confirmed terminal remainder refunds. Folded ids are stale, snapshots erase nothing, and restart ends the generation without applying old receipts to the next book.

The caps are concrete: live 128 receipts / 8,000,000 bytes per owner and 8,192 / 64 MiB per process; parked 128 / 8,000,000 per owner and 8,192 / 256 MiB per process. Fixed owner tables do not evict; checked arithmetic refuses overflow. Parked counts/bytes are aggregates, not a historical id map. Generation and non-reused range ids plus membership in the bounded live table suffice to reject stale observations; implementation must not add unbounded receipt tombstones.

The critical saturation case is covered by line 53's **retain-live and refuse** policy. For example, with 127 parked receipts and two live receipts, the first fold can reach 128; the second cannot increment the parked aggregate. Its existing live entry survives cancellation/session teardown and remains charged, and new reserves for that owner fail closed. A process-level blocked fold refuses every new reserve while retaining existing receipts. Thus unavoidable writer teardown does not force an over-cap live-to-parked move: accounting retention is independent of writer/session lifetime. No new allocation, debt erasure, refund, or over-cap aggregate is permitted on this path. Reserving future parked capacity at reserve time would be another design, but is not required by this chosen bounded fail-closed policy.

The availability consequence is explicit in this acceptance: repeated ordinary cancellations with unresolved bytes can exhaust these resources until process restart, even after the rate bucket refills. Global exhaustion can refuse innocent owners' new reserves; existing receipts remain accountable. This is resource saturation, not permanent subtraction of parked debt from burst capacity. `Refill and residue` retains normal checked/fractional refill and capacity clamping; do not implement `capacity - parked_debt`, a second debit, or a fresh burst on reconnect. This is no promise of indefinite progress under cancellation churn. Later product acceptance must implement this exact tradeoff, not merely reject new work after already overflowing an aggregate.

## C3 — Accepted

`carry/design.md` Snapshot normatively inherits parent `design.md:172–182`, with its own summary subordinate. This includes the 16 MiB construction and whole-snapshot bounds, reserved 4 MiB all-owner summaries, bounded root detail and omission metadata, 4 MiB batches including headers, two pending/one constructing/one transmitting, bounded serialization/output overhead and timeout, generation plus snapshot/batch ids and completion marker, partial-sequence discard, and once-per-failed-snapshot failure accounting. No cross-snapshot merge or accounting reset is permitted.

## Phase and remaining gates

`owner_book` is the named later full phase; accepted `mint_iroh` remains partial. Omitted/unknown phases (including `full`) and malformed/missing required numbers refuse new work. Parent mint per-call and relay startup validation remain normative. No full enforcement is activated by this review.

Only the fresh architecture-accept marker is checked. Parent construction authorization, clean-CI artifact acceptance, and product wiring acceptance remain separate open gates. Keep mjolnir-rurh.4 open. No source/pin/vendor edits, publication, closure, or deployment.

Validation: read the amended proposal, design, runtime inventory, ADR, carry/parent tasks, prior C1–C3 review and bead decisions; cross-checked the current relay/vendor dependency shape and parent conservation/export rules. Documentation diff and shell syntax checked. No Cargo build, remote runtime proof, or new hook matrix was run or required. Unrelated work is preserved.
