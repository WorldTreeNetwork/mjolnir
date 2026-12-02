# webrtc-edge

What is built. Folded from
[`add-edge-roster`](../../changes/archive/2026-12-01-add-edge-roster/proposal.md)
on 2026-12-01 (node `mjolnir-rurh.14`). Contract accepted at `0636478a`
([review](../../changes/archive/2026-12-01-add-edge-roster/reviews/2026-11-28-readvise-codex-0636478a.md),
recorded in `87911b26`). Server and client repairs with three-browser
evidence at `fb9f7367`
([review](../../changes/archive/2026-12-01-add-edge-roster/reviews/2026-11-28-code-codex-fb9f7367.md)); final client
retry guard at `330b11df` accepted in
[review](../../changes/archive/2026-12-01-add-edge-roster/reviews/2026-11-28-code-codex-330b11df.md) (recorded in
`4d346b56`). Steer decisions: archived
[`steer.md`](../../changes/archive/2026-12-01-add-edge-roster/steer.md). Spikes: archived
[`spikes/finding.md`](../../changes/archive/2026-12-01-add-edge-roster/spikes/finding.md). Edge admission decision:
ADR [`0020`](../../../docs/decisions/0020-webrtc-edge.md). Relay
contract: [`edge-relay`](../edge-relay/spec.md). Tokens and roots:
[`relay-room-auth`](../relay-room-auth/spec.md).

**Local roster readiness only. Not deployed and not enabled.** This fold
carries the accepted roster capability and nothing else. No deployment,
operator enablement, or upstream publication is claimed or authorized.

Notes on this fold:

- **Partial capability.** This living spec holds only the roster
  requirements. The edge itself (`admit_identity`, WHIP, WHEP,
  `/admit`, the pooled relay session) is contracted by the still-active
  change `add-webrtc-edge` (`mjolnir-rurh.13`), which has not folded.
  Its requirements land here when it folds.
- **Separate gates, not claimed here.** Safari, independent networks,
  eight PeerConnections, deployment, the `.15` room-client matrix, and
  the same-owner open/protected isolation row (`mjolnir-rurh.11.1`)
  keep their own gates. The three-browser run at `fb9f7367` is local
  Brave/Chromium-class evidence, not that matrix.
- **Lite-06 restart.** A same-path replacement on the moq-lite-06 wire is
  `absent` then `present` (churn), per the archived steer of
  2026-11-28. Local multi-instance coalescing is a separate, historical
  proof.
- **Vendor replay buffer.** The moq-net origin replay buffer stays
  unbounded and is not capped by the limits below.
- Local tests: `native/mjolnir_relay` (`roster` unit tests,
  `tests/roster_http.rs`, `tests/roster_bounds.rs`, ignored
  `tests/roster_browse.rs`) and `native/mjolnir_room/test/room.test.js`.

## Requirements

### Requirement: Authorized roster stream

The edge SHALL expose `GET /roster` for an open-room token. The request SHALL carry the same bearer and `x-mjolnir-root` as media admission. The edge SHALL accept it only when `admit_identity` accepts that pair, the root is the token's full grant root, the token's subscribe patterns overlap that root, and the pooled session negotiated `moq-lite-05` or `moq-lite-06`. The response SHALL be status 200, `content-type: text/event-stream; charset=utf-8`, and `cache-control: no-store`. The edge SHALL reflect `Origin` only when it is on the existing explicit allowlist, SHALL include `GET` in `access-control-allow-methods`, and SHALL NOT send `*`. The edge SHALL read one `AnnounceConsumer` from the token's existing pooled subscriber origin and SHALL NOT open a second relay connection or scope that origin by the full grant root again. The edge SHALL write status 200 only after that cursor's `poll_synced` is ready, the cursor is not closed, and the token, relay session, and generation still match. Sync SHALL mean the immediate peer, not upstream convergence.

#### Scenario: Snapshot and a change within one second

- GIVEN a token whose root is `t/<owner>/~open/r1` and an accepted roster stream
- WHEN `alice/cam` is announced under that root and later withdrawn
- THEN the stream has already sent `event: snapshot` with a JSON array of canonical suffixes
- AND it sends `event: present` with data `alice/cam` and then `event: absent` with data `alice/cam`
- AND the snapshot is written only after `poll_synced` on that same open cursor
- AND an `Absent` or `Offline` observed before that sync is applied to the snapshot
- AND the edge enqueues each of those two later changes within one second of observing it while the stream can accept another frame
- AND `data` values are JSON text

#### Scenario: No snapshot without an open synced cursor

- GIVEN the initial set is still incomplete one second after the cursor is opened, or the cursor is closed, or the relay session is dead, or the token is expired, or the generation is stale
- WHEN the edge would otherwise write the snapshot
- THEN it sends no snapshot and no status 200
- AND a ready `poll_synced` on a closed cursor does not authorize one

#### Scenario: Another root, a dot segment, and an alias are absent

- GIVEN the same stream
- WHEN a broadcast is announced under a different root, or any segment starts with `.` including a grant whose literal head is `alice/.hidden/**`, or the announced suffix contains `%` or a control character
- THEN the stream does not list that path in the snapshot or in a later event
- AND the edge does not percent-decode the suffix before that decision
- AND `alice/cam.main` and a suffix of valid UTF-8 that is not a hidden segment remain eligible when the full path is within 4096 bytes and 32 segments

#### Scenario: A narrow subscribe grant lists only its paths

- GIVEN a token whose root is the full open room and whose subscribe pattern is `alice/**`
- WHEN `alice/cam` and `bob/cam` are both announced
- THEN the snapshot lists `alice/cam` and does not list `bob/cam`

#### Scenario: A local cursor coalesces instances

- GIVEN a local origin cursor that keeps one suffix present across instances
- WHEN that cursor reports the suffix still present
- THEN the roster set does not gain an `absent` from the coalescing itself

#### Scenario: A lite-06 wire restart is absent then present

- GIVEN `alice/cam` is present on an accepted roster stream and `bob/cam` is a live sibling the narrow grant does not list
- WHEN moq-lite-06 delivers `RouteKind::Restart` for `alice/cam` (`absent` then `present` for that same suffix), including while the previous route was still announced
- THEN the stream forwards that `absent` and the following `present`
- AND the client may drop and re-admit that roster-owned path, recovering on the new `present` in the current generation
- AND this is churn, not seamless continuity
- AND the sibling publisher's own session stays up
- AND a synthetic local-cursor run that records no leave is not this proof

#### Scenario: Refusal and cleanup

- GIVEN a missing bearer, a root that does not equal the grant, a non-open root, a token with no subscribe overlap, a drained edge, an expired token, or a fifth roster stream for that token including one that has not written headers yet
- WHEN a client requests `GET /roster`
- THEN the edge refuses with the same status it uses for that admission or capacity failure
- AND an accepted stream ends when the token expires, the edge drains, the pooled relay session dies, or the client disconnects
- AND underlying TCP read EOF ends the stream
- AND completion of the empty GET body does not end the stream
- AND a frame still unflushed five seconds after it was enqueued ends the stream
- AND that five seconds is not restarted by a partial write
- AND the roster generation releases its pool ref and its stream slot exactly once
- AND a media session on the same pool is still running

#### Scenario: Overflow before and after the status line

- GIVEN the initial set would contain 65 paths, or its JSON would exceed 512 KiB
- WHEN the edge has not yet written status 200
- THEN it refuses with no snapshot
- GIVEN an accepted stream
- WHEN a later frame would exceed 8194 bytes of JSON, or retaining it would exceed 32 live frames or 262144 bytes including full SSE framing and the unflushed live frame
- THEN that frame is not enqueued
- AND the edge writes `event: reset` only if that write is immediately writable
- AND the stream then ends without another five-second wait
- AND the snapshot already in flight is not counted as one of those 32 frames

#### Scenario: The client replaces a stale roster

- GIVEN the room client has applied a snapshot
- WHEN the stream resets, the response is not 200, the read returns EOF or an error, or a UTF-8 frame is truncated
- THEN that generation's set is not current, immediately
- AND that generation's later bytes are ignored
- AND a reconnect applies nothing until a new snapshot
- AND that snapshot removes a suffix the previous snapshot had
- AND a peer connection created by this roster generation is closed when its suffix is gone
- AND a peer connection created from an invitation stays up
- AND the client calls `/admit` for a suffix before it creates a peer connection for that suffix

### Requirement: Bounded membership and framed output
The edge SHALL enforce 64 retained paths during both initial collection and live updates, before inserting the overflowing addition. Initial overflow SHALL refuse before 200; live overflow SHALL invalidate and end without truncation. Snapshot JSON SHALL be bounded to 524288 bytes plus at most 27 SSE framing bytes. Live retained frame accounting SHALL include queued and dequeued-but-unflushed frames and complete framing bytes until successful flush or cancellation.

### Requirement: Validated frames and generation-owned asynchronous work
The client SHALL validate complete JSON and event shape/order before mutation, including unique eligible snapshot strings, at most 64 members, and one eligible string per delta. Unknown/malformed events, duplicate initial snapshots and deltas before snapshot SHALL invalidate without partial application. Every fetch/retry/admission/peer callback and cleanup SHALL check its owning room and roster generation/attempt. Old work SHALL NOT create or close replacement peers; invitation-owned peers SHALL survive roster invalidation. Reconnect SHALL begin with a fresh authoritative snapshot and reconcile removals.
