# Fresh narrow review of 8da8b6b2

**Verdict: ACCEPT the narrow datagram-only publisher admission guard; SEND-BACK complete R3 acceptance for the remaining transition/delivery proof.** No full meter gate, dependency carry, pin move, closure or deployment acceptance.

Reviewed exact `8da8b6b20cfc47636ae926ea6185cbc13f5bfc40`, accepted contract `bc0a07e1`, earlier R3 source gap in `review4c2bcff2.md`, current R3 scenario, repository/OpenSpec instructions, bd prime and mjolnir-rurh.4 history. Review document and bead comment only; no source/task-gate edits, subagents, heavy builds or remote runtime work. Builder diagnosis remains separate and unchanged.

## Independent verification

Reconstructed upstream `4a6f522483168ace392718d68b58a402533c897d` from local Cargo Git objects into a fresh temporary tree. All eighteen accepted predecessors, followed by datagram-guard (-p1), apply with `patch --batch --fuzz=0`, without rejects. Source references below refer to that reconstructed tree. SHA-256 matches:

- Guard: `dc6bdbac847773477724ef40204490ba4b50c418a00ae0bf735007e991ae6c7f`.
- Fixture: `69a44145439133b6349860734de1775469730d9212963bc1405415c0e434b760`.

The Framework filter `datagram`, four passes / 2.15s / ten filtered, CARGO_STATUS=0 at 2026-12-01T03:11:37Z–03:12:09Z is **builder-reported**, not independently rerun. The separate eight-second fresh-payload timeout is likewise reported evidence, not a passing assertion in these four tests. No heavier verification was attempted.

## Guard repair accepted within scope

`lite/publisher.rs:2330,2383,2407` funnel initial NotFound, Pending legacy selection and later NotFound through `SubscribeServe::datagrams` at 3016. Its call to `consumer.admit_pull()` precedes construction of Datagrams, `DatagramSend::new`, `consumer.poll_recv` and `send.send` (2527–2550). Refused returns Unauthorized without exposing that state. Held is owned by its `Option<Arc<Pull>>` field for the request lifetime; normal request destruction releases it through the already reviewed Pull gate. No second manual end or extra guard clone is added. Absent retains the existing no-hook behavior.

Precisely, admission precedes payload receive/send, not every metadata read: `Legacy::poll_datagrams` polls info to choose the fallback before this constructor (2643). That does not consume payload or bypass the guard. Pending has not returned an admitted track Subscriber; NotFound exits `Subscribing::poll_ok` before admission (`model/track.rs:6963`). Thus neither fallback transfers or duplicates a preexisting stream guard. `Legacy::datagrams` accepts only NotFound variants (2665); Unauthorized is propagated, never turned into fallback success. Request refusal remains terminal and request-local under the unchanged machinery.

Combined same-name stream/datagram service continues through LegacyDatagrams under its existing stream pull; passive HeldDatagrams is not newly admitted. The new datagram guard uses the same session PullGate, so another active stream on that session joins the held session slot and only the last operation releases it. This supports narrow guard correctness, not the unresolved delivery lifecycle.

## What the fixture actually proves

`pull-lifetime.rs:895–912` uses a relay-local published origin but a real connected WebTransport reader. It waits for the admission edge, receives exact new payload `[0xD2]`, drops its consumer and waits for exactly one end/false edge and zero held slots. This is independent wire demand, not merely retaining a local passive handle. Local **publisher origin** must not be confused with local **consumer-only evidence**.

Lines 916–949 fill owner A's slot, request datagrams on another reader, append `[0xD3]`, and require terminal Unauthorized rather than payload/EOF/timeout. They check no extra successful begin and the original slot remains held. Owner B then receives actual `[0xD4]`, rather than merely obtaining a handle. These assertions support the cap/refusal/other-owner row.

Lines 808–876 exercise a coalesced same-name stream and datagrams with actual payload, one begin, and passive-consumer retention after stream release without an extra edge. That remains distinct from independent datagram demand. The quiet recv publishes nothing after release and is not a fresh-delivery proof.

The new separate-name transition row (953–1007) receives `[0xD5]` on `tone` before opening `audio`, receives stream frame `[0xA1]`, observes one begin, then drops groups and finally datagrams, with one final end. It establishes a previously admitted datagram wire request and source-supported shared accounting. It is not just a never-used local handle. However, it does not establish continued payload delivery through that transition.

## Remaining R3 finding — high: fresh delivery after stream teardown is UNPROVEN

The accepted scenario explicitly requires new datagrams after the stream subscriber is gone (`specs/relay-metering/spec.md:131`). The transition fixture has no append or receive after opening/dropping the stream. Its immediate `edges == [true]`, `ends == 0`, `held == 1` assertions after `drop(groups)` have no relay-side stream-teardown barrier. They can run before that asynchronous teardown has reached the relay. Waiting for the final false edge after dropping both consumers proves eventual aggregate release, not which wire operation was still live at the intermediate checkpoint.

The builder separately reports a fresh append staying pending for eight seconds after stream subscribe while the slot remains held. Preserve that as an unresolved delivery symptom, not as proof that the datagram demand became passive, a successful transition, or an identified root cause. This review found no basis to blame SharedDatagrams timeout specifically. The checked-in passing row omits the failed delivery attempt; its green result cannot resolve it.

Required remaining evidence: keep an independently admitted datagram request, establish relay-observed teardown of the stream request while that datagram request remains active, append a unique new payload only after that barrier, and receive exactly that payload within a bound. Assert no extra begin/end across the transition, cap denial for another same-owner pull while the surviving demand is held, then one end/false edge when that last demand ends. Also exercise fresh independent datagram demand after stream teardown; retaining the earlier passive same-name consumer is not a substitute. Diagnose/fix the reported delivery failure in the builder lane before claiming this row.

Both fallback entrances are source-covered by the common guard, but the current fixture does not explicitly force and identify both Pending and NotFound runtime schedules. Do not label the four passes as independently measured coverage of each branch. The relay-local-origin tests also do not prove remote-publisher datagram-only relay lookup: the existing has_local_datagrams restriction leaves that separate route pending while its stream lookup is pending. Preserve that limitation rather than accepting a broader relay service claim.

The client registration change is necessary to make the tested datagram-only path receive before stream resolution; its broader metadata/lifecycle behavior is not independently established by these default-info fixtures. This review accepts the publisher guard repair and enumerated assertions only, not all untested behavior of that client change.

## Disposition

Keep mjolnir-rurh.4 open and complete R3 unaccepted. Carry the remaining proof/delivery work on that existing bead. Preserve accepted R1/R2 and earlier payload/refusal results. No contract weakening, task checkbox, source pin, deployment or full-meter acceptance follows from this review.
