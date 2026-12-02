# relay-metering

What is built. Folded from
[`add-relay-metering`](../../changes/archive/2026-12-01-add-relay-metering/proposal.md)
on 2026-12-01 (node `mjolnir-rurh.4`). Decisions: ADR
[`0021`](../../../docs/decisions/0021-relay-metering.md). Design:
archived [`design.md`](../../changes/archive/2026-12-01-add-relay-metering/design.md). Relay contract:
[`edge-relay`](../edge-relay/spec.md). Tokens and owner roots:
[`relay-room-auth`](../relay-room-auth/spec.md). Operator notes:
[`docs/runbooks/edge-relay.md`](../../../docs/runbooks/edge-relay.md)
("Quota snapshots"). Local product gate accepted at `c9addc9f` (tests
`5700a620`):
[review](../../changes/archive/2026-12-01-add-relay-metering/reviews/reviewc9addc9f-full-product-gate.md);
row-by-row evidence in the archived
[`final-status.md`](../../changes/archive/2026-12-01-add-relay-metering/final-status.md).

**Not deployed and not enabled.** This spec describes code that ships
default off. No deployment, no operator enablement, and no upstream
publication is claimed or authorized by this fold. Turning limits on is a
separate operator decision.

Notes on this fold:

- **Phases.** "The flag" below is `MJOLNIR_RELAY_LIMITS=true` together
  with `MJOLNIR_RELAY_LIMITS_PHASE`. Phase `owner_book` is the full
  contract in this spec: mint gates, sessions on both transports, pulls,
  payload buckets, and both exports. Phase `mint_iroh` is partial: mint
  gates and the Iroh session cap only. It does not admit WebTransport
  sessions, pulls, or bytes, and writes no export. `true` without a
  recognised phase refuses new work (fail closed); it is not a third
  phase.
- **Generation and identity.** The relay records a new
  `process_generation` on each start (persisted under its state
  directory) and that generation is its snapshot identity. The mint's
  persisted generation is an ordering hint only; its identity is
  `(process_nonce, snapshot_id)` in format 2. If either process cannot
  read or write its generation record safely, or the mint cannot draw its
  nonce, it keeps enforcing and exports nothing.
- **Bounded debt.** The carry's conservation is
  `reserved = settled + terminally_released + live_outstanding + parked_debt`;
  "outstanding" in the payload requirement covers both live and parked
  amounts. Live receipts are at most 128 and 8_000_000 bytes per owner and
  8_192 and 67_108_864 bytes per process; parked aggregates use the same
  per-owner caps and 8_192 / 268_435_456 process-wide. Checked overflow
  refuses new reserves. Restart rejects the old generation and does not
  refund it (ADR 0021, "Carry preparation").
- **Export lines.** Each batch is emitted as JSON lines of at most 32 KiB
  (one journal entry each), inside the 4 MiB batch bound. Backpressure
  keeps the two newest pending snapshots and counts the dropped one in
  `export_failures`. Delivery is best effort, not a ledger.
- **Where the hook lives.** Payload, pull, and WebTransport admission rely
  on an in-repo runtime patch over public moq pin
  `4a6f522483168ace392718d68b58a402533c897d` (tree `205fc771`), carried
  at `native/mjolnir_relay/carry/` and gated by `moq-carry.sh`. The
  wire-order rows (info order, same-session retry, datagram demand) are
  proved by the accepted carry tests, not by the relay's own suite.
- **Tolerance.** The measured-transfer row is exact (tolerance 0) on
  loopback on both transports. That is not a real-network measurement.
- **Retained limits** (from the accepted reviews): the mint runs one
  exporter per quota on one node; a stuck export holder disables that
  export class until it returns (minting is unaffected); mint stdout is
  shared with Logger; the mint's per-call `relay.env` read is not bounded
  against a filesystem stall; nonce uniqueness is probabilistic; relay
  logging and export are best effort.
- **WHIP rail.** The per-WHIP-publisher ingest rail stays
  `INGEST_CAP_BPS` (2_500_000 bit/s) in every phase. It is a safety
  rail for one publisher, not a tenant quota.
- **Open diagnostics, nonblocking:** `mjolnir-rurh.4.15` (one historical
  mint worst-case build failure, cause unidentified) and `mjolnir-6d1y`
  (unrelated `PublishedPortsTest` registry-count flake).

## Requirements

### Requirement: Limits are off until the flag is set
`MJOLNIR_RELAY_LIMITS` SHALL default to off when the variable is unset or not the exact string `true`. While off, the mint SHALL NOT rate-limit, and the relay SHALL NOT enforce a tenant session, pull, or payload cap. The existing per-publisher WHIP ingest cap SHALL stay in force either way.

Relay limits SHALL be read from the process environment at startup and SHALL stay immutable for that process. The relay SHALL NOT watch `relay.env` for them. The mint MAY re-read `/etc/mjolnir-relay/relay.env` on each call and SHALL validate the same names. That read SHALL NOT reset an owner's residue to a full burst.

When the flag is `true`, `MJOLNIR_RELAY_MINT_PER_MIN`, `MJOLNIR_RELAY_MAX_SESSIONS`, `MJOLNIR_RELAY_MAX_PULLS`, `MJOLNIR_RELAY_INGRESS_BPS`, `MJOLNIR_RELAY_EGRESS_BPS`, `MJOLNIR_RELAY_BURST_MS`, `MJOLNIR_RELAY_ROOM_BREAKOUT`, `MJOLNIR_RELAY_MAX_OWNERS`, and `MJOLNIR_RELAY_MINT_INFLIGHT` SHALL each be a positive integer whose burst capacity `floor(bps * burst_ms / 8000)` is at least 1 and does not overflow. A missing, zero, or unparsable value SHALL refuse new mints with 503 `relay_unavailable` and SHALL refuse new relay sessions. It SHALL NOT treat that dimension as unlimited and SHALL NOT revoke sessions admitted under a previous good process as if it were emergency key revoke.

Trial values, disabled by default: success mint 120 per minute burst 120, failure attempts 60 per minute burst 10, sessions 64, pulls 48, ingress 32_000_000 bit/s, egress 64_000_000 bit/s, burst 2000 ms, room breakout 64, owner rows 4096, mint in-flight 4 per owner and 32 process-wide. Burst capacity at those rates is 8_000_000 ingress bytes and 16_000_000 egress bytes. `MJOLNIR_RELAY_MINT_FAIL_PER_MIN` and `MJOLNIR_RELAY_MINT_FAIL_BURST` and `MJOLNIR_RELAY_MINT_INFLIGHT_GLOBAL` join the required positive integers when the flag is on.

#### Scenario: Flag off
- GIVEN `MJOLNIR_RELAY_LIMITS` unset
- WHEN an owner mints twice in the same second and joins a session
- THEN both mints follow today's mint rules and the session is admitted under today's relay rules

#### Scenario: Flag on with a missing number
- GIVEN `MJOLNIR_RELAY_LIMITS=true` and no `MJOLNIR_RELAY_MAX_SESSIONS`
- WHEN any owner connects
- THEN the new session is refused
- AND a mint is 503 `relay_unavailable` and signs nothing

#### Scenario: Mint env rewrite does not refill a spent bucket
- GIVEN the flag on and owner A's mint residue at 0
- WHEN the next mint call reads a valid env that still names the same rate
- THEN A is still 429 `mint_limited` until refill credit accrues
- AND the residue is not set back to the burst

### Requirement: The tenant is the verified owner
The mint owner SHALL be `Mjolnir.Deploy.Owner.mint_owner/1` of the caller `sub`. The relay owner SHALL be the owner segment of the root `assess` verified. The relay SHALL NOT read `x-owner-id` or a body owner. Open roots `t/<owner>/~open/<room>` and protected roots `t/<owner>/<room>` SHALL share that owner's mint, session, pull, and payload budgets. A room breakout MAY remember the full root. The quota SHALL be the sum.

A pooled relay connection SHALL count as one session and at most one pull. Separate relay reader sessions SHALL bill each subscriber owner's delivered egress and SHALL bill the publisher owner's ingress once.

#### Scenario: Sibling rooms do not evade
- GIVEN limits on and owner A already at the session cap in protected room `standup`
- WHEN A presents a valid token for `t/<A>/~open/standup`
- THEN the new session is refused with `tenant_limited`
- AND owner B, under the cap, is still admitted

#### Scenario: Header is not the tenant
- GIVEN a caller whose `sub` resolves to owner A
- WHEN they mint with `x-owner-id` of owner B
- THEN the mint bucket charged is A's
- AND no token rooted at B is signed

### Requirement: The mint reserves before it reads the key
With limits on, after the owner is resolved and before `key_mode` or `load_key`, the mint SHALL validate limits configuration. It SHALL then apply three separate gates: the success bucket of `MJOLNIR_RELAY_MINT_PER_MIN` per minute, the failure-attempt bucket of `MJOLNIR_RELAY_MINT_FAIL_PER_MIN` per minute with burst `MJOLNIR_RELAY_MINT_FAIL_BURST`, and in-flight capacity of `MJOLNIR_RELAY_MINT_INFLIGHT` per owner and `MJOLNIR_RELAY_MINT_INFLIGHT_GLOBAL` process-wide. Open and protected mints SHALL share the owner. A success-bucket refusal SHALL be 429 `mint_limited` and SHALL NOT reserve an attempt or an in-flight slot. An attempt-bucket refusal SHALL be 429 `mint_attempt_limited` and SHALL NOT reserve a success token. An in-flight refusal SHALL be 503 `mint_busy` and SHALL NOT reserve either bucket. The success token and the in-flight slot SHALL be taken in one step so a busy refusal does not reserve and refund. Both budgets and both in-flight slots are acquired atomically before key work.

A successful signature SHALL leave the success token spent, SHALL refund the attempt reservation once, clamped to its current capacity, and SHALL decrement in-flight once. Key-read failure, signing failure, and cancellation SHALL leave the attempt spent, release the success token once, and decrement in-flight once. A second release of the same attempt SHALL NOT increase residue. A monitored guard SHALL release in-flight work on caller death, not only on a normal return. Flag off SHALL keep retained rows. Flag on SHALL NOT grant a fresh burst over a retained row. A rate change SHALL refill at the old rate up to the transition, clamp residue to the new capacity, keep outstanding reservations, and accrue later at the new rate. An earlier 400, 403, or 503 from today's mint order, before owner resolution, SHALL still win and SHALL NOT reserve.

#### Scenario: Over the mint rate
- GIVEN a bucket of one per minute and a successful mint this minute
- WHEN the same owner mints again before the refill
- THEN the response is 429 `mint_limited`
- AND the key is not used

#### Scenario: Signing failure returns the token once
- GIVEN residue of one and a signer that fails
- WHEN the owner mints
- THEN the response is not a token
- AND residue is one again
- AND a second observation of that failure does not make residue two

#### Scenario: A broken signer cannot stampede
- GIVEN `MJOLNIR_RELAY_MINT_INFLIGHT` is 4 and four sign attempts are in flight
- WHEN a fifth attempt arrives
- THEN the response is 503 `mint_busy`
- AND no fifth key read starts

#### Scenario: Another owner still mints
- GIVEN owner A is mint-limited
- WHEN owner B mints once
- THEN B receives a token rooted at B

### Requirement: Session reservations have one owner
A session SHALL be one admitted WebTransport or Iroh connection on the relay, including the connection the edge dials with a participant token. The relay SHALL take the session count inside a guard that the live session owner releases exactly once, on failure after the reserve, handshake timeout after the reserve, expiry, peer close, drain, and cancellation of an accepted session. WebTransport SHALL reserve at the verified-grant setup boundary before SETUP OK and transfer its owned guard into supervision, not count in `spawn_web_decider` or wait until supervision begins. Iroh SHALL hold it across `run`. A connection that fails before acceptance SHALL NOT take a slot.

The new connection SHALL be refused with `tenant_limited` when the count would exceed `MJOLNIR_RELAY_MAX_SESSIONS`. Connections already admitted SHALL stay up. Closing one session SHALL NOT abort a shared origin or another tenant's connection.

A pull SHALL be one relay session holding any admitted active wire SUBSCRIBE or in-flight FETCH, including an independent datagram subscription and a coalesced fetch. A lite-06 SUBSCRIBE that carries same-name groups and datagrams SHALL count once. A passive cached or local consumer with no active wire demand SHALL NOT extend the pull. Ending the last admitted subscribe SHALL NOT free the pull while a fetch from that session remains, and the reverse SHALL also hold. The last admitted operation SHALL release the slot exactly once.

"Exposed" SHALL mean an admitted relay serving operation and every payload handoff of that operation. Admission SHALL precede both. A pending client-local Subscriber and immutable TRACK_INFO SHALL NOT be a positive admission acknowledgement and MAY exist before refusal is observed. Track metadata access SHALL remain under the existing authorization rules.

Refusal of one request SHALL be terminal Unauthorized before that request delivers any new payload. The refusal SHALL NOT close the connection, SHALL NOT poison an unrelated info query or another owner, and SHALL NOT be propagated by a session-wide generation. A later explicit attempt on the same still-open session SHALL be able to succeed after capacity returns. Cached bytes from earlier admitted work SHALL stay distinct from new bytes of a refused request. A datagram producer insert SHALL NOT by itself be a pull. An independently active datagram wire demand SHALL hold the session pull until that demand ends. WebTransport session admission SHALL be a fallible context carried from the verified grant into supervision, reserved before SETUP OK, and released once by a `Drop` guard. One `on_end` callback SHALL NOT be the reservation. Pending setup SHALL consume a session slot. The published lite-06 messages SHALL stay unchanged. No proprietary field is added to them.

The session pull gate SHALL retain Admitting through successful begin and completion of the true edge before exposing Held or a guard. Contention during Admitting or Releasing SHALL refuse the request immediately without waiters or automatic retries. False begin SHALL not invoke end or edge callbacks. A successful provisional reservation abandoned before handoff SHALL be compensated exactly once, with paired true/false edges, before Idle. Last release SHALL complete end and the false edge before Idle. Callbacks SHALL be bounded, non-reentrant and non-unwinding, invoked outside session and model locks; their internal owner quota lock SHALL be released before reacquiring the session lock. A callback-contract violation SHALL poison the gate and close that session without publishing reusable Idle or repeating uncertain callbacks; unconfirmed reservations SHALL remain charged until process restart. Live-operation arithmetic SHALL fail closed on overflow or underflow.

The edge SHALL NOT add a second session count or a second byte count for that same relay connection.

#### Scenario: Fifth session of a capped tenant
- GIVEN `MJOLNIR_RELAY_MAX_SESSIONS` is 4 and owner A has 4 live sessions
- WHEN A opens another connection with a valid token
- THEN that connection is refused with `tenant_limited`
- AND the four existing sessions remain
- AND owner B's new session is admitted

#### Scenario: Pull cap does not drop the publisher
- GIVEN owner A is at the pull cap
- WHEN a new subscribe from A arrives on a session that is not already a pull
- THEN that request ends with terminal Unauthorized before any new payload from it
- AND the connection stays up
- AND A's publish session stays connected
- AND an unrelated pending info query on that session still completes
- AND owner B's subscribe is admitted

#### Scenario: Info order and cached info
- GIVEN owner A is at the pull cap and the track's TRACK_INFO is already cached
- WHEN the refused subscribe is resumed after TRACK_INFO-before-refusal, refusal-before-info, and cached-info-before-attempt
- THEN each schedule reports terminal Unauthorized
- AND the refused request delivers no new payload and takes no extra pull
- AND a local pending Subscriber is not treated as admission

#### Scenario: Explicit same-session retry
- GIVEN a refused subscribe left the session open and the holder then released the slot
- WHEN the same track is explicitly retried on that session
- THEN the retry is admitted once, delivers new payload, and releases once on the last drop
- AND repeated refusals do not retain an unbounded request or name tombstone

#### Scenario: Independent datagram wire demand
- GIVEN owner A is at the pull cap
- WHEN a datagram-only wire SUBSCRIBE is the active demand
- THEN it is refused before receive or send
- AND a passive local datagram handle does not hold the slot
- WHEN the cap has room and that wire demand is admitted
- THEN new datagrams still arrive after the stream subscriber is gone
- AND the pull count includes that demand until it ends

#### Scenario: Rejected setup takes no slot
- GIVEN owner A is one under the session cap
- WHEN A's WebTransport handshake is refused before `supervise`, and A's Iroh policy rejects before `run`
- THEN A's session count is unchanged on both paths

#### Scenario: Cleanup
- GIVEN owner A is at the session cap
- WHEN one of A's sessions closes
- THEN A can admit one new session
- AND a second close observation does not free a second slot

### Requirement: Payload bytes match the reserve
Ingress SHALL count only after `write_chunk` succeeds for a chunk that was reserved first. A failed write SHALL refund that reservation once. Egress SHALL be reserved before the writer hands the bytes to the transport. Settlement SHALL add observed delivered or taken bytes to the cumulative exactly once and SHALL NOT debit residue again. Release SHALL return only the unsettled remainder of that writer range. It SHALL NOT subtract from the settled cumulative. A FIN or a drop SHALL NOT by itself be treated as proof the bytes were never delivered. For one reservation, `reserved = settled + terminally_released + outstanding`. Delegated datagrams SHALL be reserved at the wire handoff and committed only when that handoff reports the transport took them. The non-delegated consumer take SHALL be a separate charge. One datagram SHALL NOT be charged on both paths. The account SHALL NOT include UDP, QUIC, TLS, announce-name bytes, or inflated plaintext. An application read of a frame SHALL NOT be treated as either charge. `is_tracked` SHALL NOT drop a registry-free observer. The quota callback SHALL NOT run while the datagram state lock is held.

With limits on, each direction SHALL be a token bucket of `*_BPS` bits per second and depth `floor(bps * BURST_MS / 8000)` bytes, refilled by checked integer math that retains the remainder. Reserve, release, and refill for one owner SHALL be serialized across that owner's sessions.

A reserve that does not fit SHALL refuse that whole chunk or datagram, SHALL NOT debit residue, SHALL add the refused size to that direction's dropped total, and SHALL close the session whose reserve failed with `tenant_limited`. Other sessions SHALL stay up. The caller SHALL NOT wait for a reservation larger than capacity. A frame larger than capacity MAY already contain accepted chunks. Later chunks reserve on their own. While residue is 0, new sessions and new pulls for that owner SHALL be refused. Zero overshoot SHALL mean no accepted payload without a prior reservation. It SHALL NOT mean that settlement occurs inside one frame interval.

Accepted ingress overshoot SHALL be 0. Settled egress overshoot SHALL be 0 when reserve and release are paired. This requirement does not claim a one-frame bound for an acknowledgement-only callback.

A completed transfer of `N` payload bytes with no close SHALL record ingress `N` and egress `N` on each relay reader. The full-root breakout for that room SHALL show the same delta while the room still holds a slot.

#### Scenario: Measured transfer
- GIVEN limits on and a burst large enough for the fixture
- WHEN a publisher writes `N` media payload bytes and each relay reader settles them
- THEN the owner's ingress is `N` and each reader's egress is `N`
- AND a second owner's session is still admitted

#### Scenario: Chunk bigger than the bucket
- GIVEN owner A's ingress capacity is smaller than the next chunk
- WHEN that chunk is offered
- THEN it is not written and residue is unchanged
- AND A's dropped ingress includes that chunk
- AND that session is closed
- AND owner B's session stays up

#### Scenario: Bucket empty
- GIVEN owner A's ingress residue is 0
- WHEN A opens a new publish session
- THEN the new session is refused
- AND owner B can still publish

### Requirement: Owner cardinality is bounded
The relay and the mint SHALL each keep at most `MJOLNIR_RELAY_MAX_OWNERS` owner rows. A new owner SHALL be refused when that map is full. A row SHALL NOT be evicted in process. Idle retention SHALL NOT clear residue or cumulatives.

The relay SHALL keep at most `MJOLNIR_RELAY_ROOM_BREAKOUT` full-root keys under an owner. When that breakout is full, an inactive room MAY be replaced. When every remembered room is live, a new root SHALL still add to the owner totals, SHALL NOT create a key, and SHALL increment `rooms_collapsed`. `rooms_collapsed` SHALL count replacements and collapsed inserts, not distinct rejected roots.

The processes SHALL NOT create a counter series per broadcast, track, participant label, or `jti`. They SHALL NOT attach `moq_net::stats::Registry` and SHALL NOT publish `moq-stats`. A refusal log line SHALL name the owner, the limit, and the full root when one was verified, and SHALL NOT contain the token. Process restart SHALL zero the accounts and SHALL change the export generation. Reconnect SHALL NOT.

#### Scenario: Many tracks, one owner row
- GIVEN one owner publishes many tracks under two full roots
- WHEN the counters are read
- THEN there is one owner struct
- AND at most the breakout cap of room keys
- AND no per-track key

#### Scenario: The owner map does not grant a fresh burst
- GIVEN the owner map is full and owner A's residue is below a full burst
- WHEN a new owner arrives and A reconnects
- THEN the new owner is refused
- AND A's residue is the residue A already had

#### Scenario: A live room is not replaced
- GIVEN the breakout is full and every remembered room has a live session
- WHEN payload arrives for a new root of that owner
- THEN the owner totals include it
- AND `rooms_collapsed` increases by one
- AND the remembered rooms are unchanged

### Requirement: Export is a bounded snapshot
The relay and the mint SHALL each attempt a cumulative snapshot every 60 seconds and once on orderly shutdown. A hard kill MAY lose the final snapshot. Batches SHALL be at most 4 MiB. At most two snapshots SHALL be pending. On backpressure the older pending snapshot SHALL be dropped and `export_failures` SHALL increment. Memory totals SHALL stay. A snapshot SHALL carry the process generation, units, owner cumulatives, residue, `rooms_collapsed`, a truncation signal when the owner map is full, and `export_failures`. Room detail SHALL include only occupied retained slots (including inactive rooms), each root at most 4096 bytes, with a slot generation. A room born and replaced between snapshots MAY be absent from room detail. Owner totals still hold its bytes. Export SHALL NOT free an owner slot. The typed log MAY carry a batch and SHALL NOT carry one event per byte. A snapshot SHALL NOT contain credentials, raw query strings, JWTs, or signing material.

The acceptance fixture SHALL read these totals from the snapshot. Restart SHALL show a new generation and zero totals.

#### Scenario: Snapshot after a finished transfer
- GIVEN a finished `N`-byte transfer and a snapshot
- WHEN the fixture reads that generation
- THEN ingress is `N` and the reader egress is `N`
- AND the snapshot has no token

### Requirement: Datagram directions and mint reservations remain distinct
Publisher datagrams SHALL reserve before model insertion, commit ingress only on success and refund rejected insertion once. Subscriber datagram egress SHALL separately charge each reader at exactly one selected handoff/take boundary. Mint SHALL atomically reserve both budgets and both in-flight capacities before key work. Success SHALL refund the attempt reservation once; failure/cancellation SHALL refund the success reservation once. Both buckets SHALL retain fractional credits, refill at old rates through a transition, clamp all refunds to current capacity, and retain last-valid accrual during disabled/invalid-config intervals as specified in design. Completion SHALL be idempotent.

### Requirement: Whole export snapshots are bounded and identifiable
Whole copied-plus-encoded export state SHALL respect the design 16 MiB construction budget, preserving all bounded owner summaries and omitting optional details before overflow. Whole encoded snapshots SHALL be at most 16 MiB, batches at most 4 MiB including headers, with at most two pending, one constructing and one transmitting snapshot. Every batch SHALL identify process generation, snapshot id, index and count; a completion marker SHALL distinguish complete output. Consumers SHALL NOT merge partial sequences. Serialization/output/backpressure failure SHALL increment failure state and discard remaining output, without unbounded retries or changing cumulative counters. Log acceptance SHALL NOT imply durable delivery.

Mint snapshots (format 2) SHALL also carry a `process_nonce`: 128 bits from a cryptographically strong random source, drawn once per quota-process start, hex-encoded on every batch and marker. The mint's identity SHALL be `(process_nonce, snapshot_id)`, where `snapshot_id` is allocated by the quota process with its copy and does not repeat within a nonce across exporter restarts. For the mint, `process_generation` SHALL be an ordering hint only. A quota restart SHALL change the nonce and zero the totals; nothing else SHALL. If the draw fails, that incarnation SHALL export nothing and SHALL still gate mints. The reference consumer SHALL refuse format 1 and a missing, malformed, or changed nonce within a sequence. Collision resistance is probabilistic (about 2^-128 per pair of incarnations); it SHALL NOT depend on a clock or stored record.

#### Scenario: Mint identity survives a storage rollback
- GIVEN the mint generation record is restored to an earlier value between two quota-process starts
- WHEN each start exports a snapshot
- THEN both snapshots MAY carry the same `process_generation` and `snapshot_id`
- AND their `process_nonce` values differ, so the snapshots are not confused

### Requirement: Owner configuration respects export capacity
Both relay startup and mint per-call validation SHALL reject MAX_OWNERS outside the integer range 1 through 4096. A larger configured number SHALL NOT silently enlarge the owner table or weaken the all-owner summary guarantee. Invalid configurations SHALL follow the existing fail-closed/last-valid completion rules.

#### Scenario: Owner ceiling
- GIVEN either configuration path receives MAX_OWNERS 4097
- WHEN configuration is validated
- THEN it is invalid and no new owner is admitted under that configuration
- AND boundary 4096 remains valid
