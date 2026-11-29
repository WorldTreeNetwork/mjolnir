# Steer: lite-06 wire profile before a full meter

Recorded after combined review `a50279de`. This is not a production rollout and it does not change pin `3cf09e91171880528a06fd3836a34c7b67bd509c`. Reverse it by deleting this note before integration.

When the full-limit flag is off, version negotiation stays as the relay negotiates it today. No version is rejected because it is unmetered.

When a later full-limit mode is on, the relay accepts only `moq-lite-06` and refuses every other advertised version before the session is accepted. That is the bounded profile that has a payload proof. IETF drafts, lite-01 through lite-05, and lite-07 are not covered by that mode. Lite-02 remains a setup-error fixture, not payload coverage.

WebTransport and Iroh sessions that share one canonical tenant have to negotiate `moq-lite-06` under that mode. A path that connects on another version while limits are on is a reject, not an unmetered accept.

The owner/room map, residue, debt, and export stay out of this spike. The 64-slot fixture book is not that meter.
