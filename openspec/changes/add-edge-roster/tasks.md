# Tasks

- [ ] Fresh independent advise of this contract before any roster route or room-page behavior.
- [ ] Spike `roster-scope` on the test origin: full root, sibling root, and a hidden segment. Record the suffix shape. No Framework benchmark.
- [ ] After accept: `GET /roster` on the edge, pure suffix filter, pool ref, and the four scenarios in the spec. Tests live in `native/mjolnir_relay`.
- [ ] After accept: room client reads the stream with `fetch` and the admitting bearer. No `EventSource`. Named-peer migration stays on the existing invitation paths.

## Out of scope

- Closing `.13` or `.15`, fold, deploy, firewall, upstream push.
- `.12` docs, `.4` metering, eight PeerConnections, Safari, three networks.

## Owed by independent advise (75b6c7f4, 2026-11-28)

- [ ] R1: Spike 8759b6e7 proves synthetic full-root scope returns suffixes and preserves replacement; remaining proof is actual pooled-session path namespace before implementation; pin one lossless suffix conversion, subscribe/narrow-root behavior, explicit hidden-segment exclusion and safe SSE path encoding. See reviews/2026-11-28-advise-codex.md.
- [ ] R2: Pin synchronized snapshot/cutover ordering and bounded initial replay, live path overflow, lag/queue limits and truthful reconnect state.
- [ ] R3: Pin atomic four-stream reservation and generation-owned pool ref; specify active SSE cancellation through HTTP/1 held writes/flushes after headers, finite expiry, half-close and sibling-media survival.
- [ ] R4: Pin authenticated GET/no-store/CORS and fetch parser/reconnect/reconciliation, generation ownership and per-peer admission before PeerConnection creation.
- [ ] Fresh advise after preparation: independent reader reviews the reconciled contract and namespace evidence at an exact hash; the send-back does not clear this gate.
