# Steer: lite-06 wire profile before a full meter

Recorded after combined review `a50279de`. This is not a production rollout and it does not change pin `3cf09e91171880528a06fd3836a34c7b67bd509c`. Reverse it by deleting this note before integration.

When the full-limit flag is off, version negotiation stays as the relay negotiates it today. No version is rejected because it is unmetered.

When a later full-limit mode is on, the relay accepts only `moq-lite-06` and refuses every other advertised version before the session is accepted. That is the bounded profile that has a payload proof. IETF drafts, lite-01 through lite-05, and lite-07 are not covered by that mode. Lite-02 remains a setup-error fixture, not payload coverage.

WebTransport and Iroh sessions that share one canonical tenant have to negotiate `moq-lite-06` under that mode. A path that connects on another version while limits are on is a reject, not an unmetered accept.

The owner/room map, residue, debt, and export stay out of this spike. The 64-slot fixture book is not that meter.

## Pull admission, parent option 1 (`85245099`)

The parent adopts option 1 of that assessment. Metered lite-06 remains the existing wire. No proprietary field is added to TRACK or SUBSCRIBE, and this steer does not authorize a new pin.

Exposed means an admitted relay serving operation and the payload it hands off. A pending local Subscriber and immutable TRACK_INFO are not a positive acknowledgement. The server acquires an admitted per-operation guard before it establishes a serving path, and it refuses that request with terminal Unauthorized before any new payload. The connection, unrelated info queries, and other owners stay up. After the slot is free, the same session retries only by an explicit new attempt. Metadata authorization is unchanged.

A session-wide refusal generation is not the active design. The historical patch that added one stays in the spike archive as evidence of the sent-back approach.

An independent datagram wire demand counts as that session's pull until the demand ends. A passive local or cached handle does not. One SUBSCRIBE that carries same-name groups and datagrams counts once.

The same-session gate follows the complete transition contract in design.md: Admitting lasts through successful begin and the completed true edge; transient contention fails closed immediately without waiters. The transition owner compensates a successful provisional reservation exactly once before Idle. End and false-edge callbacks complete before Idle. All callbacks run outside session/model locks, are bounded and non-reentrant/non-unwinding; a violation poisons the gate and closes only that session without retrying uncertain compensation. Advise accepted that machine at `dec7a588`. The successor patch is `moq-4a6f52248-pull-gate.patch`. The datagram-only guard is still not implemented.
