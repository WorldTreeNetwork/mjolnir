# Tasks

- [ ] Fresh independent advise of this amended contract before any roster route or room-page behavior.
- [x] Spike `roster-scope` on the test origin: full root, sibling root, and a hidden segment. Recorded at `8759b6e7`. Not the pooled dial path.
- [x] Spike `pooled-namespace`: memory MoQ session, relay-shaped `scope(root, patterns)` on the server publisher, fresh client origin. Local only.
- [ ] After accept: `GET /roster` on the edge, the suffix filter, the generation ref and slot, and the spec scenarios. Tests live in `native/mjolnir_relay`.
- [ ] After accept: room client reads the stream with `fetch` and the admitting bearer. No `EventSource`. Named-peer migration stays on the existing invitation paths. Admit each new suffix before a peer connection.

## Out of scope

- Closing `.13` or `.15`, fold, deploy, firewall, upstream push.
- `.12` docs, `.4` metering, eight PeerConnections, Safari, three networks.
- A moq-net patch for the vendor replay buffer. The one-second sync cutoff is the bound in this change.

## Send-back a5bae08c, amended here

- [x] R1: One mapping. The pooled subscriber prefix is the suffix. No second full-root scope. Every segment that starts with `.` is dropped, including a literal-head grant. No percent-decode. JSON `data`.
- [x] R2: One cursor until `poll_synced` or one second, then snapshot, then deltas. Past 64 paths, 2048 bytes, or 32 queued frames after status 200: `event: reset` and end. The vendor replay allocation stays unbounded inside that second.
- [x] R3: No subscribe overlap is unauthorized. A narrow pattern is a filtered roster. Four slots include pending. The generation releases the pool ref and the slot once. SSE cancel survives the first flush, wakes a held HTTP/1 write, and leaves media sessions up. Read EOF is the half-close. A write has 5 seconds.
- [x] R4: `no-store`, explicit-origin GET CORS, `text/event-stream`, JSON snapshot and delta, incremental UTF-8 parser, fresh snapshot on reconnect and `reset`, generation-owned fetch, `/admit` before each peer connection.
- [ ] Fresh advise of this amendment. The reviews under `reviews/` stay as written.

## Fresh send-back on d3db6e2c

- [ ] F1: Minimal Lite06 cold-cursor namespace/sync proof using the existing memory fixture; pin immediate-peer sync, closed/dead/precommit checks, and unsupported negotiated-version policy. See `reviews/2026-11-28-readvise-codex-d3db6e2c.md`.
- [ ] F2: Reconcile best-effort reset with unconditional end; EOF/read-error invalidation, malformed/truncated browser frames, snapshot removals, bounded retries/expiry, and socket EOF versus empty GET-body completion.
- [ ] F3: Reconcile 512-byte eligible suffixes versus existing 4096-byte admission, 2048-byte aggregate frames, initial/live 64-path limits, queue accounting/lag, and absolute whole-frame write-plus-flush deadline versus one-second update promise. Preserve the unbounded vendor-origin qualification.
