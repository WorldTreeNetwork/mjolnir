# Fresh architecture advise of 62cd721b

> **ADVISE:** send-back
> **READER:** gpt-6-astra, fresh user-designated review sub-agent
> **CONTRACT:** 62cd721bfbb945d2b4ef742fb7e2ad326afab347

Reviewed the parent option-1 decision, assessment `85245099` (`cf6dfc58-pull-architecture.md`), prior `review4c2bcff2.md`, and amended proposal/design/spec/tasks/profile steer. Read repository/OpenSpec instructions, bd prime, relevant `.4` decision comments, living edge-relay auth rules, ADR 0021 and the preserved pull-slot patch. No product edit, build, remote runtime access, delegation, pin change, closure or deployment. This is architecture review, not execution evidence.

## Accepted direction

The parent has chosen the compatible lite-06 service/payload boundary. That decision is settled: no strict local-handle acknowledgement or renewed human approval is required. Design lines 136–138 and spec lines 86–90 preserve canonical tenant quotas, metadata authorization, admission before serving and every payload handoff, terminal request-local Unauthorized/Retry::Never, no new payload from a refused request, explicit same-session recovery, and distinction from cached bytes of prior admitted work. Session-generation poisoning is explicitly withdrawn. Tasks lines 25–27 cover ordering permutations, unrelated queries, admitted work, same-name coalescing, other owners, bounded refusal cleanup and real-payload retry. Those are implementation obligations, not tests required to accept the architecture.

Design line 142 and the independent-datagram scenario retain R3: every supported datagram-only serving path, including Pending and NotFound fallback, owns a guard before receive/send; transfer cannot leak or double-release. Passive consumers do not extend wire demand; one SUBSCRIBE carrying groups and datagrams counts once. The guard is still unbuilt and required. No new wire bytes or production pin are authorized. Existing accepted fetch Unauthorized, WT payload-abort and other narrow proofs remain accepted within their scopes.

## One blocking contract gap: complete R2 transition ownership and progress

`design.md:140` specifies the four states, checked arithmetic, refusal rollback, non-reentrancy and end/false-before-Idle. It does not yet specify all transition outcomes:

- **Publication/order:** “Held is published only after begin_pull returns true, then the true session edge” permits publishing Held before the true-edge callback finishes. A joined operation can obtain a guard during that gap. State explicitly that Admitting lasts through successful begin and the completed true edge; only then publish Held and expose guards. Both edge callbacks, not just the quota callback, need the same outside-session-gate/outside-model-lock, bounded, non-reentrant rule.
- **Progress:** only cancellation/unwind explicitly wakes waiters. An operation parked during Admitting can otherwise remain Pending after a normal success/refusal; likewise during Releasing after normal completion. Select fail-closed contention or bounded waiting. If waiting, require race-free registration/recheck, a bounded waiter population/deadline and wakeup on every exit from either transient state, including normal success, refusal and release. No sleeping/spinning under model locks. A bounded callback alone is not a bound on queued waiters.
- **Rollback:** resetting a pending admitter to Idle is insufficient after begin has successfully reserved the owner slot but before a guard is handed off. Specify ownership of that provisional reservation and exactly-once compensation before Idle. A false begin must not call end; a successful begin abandoned before handoff must release once, with edge pairing defined. Also define release callback failure/unwind so it cannot expose reusable Idle with an unreleased slot or strand Releasing. A documented non-unwinding callback contract with a fail-closed policy is a valid alternative to recoverable unwinding; do not promise generic rollback without choosing one.

Minimal repair is one replacement R2 paragraph or transition table answering those three points, plus clarification of “the owner quota mutex is outside that callback”: the callback may acquire the owner mutex internally, but is invoked with neither the session gate nor model locks held, and the owner mutex is released before reacquiring the session gate. Reconcile the older “same mutex” summary at design line 93 with that rule. Keep the existing R2 implementation/test task; no running test or new implementation is necessary for this architecture correction.

The fresh advise box remains open. `.4` remains open. R1 and R3 need no new architecture choice; this send-back is limited to R2's testable state-transition contract. Historical accepted evidence and outstanding product/carry gates are unchanged.
