# Narrow re-review of ca725278

**Verdict: SEND-BACK limited to the pending-across-refusal R1 isolation proof.** The other missing R1/R2 evidence from review `d9272628` is supported by this successor within the qualifications below. No new source admission bypass found. R3 remains deferred; this is not full-meter-gate acceptance.

Reviewed `ca725278`, prior `reviews/reviewba55a5e9.md`, the accepted option-1/R2 contract, repository/OpenSpec instructions, bd prime and mjolnir-rurh.4. Review doc and bead only; no product/pin, task-checkbox, closure or deployment edits, subagents, heavy builds or remote runtime access.

## Independent checks

Reconstructed upstream `4a6f522483168ace392718d68b58a402533c897d` from local Cargo Git objects in a fresh temporary directory. All seventeen overlays apply with `patch --batch --fuzz=0`: hook (-p1), wt-setup, fanout, refusal, datagram-send, chunk-remainder, canon-scatter, admission-guard, report-barrier, observer-terminal, account-owner, lite06-profile, quota-abort, pull-slot, historical pull-refusal, pull-gate (these sixteen predecessors retain their prior strip levels), then pull-proof (-p1). Exact hashes match:

- Proof: `e069c4cc804557a13df624b7a5b39d15dfbccaa8c3dc0b830f2719e185698f6b`.
- Fixture: `805800d3ad4f5dff63d8c8df9d9c50f136f0527c57928aa77b14048d293acf77`.
- Frozen gate: `1819530c0ab7511ed11e4b0c9f0ed317a10026464f11d9b8b1dc8862ba289fb8`.
- Frozen slot `f03bbb40…`, historical refusal `9efab972…`, quota-abort `e56a78ea…` unchanged.

Framework eleven passes / 22.04s / CARGO_STATUS=0 remain **builder-reported**, not independently rerun. Source references below refer to the reconstructed tree; fixture references refer to the checked-in artifact.

## Remaining R1 finding — medium: client Pending does not hold the relay query across refusal

`pull-lifetime.rs:1261` creates the unrelated media track before connecting its publisher or the probe. Lines 1305–1312 poll the client info future once and require Pending. Lines 1314–1321 await the main request refusal and then await that same info future. Both tracks now correctly use `probe_follow`, so the previous wrong-session error is repaired.

However, nothing withholds the side info or observes the relay resolver pending across the refusal. While the main request runs on the eight-thread runtime, the side TRACK request can resolve and its TRACK_INFO can arrive. Not polling the client future again until after refusal does not prevent the drivers from completing its backing state. Conversely, the first local Pending does not establish that the relay has even opened its resolver before refusal. The original generation regression could therefore pass under either a side reply completed before the generation bump or a resolver opened after it. The comment “then completes after the track exists” does not establish a late publication: the track already exists at line 1261.

This is the same missing controlled isolation case identified in d9272628, not a new architecture criterion. Required narrow repair: establish that the unrelated resolver on the refused session has started and is held pending, complete the terminal refusal, then release that resolver and require Ok from the same query. A fixture-only scheduler/model seam is acceptable; do not block the session poll while requiring that poll to process another stream. Retain this same-session fixture, but do not claim its single client Pending poll establishes the controlled cross-refusal schedule.

## R1 conclusions preserved or accepted

`TrackServeRun` actually calls `stats::track_serve_outcome` at reconstructed `lite/subscriber.rs:11577`. The extracted match preserves all original arms and priority: started error first, ready subscribe failure next, ready info next, otherwise pending. The caller still polls info and subscription in the original order and still polls fetches only on the pending branch. The helper assertions exercise both-ready error priority, info-ready/subscription-pending success, and both-pending. This is valid one-poll evidence, not proof that network refusal necessarily arrives before TRACK_INFO. The successor explicitly states that distinction; no strict local-handle acknowledgement or wire change is required.

The new four-name refusal fixture awaits all four tasks, requires terminal Unauthorized without a delivered group, checks exactly four denied begins and no new successful begin/edge, then retries on the same session and reads newly appended byte 0x71. This is useful finite completion/recovery evidence. `Book::waiting()` is the fixture ticket queue, not a census of protocol tasks; its emptiness alone proves no protocol memory bound. The source supplies the complementary narrow bound: the gate has fixed state and no waiter/attempt/tombstone map; Unauthorized remains Retry::Never; `RequestServe::poll` resets the refused stream and returns Ready, its control task returns Ready, and Drop settles its owed count. The four client tasks are joined and their handles dropped. No claim of a measured global heap bound or immediate disappearance of ordinary cached TRACK metadata is accepted or needed here.

## R2 accepted within source-plus-fixture scope

The new waits occur inside the actual probe `session_pull(true/false)` callbacks. Contenders see Admitting/Releasing until the callbacks return; the test then observes Held/Idle and subsequent admission. Refused-first contention holds Admitting, returns no guard, emits no edge/end, then permits a later successful begin. These exercise the production gate implementation, not a duplicate state machine.

The callback re-entry probe invokes Pull::begin on that same gate, checks persistent Poison, one begin, zero ends and no edges. Its AbortSlot is explicitly unarmed; the separate live-session test covers the armed path. A panicking begin before the book mutex closes the real reader with Cancel, leaves zero successful takes/ends/edges, rejects reuse, leaves the publisher live at its bounded checkpoint, and permits a fresh session to admit.

Counting the word Cancel once in a formatted result is not a count of abort invocations. Exactly-once support is instead source-plus-runtime evidence: the runtime row observes the armed closure; the unchanged `SessionGate::fire` atomic swap precedes its sole `session.abort(Error::Cancel)` call. Repeated fires cannot call abort again. The persistent-poison probes and source show no speculative end/compensation after uncertain callbacks. This qualification does not reopen the already accepted idempotent abort mechanism.

The synthetic hand-set began probe is removed. Production enter/finish/handoff and last release are synchronous, with no await between callbacks. Source establishes ownership before begin, completed true before Held, completed end/false before Idle, checked join/drop arithmetic and fail-closed poison. No artificial cancellation window or new production await is needed. Existing probes and assertions are retained apart from the explicitly rejected synthetic proof; the helper extraction does not weaken behavior.

## Handoff

Fix only the controlled pending-query evidence above. Preserve accepted prior fetch refusal, payload-quota abort, current R2 and bounded R1 conclusions. Keep mjolnir-rurh.4 open and R3 datagram-only SubscribeServe guarding deferred. No full gate, carry decision, pin move, closure or deployment is authorized by this review.
