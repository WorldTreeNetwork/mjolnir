# Independent blind take — add-edge-roster

Recorded before reading design/tasks/delta, at 75b6c7f4ff547e1fb7da15b466e6a0f72efc1553.
Reader: independent Codex, user-assigned review sub-agent of Grok75b6c7f4.

1. Require the full expected root and verified finite expiry; authentication alone is not subscribe authorization.
2. Enumerate only subscribe-granted canonical paths, with explicit hidden-segment exclusion even when a pattern names one literally.
3. Establish whether the pooled subscriber names paths relative to the token root before applying scope; never root twice.
4. One announcement cursor should supply both initial state and ordered deltas; define the initial sync boundary.
5. Membership is path presence, not instance identity; replacements must not emit a leave.
6. Bound initial replay, retained membership, queued changes, and serialized bytes; overflow must invalidate completeness rather than silently omit peers.
7. Atomically reserve one of four stream slots and one generation-owned pool ref, including pending dial and cancellation.
8. Expiry, drain, relay death, disconnect and blocked writes need active cleanup after headers flush; SDP delivery tickets do not model an SSE lifetime.
9. Browser fetch parsing must tolerate fragmentation and reconcile a fresh snapshot after reconnect, with generation-owned cancellation and per-peer admission before PC creation.
10. Tradeoff: fail/reconnect on overload is simpler and more truthful than an implicitly truncated live roster; no new room-management service is needed.

Evidence read: living edge-relay and relay-room-auth; accepted edge.rs/edge_http.rs/moq_session.rs (unchanged from 4bd94d1d); pinned moq 4a6f522 origin.scope/routes/announced and announcement event mapping; accepted room.js generation/admission flow.
