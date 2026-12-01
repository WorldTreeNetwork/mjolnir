# Independent review of ba55a5e9

**Verdict: SEND-BACK, limited to the checked R1/R2 proof claims.** The successor repairs the prior source-level session-generation and normal-transition races. I found no new concrete admission bypass in the inspected stream path. The submitted fixtures do not establish several explicitly required cases now marked proved. R3 remains explicitly outside this increment; this is not a full-meter gate review.

Reviewed exact `ba55a5e9ddea163afa1032ecee78877f86ea5278`, accepted contract `bc0a07e1` / advise `dec7a588`, option-1 assessment `85245099`, prior send-back `0d01c54c`, repository/OpenSpec instructions, bd prime, and mjolnir-rurh.4. Review document and bead comment only. No source, pin, task-checkbox, closure or deployment changes; no subagents, heavy build or remote runtime access.

## Independent evidence

Reconstructed upstream `4a6f522483168ace392718d68b58a402533c897d` from local Cargo Git objects into a fresh temporary directory. All sixteen overlays applied with `patch --batch --fuzz=0`: hook (-p1), then wt-setup, fanout, refusal, datagram-send, chunk-remainder, canon-scatter, admission-guard, report-barrier, observer-terminal, account-owner, lite06-profile, quota-abort, pull-slot, historical pull-refusal, and successor pull-gate (-p0).

Verified SHA-256:

- Successor: `1819530c0ab7511ed11e4b0c9f0ed317a10026464f11d9b8b1dc8862ba289fb8`.
- Fixture: `b497dec2a76ab794765e403429a02c6233a28dd1b3a71a19cdff3c081a382159`.
- Frozen pull-slot `f03bbb40…`, historical refusal `9efab972…` and quota-abort `e56a78ea…` match the recorded values; this commit does not edit those predecessors.

Framework seven passes / 11.71s / CARGO_STATUS=0 are **builder-reported**, not independently rerun. Findings below come from exact applied source and fixture inspection. Patch line references are artifact lines, not reconstructed source lines.

## R1 — Medium: ordering and isolation proof checks exceed the fixture

`pull-lifetime.rs:591–612` accepts either an immediate Unauthorized or a local Subscriber followed by Unauthorized. That is the correct option-1 assertion, but accepting either branch does not force both schedules. The only deliberately ordered case (`1026–1138`) requires the local handle before releasing the blocked begin (`1108`); it proves info-before-refusal and then cached-info-before-another-attempt. No case holds back the relevant TRACK_INFO until terminal refusal and asserts that ordering. Thus tasks.md's checked refusal-before-info claim is unsupported by these seven tests.

The unrelated query at `1097–1102` uses `side`, obtained through the **holder's** `follow` at `1046`, whereas the refused operation uses `probe_main` on the separately connected `probe` session (`1054–1068`). It also has no assertion that the unrelated query was pending when refusal occurred. This is not the same-session older/pending-query case that exposed the original generation bug. A restored per-session generation could still pass this other-session query check. Removing the counter is a real source repair, but the regression claim remains unproved.

The cached row performs two attempts with unchanged successful-begin count. It does not measure retained refused-request/task state over repeated refusal, despite the checked bounded-cleanup claim. The new gate itself is O(1), creates no waiter or attempt map, and adds no tombstone; that is useful source evidence, not evidence that repeated protocol requests have drained.

Required repair stays within the accepted criteria: force and assert refusal-before-info; hold an unrelated info query pending on the refused session and complete it successfully after refusal; add bounded repeated-refusal cleanup evidence (or a precise source argument for the actual request ownership/cleanup bound). Resume each request to terminal Unauthorized with no new payload/no extra successful take. A direct scheduler/model seam is acceptable where a synchronous network poll cannot progress; do not block that poll and then demand it process another stream. No positive local-handle acknowledgement is required.

## R2 — Medium: probes omit the complete-transition and armed-poison cases

The same-gate probes are legitimate tests of the actual Pull/PullOpen implementation, not a duplicate model. They improve materially on the distinct-session ticket race. However, the two-first probe (`pull-gate.patch:439–475`) always uses a successful begin. The refused begin at `419–437` is sequential. The accepted successful-and-refused simultaneous-first matrix therefore lacks the refused-first schedule.

The contention barriers stop inside begin and end only. Neither callback edge has a pause/contender: `session_pull` simply appends to a vector (`385–393`). Publishing Held before the true callback completes, or Idle before the false callback completes, could pass these probes. Those completion boundaries were the specific repair accepted at bc0a07e1, and deserve direct assertions using the existing gate seam.

All poison probes use observer sessions with unarmed default AbortSlots (`407–408`, `542–578`). They check persistent refusal after callback panic, but cannot observe the promised session closure or its exactly-once behavior. There is no reentrant callback probe. Add an armed close observation and a callback reentry case, verifying poison, no guard/Idle reuse, no repeated uncertain compensation, and one close of the affected session. These are the existing callback-contract failure obligations, not a new requirement to preempt arbitrary blocking callbacks.

The provisional-drop probe (`499–520`) manually sets `admit.began = true` without executing begin and explicitly asserts zero begins. It exercises the real compensation destructor, but is only a synthetic state-boundary check. Production `enter → finish → handoff` and release are synchronous, with no async suspension between their callbacks. Source reasoning can discharge unreachable async cancellation windows; do not insert artificial production suspension merely for a test. The source has a transition owner before begin, checks join overflow and release underflow, completes true before Held, and completes end/false before Idle. The checked-count corruption probes and four panic branches are useful within that scope.

## Preserved conclusions and limits

The applied tree has no subscribe_refused_gen. Resolving no longer depends on another request's refusal. Subscribing::poll_ok calls admit_pull after the model poll guard has left scope and before creating the returned Subscriber/serving cursor; refusal returns Unauthorized. Existing request reset/Retry::Never behavior remains, without a proprietary wire field or a pin move. Local handles and authorized immutable metadata can precede refusal. Normal transient contention returns immediately with no waiter or automatic retry. Quota callbacks execute outside the gate mutex; held joins use checked addition and final drops use checked subtraction. Panic paths retain uncertain charge rather than refunding speculatively.

The same-track same-session recovery fixture reads newly appended bytes after release. Coalesced subscribe/fetch drop-order and other-owner checks retain their narrow value. The separate same-session multi-name row joins Held and observes final edges, but its name does not turn it into a transient-contention network test. The distinct-session ticket race remains owner-book capacity evidence only. Cached metadata is not cached payload; the new ordered fixture does not seed old payload and confuse it with refused-request bytes.

Epoch saturation does not currently establish a practical ABA defect: only one synchronous PullOpen owns Admitting, and no detached waiter/token survives its completion. No new arbitrary counter-wrap finding is asserted here. Session abort is driver-mediated; this review does not infer a deadlock merely from poison calling abort.fire while holding the pull mutex.

Datagram-only SubscribeServe remains unguarded and is openly deferred. Preserve R3 and all broader metering/carry gates as open. Preserve earlier accepted fetch Unauthorized and WT payload-quota abort evidence. Keep mjolnir-rurh.4 open. The follow-up is the missing R1/R2 evidence above, not a new wire design, full-gate acceptance, or deployment.
