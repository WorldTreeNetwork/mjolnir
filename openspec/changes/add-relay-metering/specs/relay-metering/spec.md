# relay-metering

Delta for `mjolnir-rurh.4`. Living spec is added at fold. Until then the only enforced media cap remains the per-WHIP-publisher rail at 2_500_000 bits per second.

The payload scenarios below are the contract the upstream observer must meet. This pin cannot compile them. Shipping the observer is out of scope until a fresh review accepts this delta.

## Requirements

### Requirement: Limits are off until the flag is set
`MJOLNIR_RELAY_LIMITS` SHALL default to off when the variable is unset or not the exact string `true`. While off, the mint SHALL NOT rate-limit, and the relay SHALL NOT enforce a tenant session, pull, or payload cap. The existing per-publisher WHIP ingest cap SHALL stay in force either way.

Relay limits SHALL be read from the process environment at startup and SHALL stay immutable for that process. The relay SHALL NOT watch `relay.env` for them. The mint MAY re-read `/etc/mjolnir-relay/relay.env` on each call and SHALL validate the same names. That read SHALL NOT reset an owner's residue to a full burst.

When the flag is `true`, `MJOLNIR_RELAY_MINT_PER_MIN`, `MJOLNIR_RELAY_MAX_SESSIONS`, `MJOLNIR_RELAY_MAX_PULLS`, `MJOLNIR_RELAY_INGRESS_BPS`, `MJOLNIR_RELAY_EGRESS_BPS`, `MJOLNIR_RELAY_BURST_MS`, `MJOLNIR_RELAY_ROOM_BREAKOUT`, `MJOLNIR_RELAY_MAX_OWNERS`, and `MJOLNIR_RELAY_MINT_INFLIGHT` SHALL each be a positive integer whose burst capacity `floor(bps * burst_ms / 8000)` is at least 1 and does not overflow. A missing, zero, or unparsable value SHALL refuse new mints with 503 `relay_unavailable` and SHALL refuse new relay sessions. It SHALL NOT treat that dimension as unlimited and SHALL NOT revoke sessions admitted under a previous good process as if it were emergency key revoke.

Trial values, disabled by default: mint 120 per minute burst 120, sessions 64, pulls 48, ingress 32_000_000 bit/s, egress 64_000_000 bit/s, burst 2000 ms, room breakout 64, owner rows 4096, mint in-flight 4. Burst capacity at those rates is 8_000_000 ingress bytes and 16_000_000 egress bytes.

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
With limits on, after the owner is resolved and before `key_mode` or `load_key`, the mint SHALL validate limits configuration and then reserve one token from that owner's bucket of `MJOLNIR_RELAY_MINT_PER_MIN` per minute, burst equal to that number. Open and protected mints SHALL share the bucket. If the bucket cannot spare a token, the response SHALL be 429 `mint_limited` and SHALL NOT read the key. If the owner's in-flight sign count is already `MJOLNIR_RELAY_MINT_INFLIGHT`, the response SHALL be 503 `mint_busy`, the reserved token SHALL be released once, and the key SHALL NOT be read.

A successful signature SHALL leave the token spent and SHALL decrement the in-flight count once. Key-read failure, signing failure, and cancellation SHALL release that token once and decrement in-flight once. A second release of the same attempt SHALL NOT increase residue. Release SHALL NOT add credit beyond what the reserve took, including when a refill runs concurrently. An earlier 400, 403, or 503 from today's mint order, before owner resolution, SHALL still win and SHALL NOT reserve.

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
A session SHALL be one admitted WebTransport or Iroh connection on the relay, including the connection the edge dials with a participant token. The relay SHALL take the session count inside a guard that the live session owner releases exactly once, on failure after the reserve, handshake timeout after the reserve, expiry, peer close, drain, and cancellation of an accepted session. WebTransport SHALL install that guard where `supervise` begins, not as a counter in `spawn_web_decider`. Iroh SHALL hold it across `run`. A connection that fails before acceptance SHALL NOT take a slot.

The new connection SHALL be refused with `tenant_limited` when the count would exceed `MJOLNIR_RELAY_MAX_SESSIONS`. Connections already admitted SHALL stay up. Closing one session SHALL NOT abort a shared origin or another tenant's connection.

A pull SHALL be one session that holds one or more active subscribes or one or more in-flight fetches. The first accepted subscribe or fetch SHALL increment. Further ones on that session SHALL NOT. A subscribe or fetch that would exceed `MJOLNIR_RELAY_MAX_PULLS` SHALL be rejected, and the publisher session SHALL stay. The last subscribe or fetch ending SHALL decrement. A datagram subscription SHALL be a pull. A datagram producer insert SHALL NOT be a pull.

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
- THEN the subscribe is rejected
- AND A's publish session stays connected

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
Ingress SHALL be media payload bytes a publisher's model accepts after `reserve_ingress` returns true. Egress SHALL be media payload bytes reserved for a subscriber and then settled, minus bytes `release_egress` returned for reset or loss. Datagram egress SHALL be bytes `datagram_taken` reports for a local `poll_recv`, and that figure SHALL be described as a local take, not an acknowledgement. The account SHALL NOT include UDP, QUIC, TLS, announce-name bytes, or inflated plaintext. An application read of a frame SHALL NOT be treated as either charge.

With limits on, each direction SHALL be a token bucket of `*_BPS` bits per second and depth `floor(bps * BURST_MS / 8000)` bytes, refilled by checked integer math that retains the remainder. Reserve, release, and refill for one owner SHALL be serialized across that owner's sessions.

A reserve that does not fit SHALL refuse the whole chunk or datagram, SHALL NOT debit residue, SHALL add the refused size to that direction's dropped total, and SHALL close the session whose reserve failed with `tenant_limited`. Other sessions SHALL stay up. A frame larger than capacity SHALL follow that rule. While residue is 0, new sessions and new pulls for that owner SHALL be refused.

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
The relay and the mint SHALL each emit a periodic cumulative snapshot and a final snapshot at shutdown. A snapshot SHALL carry the process generation, units, owner cumulatives, residue, `rooms_collapsed`, a truncation signal when the owner map is full, and `export_failures`. Export failure SHALL increment `export_failures` and SHALL leave the in-memory totals in place. The typed log MAY carry a snapshot and SHALL NOT carry one event per byte. A snapshot SHALL NOT contain credentials, raw query strings, JWTs, or signing material.

The acceptance fixture SHALL read these totals from the snapshot. Restart SHALL show a new generation and zero totals.

#### Scenario: Snapshot after a finished transfer
- GIVEN a finished `N`-byte transfer and a snapshot
- WHEN the fixture reads that generation
- THEN ingress is `N` and the reader egress is `N`
- AND the snapshot has no token
