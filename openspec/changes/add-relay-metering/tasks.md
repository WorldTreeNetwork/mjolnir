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
