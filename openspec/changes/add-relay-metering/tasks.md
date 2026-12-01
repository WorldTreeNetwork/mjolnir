# Tasks

Amended after review `2026-11-28-8c8ebe42-advise.md`. Do not edit relay product, roster, or page before this amendment is accepted. Do not move the production moq pin, edit `native/vendor`, or publish upstream. An isolated scratch probe is allowed after this text is accepted. Framework is not a metering machine.

- [x] Read `mjolnir-rurh.4`, the mint, ADR 0019 full roots, and the live WHIP rail.
- [x] Public pin probe. `Meter`, `Scope`, and `Delivery` are private. `Bill::default().deliver` counts nothing. `spikes/hook-probe`, `spikes/stats-hooks.md`.
- [x] Parent trial numbers, disabled: success mint 120/min burst 120, sessions 64, pulls 48, ingress 32_000_000 bit/s, egress 64_000_000 bit/s, burst 2000 ms, room breakout 64.
- [x] Separate failure-attempt budget, parent decision: 60/min per owner, burst 10, checked before key work. In-flight 4 per owner and 32 process-wide. Success quota is not the attempt budget.
- [x] Owner cap 4096, no eviction, saturation until restart. Export does not free a slot.
- [x] Export: 60 s, compact batches of at most 4 MiB, at most 2 pending snapshots, drop the older pending snapshot on backpressure, root detail bound 4096 bytes. Best-effort. Not a durable promise.
- [x] Review `8e064cd5` boundary: reserve before model commit and before writer handoff; settle observed delivery once; refund only a confirmed remainder; FIN or drop is not "not delivered"; `is_tracked` must not hide a registry-free observer; datagram wire handoff and non-delegated take are separate and not both charged; WebTransport admission is a fallible context, not only an observer; subscribe and fetch share one pull; lock order and no callback under the datagram state lock. Zero overshoot means no accepted payload without a prior reservation. It is not proved on this pin.
- [x] Fresh review of this amendment's exact hash. Accepted at `c95a5f287589ffd034c5abd155c7ae6fdc70926c`; `reviews/2026-11-28-c95a5f28-advise.md`.
- [ ] After accept, phase B: mint buckets and local Iroh session admission behind the disabled flag. Not bandwidth, pulls, or bytes. WebTransport admission still needs the embedder context.
- [ ] After accept, phase C: isolated scratch probe of the hook. Two tracks, two broadcasts, mixed fetch/subscribe/datagram, two readers, known `N`, partial write, cancellation, FIN-drop, late settlement, oversized chunk, second tenant. No production pin.
- [ ] Only after that probe: decide whether to carry the patch, then implement relay payload buckets.
- [ ] Fixture reads a snapshot. Fold only after it is green. No deploy in this node.

- [x] Fresh review of datagram ingress, dual-bucket outcomes/transitions, whole-export bounds and removal of superseded hook sketch. Accepted at `c95a5f287589ffd034c5abd155c7ae6fdc70926c`; `reviews/2026-11-28-c95a5f28-advise.md`.
- [ ] Include accepted boundary cases in staged implementation tests; positive hook spike remains mandatory before payload/pull product work.

- [ ] Test MAX_OWNERS 1 and 4096 accepted; 0, 4097, noninteger refused in relay startup and mint per-call configuration, preserving last-valid outstanding reservations.

- [x] Fresh advise of the option-1 pull clarification (assessment `85245099`). R2 repair accepted at `bc0a07e1e3e078c393c916ece5edcafdea04bc64`; `reviews/reviewbc0a07e1.md` resolves the narrow send-back in `reviews/review62cd721b.md`. Architecture only: no new lite-06 field, pin move or full-meter gate. Existing R1/R2/R3 implementation and proof tasks remain open.
- [x] After that accept, prove R1 on the existing wire: TRACK_INFO-before-refusal, refusal-before-info, and cached-info-before-attempt. Each resumes to terminal Unauthorized, delivers no new payload, and takes no extra pull. A pending local Subscriber is not admission. Scratch proof is the 2026-12-01 pull-lifetime job. Fresh review is still owed.
- [x] Same proof keeps an unrelated pending info query, already admitted work, and another owner alive. Same-name coalesced demand does not poison the other attempt or serve the refused one. Unauthorized does not enter Retry::Same. Repeated refusal stays bounded. No per-name tombstone. Scratch proof is the same job.
- [x] Same proof releases the holder and explicitly retries the same track on the same open session: one admission, real new payload, one last release. Scratch proof is the same job.
- [x] R2: same-session Idle / Admitting / Held(n) / Releasing gate, with poison on a callback-contract violation. Two first operations and last-drop against a new begin are `pull_gate_probes` in that job. Callbacks run outside the gate mutex. The datagram-only guard is still open.
- [ ] R3 datagram guard on each supported datagram-only serving path, including Pending and NotFound fallback, before receive or send. Count an independent wire demand. Do not count a passive local handle. New datagrams after stream teardown while that wire demand remains. One count when one SUBSCRIBE carries groups and datagrams.
