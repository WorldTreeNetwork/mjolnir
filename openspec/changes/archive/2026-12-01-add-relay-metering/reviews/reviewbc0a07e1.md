# Fresh narrow R2 architecture advise of bc0a07e1

> **ADVISE:** accept
> **READER:** gpt-6-astra, fresh user-designated review sub-agent
> **CONTRACT:** bc0a07e1e3e078c393c916ece5edcafdea04bc64
> **SCOPE:** R2 repair of review62cd721b; architecture only, not the full meter gate

Read repository/OpenSpec instructions, bd prime, mjolnir-rurh.4 and its recent decision/review comments, the prior review committed at 74f03d13, and current proposal, design, spec, tasks, lite-06 profile and profile steer. Reviewed the exact three-file parent repair. No product edits, builds, remote runtime access, delegation, pin change, closure or deployment.

## Finding

No blocking architecture inconsistency remains in this R2 repair. Design lines 140–142, spec line 91 and the profile steer agree:

- Admitting persists through successful begin and completion of the true edge. Neither Held nor an operation guard is exposed early. The dedicated session mutex and callback-internal owner quota mutex replace the ambiguous “same mutex” summary at design line 93.
- Admitting/Releasing contention is an immediate terminal request-local refusal, with no waiter registration, queue or automatic retry. This deliberately allows a transient refusal even when owner capacity exists; explicit later retry is the recovery. There is no normal-transition wakeup obligation because nothing parks.
- A false begin invokes neither end nor either edge. A successful provisional reservation remains owned until handoff; abandonment completes true if needed, then end once and false once before Idle. Last release also completes end and false before reuse. All callbacks share the bounded, non-reentrant, non-unwinding contract and run outside session/model locks; an internally acquired owner lock is released before reacquiring the session lock.
- Callback-contract failure is an exceptional poisoned-session path, distinct from ordinary request refusal. No reusable Idle, uncertain callback retry or speculative refund is allowed. Retaining unconfirmed charge until restart is conservative accounting and can reduce remaining owner capacity; it does not authorize closing another session. This is a callback contract, not a claim that arbitrary blocking callback code can be safely preempted.

## Cancellation windows carried into implementation

The existing provisional-cancellation and same-session tests must exercise ownership across the whole transition: before begin has reserved anything; after successful begin but before true; after completed true but before handoff; and after handoff through ordinary guard release. The transition owner must exist from entry into Admitting, clear a no-reservation abandonment without end/edges, and transfer ownership to the guard without an unowned or double-owned interval. Publishing Held and transferring the first guard must not allow a joined guard to escape while provisional compensation can still reset the gate to Idle. These are consequences of the accepted ownership/publication rules, not an additional architecture choice.

Likewise, release cleanup must survive cancellation between end and false without repeating a completed callback. Uncertain completion takes the poison path rather than the normal compensation path. Synchronous callbacks offer no async cancellation point inside the callback; fault/contract-violation handling must preserve the specified conservative outcome. Implementations should test reachable boundaries or establish that a boundary cannot be interrupted, without adding artificial suspension to the production path.

The existing R2 implementation/test task remains open, including simultaneous successful/refused first attempts, last-drop/new-begin, provisional cancellation, checked exhaustion and callback-contract failure. No new runtime proof is required to accept this architecture.

## Disposition

Check only the fresh advise task for the option-1 clarification. R1/R3 and the accepted lite-06 service/payload boundary remain unchanged; their implementation/proof tasks remain open. Historical narrow accepted evidence remains scoped as before. This acceptance does not assert a working session gate, a full metering gate, production carry, a new pin or deployment authority. mjolnir-rurh.4 remains open.
