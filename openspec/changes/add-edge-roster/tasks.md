# Tasks

- [x] Fresh independent advise of this amended contract before any roster route or room-page behavior.
- [x] Spike `roster-scope` on the test origin: full root, sibling root, and a hidden segment. Recorded at `8759b6e7`. Not the pooled dial path.
- [x] Spike `pooled-namespace`: memory MoQ session, relay-shaped `scope(root, patterns)` on the server publisher, fresh client origin. Local only.
- [x] After accept: `GET /roster` on the edge, the suffix filter, the generation ref and slot, and the spec scenarios. Tests live in `native/mjolnir_relay`. Local proof: `cargo test --test roster_http` and `--lib` (42).
- [x] After accept: room client reads the stream with `fetch` and the admitting bearer. No `EventSource`. Named-peer migration stays on the existing invitation paths. Admit each new suffix before a peer connection. Parser coverage is `native/mjolnir_room/test/room.test.js`. A three-browser media run is not in this commit.

## Out of scope

- Closing `.13` or `.15`, fold, deploy, firewall, upstream push.
- `.12` docs, `.4` metering, eight PeerConnections, Safari, three networks.
- A moq-net patch for the vendor replay buffer. The one-second sync cutoff is the bound in this change.

## Send-back a5bae08c, amended here

- [x] R1: One mapping. The pooled subscriber prefix is the suffix. No second full-root scope. Every segment that starts with `.` is dropped, including a literal-head grant. No percent-decode. JSON `data`.
- [x] R2: One cursor until `poll_synced` or one second, then snapshot, then deltas. Superseded in part by the F3 sizes below. The vendor replay allocation stays unbounded inside that second.
- [x] R3: No subscribe overlap is unauthorized. A narrow pattern is a filtered roster. Four slots include pending. The generation releases the pool ref and the slot once. SSE cancel survives the first flush, wakes a held HTTP/1 write and flush, and leaves media sessions up. TCP read EOF ends the stream. An empty GET body does not. A frame has five seconds from enqueue through write and flush.
- [x] R4: `no-store`, explicit-origin GET CORS, `text/event-stream`, JSON snapshot and delta, incremental UTF-8 parser, fresh snapshot on reconnect and `reset`, generation-owned fetch, `/admit` before each peer connection.
- [x] Fresh advise of this amendment. The reviews under `reviews/` stay as written.

## Fresh send-back on d3db6e2c, reconciled here

- [x] F1: Lite06 cold cursor on the memory fixture. `poll_synced` waits until that cursor reads its initial events. Empty set syncs with none. A two-second announce delay is still unsynced after one second. A closed cursor reporting ready is not a snapshot. Roster requires negotiated `moq-lite-05` or `moq-lite-06`. Sync is the immediate peer.
- [x] F2: Reset is written only if immediately writable, then the stream ends, with no extra five seconds. EOF, read error, and truncated UTF-8 invalidate immediately. TCP read EOF ends SSE. Empty GET-body completion does not. Reconnect is three attempts and applies removals. Invitation-owned peers stay up.
- [x] F3: Gateway identity, 4096 bytes and 32 segments. Snapshot 512 KiB and 64 members, refused before status 200. Delta JSON 8194 bytes. Parser 512 KiB plus 1024 bytes. Queue 32 frames and 256 KiB. Snapshot is a separate in-flight frame. One second is enqueue. Five seconds is the whole write and flush and the queue age. Vendor replay storage stays unbounded and separate.

## Narrow re-review of 3dff3f95711fed05328da113174ae6f22874f7e8

- [x] F3 remainder: retain the 64-member bound during live updates; enforce initial bounds during collection; distinguish snapshot JSON from framed bytes; charge complete live frames through flush and check prospective queue bytes. Exact correction in `reviews/2026-11-28-readvise-codex-3dff3f95.md`.
- [x] F2 remainder: invalidate malformed JSON/event shape/order without partial snapshot application; generation-check async fetch/retry/admission/peer callbacks and cleanup, not only old stream bytes. Exact correction in that review. Existing fresh advise gates remain open; no further spike or pre-accept product tests requested.

- [x] Implement/test final membership/framing/client ownership rules: initial/live65th, exact framed queue boundaries and unflushed accounting, malformed JSON/shape/order atomically refused, stale asynchronous admission and peer cleanup after reconnect. Library bounds are in `roster` unit tests. The HTTP test covers join/leave within one second, hidden and narrow isolation, and the fifth slot. Parser rejection is in the room test. Browser three-participant playback remains for the code review.
- [x] Fresh narrow verification of final membership/framing and parser/async ownership reconciliation.

Acceptance: `reviews/2026-11-28-readvise-codex-0636478a.md`, exact contract `0636478add421bfb5ca9fd6141698ce66bb53024`. Contract review only; implementation tasks and PENDING disposition remain unchanged.

- [x] Fresh exact implementation re-review of `330b11dfec7b9a1368f8445ac7d6a5ccace55dca`: remaining same-lease retry callback R1 resolved. Local roster readiness accepted; independent 59 package + 23 unchanged + 4 narrow probes pass. See `reviews/2026-11-28-code-codex-330b11df.md`. Broader `.15` matrix remains separate; no closure or fold.
