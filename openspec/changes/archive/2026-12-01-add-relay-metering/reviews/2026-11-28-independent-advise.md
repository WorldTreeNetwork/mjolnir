# Independent architecture review — ADR 0021

> **ADVISE:** send-back
> **READER:** Codex / gpt-6-astra, independent reader requested by parent
> **REVIEWED:** `5a9653cc2ab46fdd099757c9727f8b426957e6dc`
> **DECISION:** Contract is not implementation-ready; exact hooks remain unproved.

Read AGENTS, `bd prime`, `mjolnir-rurh.4`, proposal Why, living `relay-room-auth` and `edge-relay`, and actual pinned source before design/tasks. No matching metering entry in `docs/LEARNINGS.md`. This review changes no product, deployment, roster, author task list, or disposition banner. The parent is concurrently reconciling the contract; this verdict does not claim to review later changes.

## Exact coverage

At review, the six contract files were byte-identical to the reviewed commit, despite workspace HEAD being `cc9981af43f9d40bb7d311ed537363582eb89923`. Git blob IDs:

| File under change unless stated | Blob |
|---|---|
| proposal.md | `d43592fe53c822fd5b3c5f3e1d16bf6630f311e0` |
| design.md | `7ef169264135578b4d9fc3563580e67f0ddad8c7` |
| tasks.md | `96010b6608ffe6d9fd7b0bdf69f33bd681dc0178` |
| spikes/stats-hooks.md | `acf0a8ac6a2763e580d6912c9984894fb85f0a72` |
| specs/relay-metering/spec.md | `5e158623de6ffbf5ee4d4460b70c57dc0b4a7fdc` |
| docs/decisions/0021-relay-metering.md | `38ce2754ebb286074c628eb60aaabdb83fc7010b` |

Source checkout verified at `4a6f522483168ace392718d68b58a402533c897d`, with no tracked source modifications. References below to `rs/` are relative to that moq checkout. Only `spikes/stats-hooks.md` was available; no subsequent executable feasibility spike was present when checked. No build or load test was run for this document review.

## Independent concerns, before comparison

1. Bind quota identity to the verified root, preserving existing authentication order.
2. Distinguish a connected session, a subscribing session, and a track subscription.
3. Own admission reservations until setup fails or the connection actually ends.
4. Prove both transports can observe the same lifecycle and payload boundaries.
5. Separate delivered-byte accounting from pre-delivery bandwidth reservations.
6. Preserve publisher ingress once and subscriber egress once per relay reader.
7. Bound owner state as well as room/path state without reconnect reset bypass.
8. Make refill units, overflow, cancellation, and reload generations explicit.
9. Provide an inspectable cumulative counter surface with a restart identity.
10. Prefer a small explicit upstream hook over claiming inaccessible callbacks; no distributed quota service is needed.

## Required corrections and proofs

### R1 — blocking: no demonstrated registry-free payload or pull hook

The spike proves terminology, not API feasibility. `rs/moq-net/src/stats.rs:1467–1539` keeps Session internals and SessionTraffic private; `Scope`, `Meter`, `Delivery`, and subscription guard machinery are crate-private. Public `with_stats` takes this concrete stats context, not an application callback. `Scope::meter` at 2048 ties session traffic to resolved broadcast counters; excluding every broadcast does not leave a usable owner-only payload meter. `Bill::deliver` is a way to feed accounting, not to observe or intercept it.

Actual ingress is chunk accounting in `rs/moq-net/src/model/frame.rs:1374–1382`. Egress is `coding/writer.rs:360–427` and `stats.rs:1893–1955`: offsets may settle multiple frames or partial payload, and reset/lost bytes are not delivered bytes. An application read of a frame is not that acknowledgement event. `stats.rs:2079–2153` tracks subscriptions internally and viewers per broadcast, not one first/last subscription transition across a session's broadcasts. Fetches and datagrams have distinct paths in the stats contract and cannot silently bypass an owner payload limit.

Minimum before acceptance: identify and compile against the exact reachable hook signatures for ingress, delivered egress, cancellable first/last subscribe, and session-local abort, without attaching Registry. Exercise a small fixture covering two tracks and two broadcasts on one session, partial cancellation then final cancellation, two reader sessions, and peer close. State whether one-shot fetch/datagram demand counts as a pull, and cover its payload. If this requires a moq change, propose its narrow scope and pin explicitly; the present claim that only local relay code suffices is unsupported. A hypothetical hook or reimplemented accounting on a parallel model reader is insufficient.

The spike's Registry discussion also needs precision: `stats.rs:110–117` says periodic `report` prunes unreferenced broadcast entries; snapshot alone does not. That does not solve live high cardinality or provide the missing interception hooks, and is not a request to enable Registry.

### R2 — high: admission and cancellation ownership across transports

`native/mjolnir_relay/src/lib.rs:158–203` answers WebTransport admissions with a fixed lease; it does not retain the resulting session or a lifetime guard. Actual setup and driver ownership is in upstream `moq-relay/src/connection.rs:129–180` and supervision. Iroh locally owns setup and run in `iroh_sessions.rs:92–177`, but its policy result currently supplies grants/expiry, not an owner reservation guard. A counter increment in either decider alone cannot establish exactly-once release.

Show the concrete owner of each reservation and its transfer to the live session, including failure after reserve, handshake timeout, expiry, peer close, drain, and cancellation before acceptance. Show how an over-limit subscribe alone is rejected while the publisher stays alive. Test simultaneous first subscribes, last cancellation racing a new subscribe, and rejected setup on both WT and Iroh. Close only the offending session; do not abort a shared origin or another tenant's pooled connection.

### R3 — high: one-frame overshoot and arithmetic are not established

The design's `rate * elapsed` has incompatible units with bytes unless normalized. Define capacity as checked `floor(bps * burst_ms / 8000)` bytes (or equivalent exact fixed-point accounting), monotonic refill with retained fractional credit, numeric maxima, overflow behavior, and rejection of zero/too-small effective capacity. Serialize reserve/debit/refill across an owner's concurrent sessions.

An acknowledgement callback can arrive after many frames have been queued. Closing after a negative balance does not establish a global one-frame excess bound, particularly across concurrent sessions. Specify pre-delivery reservations separately from settled delivered-byte totals, including rollback of discarded payload, or replace the overshoot claim with the actual proven bound. Define handling of a frame larger than bucket capacity. Account every payload actually accepted/delivered, even during closure; neither inflate the bill with attempted/discarded bytes nor drop late acknowledgements. Test concurrent bursts and a second unaffected tenant. A normal known-N transfer without closure should yield exact N ingress and one N egress per relay reader; N already includes every frame the fixture wrote, so “N plus one” is not an unexplained accuracy allowance.

### R4 — high: fixed fields do not bound owner cardinality

Both relay owner map and controller mint buckets can grow without limit. Specify hard owner-entry capacity, bounded retention, and refusal when no safe slot is available. Never evict live reservations, session guards, or a non-refilled quota in a way that grants fresh burst credit on reconnect. Explain how cumulative totals survive eviction, or explicitly segment/export them before removal; “reset only on process restart” conflicts with dropping owner totals.

Room breakout cleanup is internally stuck: admission never exceeds the cap, yet cleanup only removes closed rooms when over cap. Define replacement of an inactive room when full, stable accounting segments for reuse, and exactly what `rooms_collapsed` measures. Distinct rejected roots cannot be counted exactly without remembering them; choose a bounded observable definition. No track/path/jti map should return through a side channel.

### R5 — high: mint reservation and failure work

Keep insertion after owner resolution and before `key_mode/load_key` (`mint.ex:9–27`), and specify where limits-config errors join the existing refusal order. Reserve atomically before key/sign work, commit on signature success, and release on every failure or process exit without refunding twice or increasing capacity after a concurrent refill. A check followed by signing and only then debit is racy.

“Failed mint does not consume” must not allow unlimited expensive attempts against a broken signer. Define a separate bounded attempt/concurrency or failure-backoff guard, with explicit HTTP outcomes and ordering, while retaining the successful-mint quota semantics. Prove concurrency, key-read failure, signing failure, cancellation, and recovery. This can be a modest local controller process; no external quota service is required.

### R6 — high: env watching and reload are new behavior

`native/mjolnir_relay/src/main.rs:31–63` reads process env at startup. Its watchers at 306 onward watch keys and certificates, not relay.env. The mint does read relay.env per call. Correct the assertion that the relay “already watches” the env file.

Choose startup-only limits or explicitly add a validated atomic file loader/watch with bounded detection time. Define malformed/missing/zero config, valid-to-invalid replacement, recovery, rate reduction, and flag transitions for existing sessions as well as new work. Specify preservation/clamping of quota residue across changes so reload cannot reset an owner's budget. Existing sessions need an explicit last-valid-policy or close rule when new admissions fail closed; this must not accidentally behave like host-wide emergency revocation. No deployment change is required to settle this contract.

### R7 — medium: counter storage is not an export

The bead requires bytes recorded; the draft offers private cumulative fields plus refusal logs. Specify one bounded inspectable export: e.g. periodic structured cumulative snapshots and a final lifecycle snapshot, with process/account generation, units, truncation/collapse signals, and export-failure behavior. Identify how the fixture reads these totals and how they remain attributable when rows are retired. Keep credentials, raw query strings, JWTs, and signing material out of the new events. Typed log may carry bounded snapshots, not per-byte events. No monitoring stack or durable billing ledger is required; restart resets must remain explicit.

## Decisions already supplied by parent

Use disabled-by-default trial settings: mint 120/minute with burst 120; 64 sessions; 48 pull sessions; ingress 32,000,000 bit/s; egress 64,000,000 bit/s; burst 2,000 ms; 64 room breakouts. The directional burst capacities are 8,000,000 and 16,000,000 bytes. These are reversible policy choices, not measured machine capacity or a production service promise. The chosen overage behavior is close the session causing overdraw, not merely refuse new work. Reconcile the proposal, design, delta, ADR and parent task markers accordingly; no further human choice is needed for these values.

Canonical owner aggregation, protected/open sibling sharing, keeping the WHIP rail, and counting only the relay side of the edge connection are sound. A pooled connection counts as one relay session/pull even if several edge consumers use it; do not present that as end-viewer accounting. For separate relay reader sessions, bill each subscriber owner's delivered egress and the publisher owner's ingress once.

## Handoff

R1–R7 are the minimum owed work for author reconciliation and feasibility proof, tracked by this review and a comment on `mjolnir-rurh.4`. I deliberately leave concurrently authored `tasks.md` untouched per the parent write-set. The author should integrate the owed work there and request a fresh review of the resulting exact hash. This review neither closes `.4` nor authorizes implementation, fold, or deploy. A later spike or revised contract has no verdict from this reader until actually read.
