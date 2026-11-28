# Independent architecture review — add-edge-roster

> **ADVISE:** send-back
> **READER:** independent Codex / gpt-6-astra, user-selected other-family reader for Grok
> **SPAWN:** user-dispatched fresh review sub-agent session for Grok75b6c7f4; no launcher directory supplied
> **CONTRACT:** 75b6c7f4ff547e1fb7da15b466e6a0f72efc1553
> **DISPOSITION:** task-red; PENDING remains PENDING; no implementation acceptance

## Reviewed baseline

Read AGENTS, bd prime, root campaign and mjolnir-rurh.14, intention:advise and shared guidance. Blind Why/living specs/code take is recorded separately in `2026-11-28-blind-codex.md`, before opening design/tasks/delta. No agents spawned. No product, contract, deployment, or publication changes.

The three accepted gateway sources `edge.rs`, `edge_http.rs`, and `moq_session.rs` are byte-unchanged between 4bd94d1d and reviewed HEAD. Read current room.js admission/generation ownership too. Pinned upstream source is moq 4a6f52248 in the Cargo checkout; tracked files there are clean (only `.cargo-ok` untracked). No living webrtc-edge spec exists; relevant living authority is edge-relay and relay-room-auth.

Reviewed file hashes, before this review adds owed tasks:

- `proposal.md` SHA-256 `c88717d805d3741cb6e37d8baede523a4ca313e7b0d2b4cbaee5e1500bb99220`
- `design.md` SHA-256 `943206b4c5e8e522ab82202273bf74c1ecdc4d0833b30c065eb814faa703e52e`
- `tasks.md` SHA-256 `af08dd57e75b3386ee9394d8309cfcd616f3111817914d35f23fd59368ce3261`
- `specs/webrtc-edge/spec.md` SHA-256 `1dbb2135ee40bb8f07ea052f4ddea468fcf97f3e5300ae2b32e1d006a01ec383`

## Smallest required corrections

### R1 — Prove the actual pooled namespace, then pin lossless path filtering (preimplementation proof)

Design “Smallest mechanism” scopes the local subscriber by the full root, then strips that root again. Upstream `moq-net/src/model/origin.rs:8092` roots patterns relative to the consumer root; `announced.rs:94` explicitly returns paths relative to the listing root. More fundamentally, relay `moq-relay/src/cluster.rs:1713-1726` already scopes the server-side origin to the token root, and `connection.rs:153-157` installs those scoped handles. Accepted `moq_session.rs:149-150` asks the local subscriber for the bare broadcast suffix. This strongly indicates the edge-side origin contains session-relative names: scoping that origin by the full root can yield an empty roster. A synthetic origin populated with absolute names, as proposed, cannot validate that transport boundary.

Required: make roster-scope a preimplementation proof using the actual pooled-session namespace (or a source-faithful transport fixture), record whether its names are relative, and settle the exact single conversion into suffixes. Keep full expected-root admission and token-specific pool isolation; no string-prefix approximation. Cover full-root siblings, narrow subscribe patterns versus whole-room grants, and narrower token roots (currently `open_room`, edge.rs:1519, rejects those; preserve/document that).

`origin.rs:7854-7860` hides dot segments only *below the literal head* of patterns. A literal `alice/.hidden/**` grant can expose that segment without with_hidden. `canonical_broadcast` (edge.rs:1536) does not reject `.hidden`; it also percent-decodes input, which can rename a literal announcement (`alice/%63am` becomes `alice/cam`). Require an explicit every-segment hidden filter and identity-preserving canonical acceptance, not decoding into another broadcast. Define safe delta serialization: upstream Path validation permits control characters, while raw SSE data interpolation can turn a newline-bearing path into protocol fields. Reject such names or use a consistently escaped representation and parser. Test literal-hidden grants, percent aliases and CR/LF-bearing names. No new user management is needed.

### R2 — Specify the snapshot boundary and overflow/backpressure semantics

“Replay Present paths” does not identify when initial replay is complete, or what happens to an Absent while building it. `announced.rs:117-141` distinguishes temporarily no event from closed and offers `poll_synced` for source synchronization. Require one cursor spanning initial state and live events, applying both additions and removals before a defined sync/cutover, then delivering snapshot before subsequent ordered deltas. Do not enumerate, then subscribe, or treat a temporarily empty queue as a synchronized remote snapshot. Bound time to obtain initial state. Replacement is already handled correctly by AnnounceConsumer: Update/Restart does not leave; Absent/Offline do. Preserve that choice.

At 64 paths, a 65th path can arrive *after* HTTP 200; refusing a “new stream” no longer works. Pin termination/invalidation and fresh-snapshot recovery (or another explicit bounded, truthful policy), never silent truncation. Bound retained membership, output queue/bytes and lag; stalled transport cannot promise successful writes within one second. Distinguish scheduling an update from delivering it. Check initial allocation too: `origin.rs:7854` creates a per-cursor replay/coalescing buffer, so collecting 64 output items does not by itself bound the underlying initial replay. State which allocations are bounded by this change and how excessive initial state fails before a partial snapshot; account honestly for inherited origin storage without demanding a relay-wide redesign.

### R3 — Pin atomic admission and SSE lifetime ownership through the HTTP adapter

`admit_identity` verifies finite expiry through assess/profile (lib.rs:103-134), but accepts publish-only tokens. The contract needs an explicit roster subscribe decision: reject absent subscribe permission, or deliberately specify a filtered empty result; never use publish permission to widen visibility or require a whole-root grant that wrongly rejects narrow subscribers. Extract/use verified expiry without manufacturing a broadcast merely to call admit_broadcast.

Reserve the four-stream slot atomically including pending dial/setup, and release on every failed/cancelled admission. One generation-owned reservation must hold the extra pool ref; dropping AnnounceConsumer alone cannot decrement Edge's separate Hold.refs (edge.rs:1290). Recheck drain/expiry/current generation before committing. Cover roster-only use, coexistence with WHIP/WHEP, last-ref retirement, and stale cleanup after redial.

`edge_http.rs:commit_serialized`, DeliveryIo and serve_connection cancel pending SDP tickets; a stream does not reach body EOF until its lifetime ends, and committed SDP tickets are intentionally removed at flush. Pin separate SSE cancellation that stays active after headers/heartbeat flush and wakes a blocked write/flush on expiry, drain, relay death, or cancellation. A body-only timer can stop being polled under backpressure. Define half-close behavior and bounded cleanup for disconnect/stalled clients; the 15-second heartbeat is not itself a write deadline. Prove through this actual HTTP/1 adapter with held writes/flushes after successful headers, concurrent fifth admission, and surviving sibling media ref. No SDP ticket reuse.

### R4 — Complete the browser/wire contract for the already-listed client task

Pin no-store for authenticated roster responses and retain explicit-origin CORS with authorization/x-mjolnir-root; update/test advertised methods for GET (currently POST,DELETE,OPTIONS at edge.rs:1485). Define successful status/content type, snapshot JSON versus delta encoding, and refusal handling without reflecting/logging bearer data.

The task currently says only “fetch”. Specify incremental UTF-8/SSE parsing across arbitrary chunks and CRLF, comment heartbeats, bounded frame buffering, and malformed/ended-stream behavior. Reconnect must reconcile from a fresh authoritative snapshot, with bounded retry and expiry cutoff; a disconnected/overflowed roster cannot remain represented as current. Own fetch, readers and retries in the accepted page generation; late old-generation events cannot create peers or tear down new ones. Each newly discovered peer still requires `/admit` subscribe success before PeerConnection creation. Test fragmented frames, snapshot/removal/reconnect reconciliation, stale-generation callbacks and denied peers. Keep existing invitation paths and no new roster management UI.

## Validation and readiness

Source review only: no cargo build, runtime integration test, Framework job or browser run was performed by this reader. The baseline diff was empty for the three accepted gateway sources. Upstream source tests document replacement continuity and scoped relative names; they were read, not executed. Supplemental evidence received after the initial verdict: spike commit `8759b6e7c28af6df39202827bc4429eaea6a6416`, `spikes/finding.md` and `spikes/roster-scope/src/main.rs`, was read and incorporated below. Its files remain unchanged.

The source-scope question is a preimplementation proof obligation, not an alleged landed roster bug: no roster route exists. R2–R4 are missing contract decisions/acceptance criteria, not code findings. The chosen pooled SSE architecture remains appropriate.

Next executable slice: complete the bounded namespace proof in R1, amend design/delta with R1–R4 decisions and focused tests, then obtain fresh independent advise on the reconciled hash. Fresh gate stays unchecked. No fold/close/deploy.

## Supplemental spike evidence — 8759b6e7

The submitted local run reports PASS for idle, visible/hidden/sibling filtering, explicit with_hidden exposure, sibling scope, replacement continuity and last-instance absence. I inspected its source and recorded output; I did not rerun it (the local target/debug binary is absent), and started no build or Framework job.

This discharges the generic `scope(full_root, **).announced()` suffix-shape hypothesis and confirms the chosen replacement semantics. Use the returned prefix directly as the suffix in that setup; stripping the full root again is wrong. R1 does **not** ask to repeat these synthetic-origin checks.

The remaining R1 proof is the actual pooled-session namespace: the spike inserts full absolute names directly into a local producer, while the edge receives the relay's root-scoped wire announcements into a local producer. It does not exercise `moq_session::dial`. The spike also uses Pattern::all exclusively; it does not disprove the documented literal-head exception for `alice/.hidden/**`. These are narrower outstanding checks, alongside lossless canonicalization and safe SSE serialization. R2–R4 and the send-back remain unchanged. Reviewed contract hashes above are unchanged by the spike.
