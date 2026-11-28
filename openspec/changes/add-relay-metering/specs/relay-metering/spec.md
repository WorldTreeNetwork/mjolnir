# relay-metering

Delta for `mjolnir-rurh.4`. Living spec is added at fold. Until then the only enforced media cap remains the per-WHIP-publisher rail at 2_500_000 bits per second.

## Requirements

### Requirement: Limits are off until the flag is set
`MJOLNIR_RELAY_LIMITS` SHALL default to off when the variable is unset or not the exact string `true`. While off, the mint SHALL NOT rate-limit, and the relay SHALL NOT enforce a tenant session, pull, or payload cap. The existing per-publisher WHIP ingest cap SHALL stay in force either way.

When the flag is `true`, `MJOLNIR_RELAY_MINT_PER_MIN`, `MJOLNIR_RELAY_MAX_SESSIONS`, `MJOLNIR_RELAY_MAX_PULLS`, `MJOLNIR_RELAY_INGRESS_BPS`, `MJOLNIR_RELAY_EGRESS_BPS`, `MJOLNIR_RELAY_BURST_MS`, and `MJOLNIR_RELAY_ROOM_BREAKOUT` SHALL each be a positive integer. A missing or unparsable value SHALL refuse new mints with 503 `relay_unavailable` and SHALL refuse new relay sessions. It SHALL NOT treat that dimension as unlimited.

#### Scenario: Flag off
- GIVEN `MJOLNIR_RELAY_LIMITS` unset
- WHEN an owner mints twice in the same second and joins a session
- THEN both mints follow today's mint rules and the session is admitted under today's relay rules

#### Scenario: Flag on with a missing number
- GIVEN `MJOLNIR_RELAY_LIMITS=true` and no `MJOLNIR_RELAY_MAX_SESSIONS`
- WHEN any owner connects
- THEN the new session is refused
- AND a mint is 503 `relay_unavailable` and signs nothing

### Requirement: The tenant is the verified owner
The mint owner SHALL be `Mjolnir.Deploy.Owner.mint_owner/1` of the caller `sub`. The relay owner SHALL be the owner segment of the root `assess` verified. The relay SHALL NOT read `x-owner-id` or a body owner. Open roots `t/<owner>/~open/<room>` and protected roots `t/<owner>/<room>` SHALL share that owner's mint, session, pull, and payload budgets. A room breakout MAY remember the full root. The quota SHALL be the sum.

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

### Requirement: The mint is rate-limited before it signs
With limits on, after the owner is resolved and before the signing key is read, the mint SHALL take one token from that owner's bucket of `MJOLNIR_RELAY_MINT_PER_MIN` per minute, burst equal to that number. Open and protected mints SHALL share the bucket. If the bucket cannot spare a token, the response SHALL be 429 `mint_limited` and SHALL NOT sign. An earlier 400, 403, or 503 from today's mint order SHALL still win. A refusal SHALL NOT consume a token. A successful signature SHALL have consumed one.

#### Scenario: Over the mint rate
- GIVEN a bucket of one per minute and a successful mint this minute
- WHEN the same owner mints again before the refill
- THEN the response is 429 `mint_limited`
- AND the key is not used

#### Scenario: Another owner still mints
- GIVEN owner A is mint-limited
- WHEN owner B mints once
- THEN B receives a token rooted at B

### Requirement: Sessions and pulls are concurrent caps
A session SHALL be one admitted WebTransport or Iroh connection on the relay, including the connection the edge dials with a participant token. The relay SHALL increment the owner's session count before the session can publish or subscribe, and SHALL refuse the new connection with `tenant_limited` when the count would exceed `MJOLNIR_RELAY_MAX_SESSIONS`. Connections already admitted SHALL stay up. A drop guard SHALL decrement exactly once on failure after the increment, on peer close, on token expiry, and on relay drain.

A pull SHALL be one session that holds one or more active subscribes. The first accepted subscribe SHALL increment. Further subscribes on that session SHALL NOT. A subscribe that would exceed `MJOLNIR_RELAY_MAX_PULLS` SHALL be rejected, and the session SHALL stay. The last subscribe ending SHALL decrement.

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

#### Scenario: Cleanup
- GIVEN owner A is at the session cap
- WHEN one of A's sessions closes
- THEN A can admit one new session

### Requirement: Payload bytes are media bytes, within one frame
Ingress SHALL be media payload bytes written into the MoQ model by that owner's publishers. Egress SHALL be media payload bytes acknowledged by the peer, or taken by a transport that does not report acknowledgements. The account SHALL NOT include UDP, QUIC, TLS, announce-name bytes, or inflated plaintext.

With limits on, each direction SHALL be a token bucket of `*_BPS` bits per second and depth `BURST_MS` milliseconds of that rate. The frame that overdraws the bucket SHALL be charged, and that session SHALL then be closed with `tenant_limited` unless the parent accept note replaces this with "refuse only new work". Other owners SHALL be unaffected. While the bucket is empty, new sessions and new subscribes for that owner SHALL be refused.

The owner's ingress after a fixture writes `N` payload bytes and the subscriber acknowledges them SHALL be `N`, or `N` plus one in-flight frame's payload, and SHALL NOT equal the UDP byte count. The full-root breakout for that room SHALL show the same delta. A room past `MJOLNIR_RELAY_ROOM_BREAKOUT` SHALL still add to the owner totals and SHALL NOT create a new breakout key.

#### Scenario: Measured transfer
- GIVEN limits on and a burst large enough for the fixture
- WHEN a publisher writes `N` media payload bytes and the subscriber acknowledges them
- THEN the owner's ingress and egress are each `N` or `N` plus one frame
- AND a second owner's session is still admitted

#### Scenario: Bucket empty
- GIVEN owner A's ingress bucket is empty
- WHEN A opens a new publish session
- THEN the new session is refused
- AND owner B can still publish

### Requirement: Counters stay bounded
The relay SHALL keep one fixed field struct per canonical owner, and at most `MJOLNIR_RELAY_ROOM_BREAKOUT` full-root keys under that owner. It SHALL NOT create a counter series per broadcast, track, participant label, or `jti`. It SHALL NOT attach `moq_net::stats::Registry` and SHALL NOT publish `moq-stats`. A refusal log line SHALL name the owner, the limit, and the full root when one was verified, and SHALL NOT contain the token. Process restart SHALL zero the accounts. Reconnect SHALL NOT.

#### Scenario: Many tracks, one owner row
- GIVEN one owner publishes many tracks under two full roots
- WHEN the counters are read
- THEN there is one owner struct
- AND at most the breakout cap of room keys
- AND no per-track key
