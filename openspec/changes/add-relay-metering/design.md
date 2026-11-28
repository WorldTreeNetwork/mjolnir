# Relay tenant limits

Contract for `mjolnir-rurh.4`, reconciled after review `0f2cd346` of `5a9653cc`. ADR [`0021`](../../../docs/decisions/0021-relay-metering.md). Feasibility [`spikes/stats-hooks.md`](spikes/stats-hooks.md).

No relay, mint, roster, or moq code in this revision. The hook below is a proposed upstream contract. It is not implemented.

Parent trial numbers are recorded and stay disabled. They are not a capacity promise. The owner-table cap, the mint in-flight cap, and the export interval are reversible design choices for the parent review.

## Identity

`assess` returns a `Grant` only after the pinned verifier accepts the token. The owner is the second segment of `claims.root` when the first segment is the literal `t` and the owner segment is canonical 32-byte base58. Open roots are `t/<owner>/~open/<room>`. Protected roots are `t/<owner>/<room>`. The classifier is literal slash, exact arity, no percent-decode, no trim. A wide root `assess` already allows bills the owner segment and does not get its own counter series.

A mint uses `Mjolnir.Deploy.Owner.mint_owner/1` on the caller `sub`. That result is the owner key. `x-owner-id` and `owner_id` stay ignored.

Open and protected rooms of one owner share session, pull, mint, and payload budgets. The room breakout records the full root. The quota is the owner sum.

## What is counted

| Name | Unit | Where | Resets |
|---|---|---|---|
| Mint | one accepted signature | controller, reserved before the key read, committed on success | token bucket, by time; process restart |
| Sessions | one admitted WebTransport or Iroh connection on the relay | relay, after acceptance, before publish or subscribe | the session end guard, once |
| Pulls | one session that holds a subscribe or an in-flight fetch | relay | when the last subscribe and the last fetch on that session end, or the session drops |
| Ingress payload | media bytes the model accepts for that owner's publishers | relay | process restart; the bucket refills by time |
| Egress payload | media bytes settled as delivered to that owner's subscribers, or datagram bytes a consumer actually takes | relay | same |

Not counted: UDP, QUIC, TLS, and WebTransport framing; `announced_bytes`; `inflated`; SDP; roster SSE; mint bodies; REMB and `b=TIAS`; bytes a reserve refused; bytes `release_egress` returned for reset or loss; transport samples from `Session::stats`.

One pull is one subscriber session, not one track and not one datagram insert. A session subscribed to many tracks counts once. A pooled edge connection is one relay session and, if it subscribes or fetches, one pull, even when several edge consumers share it. That is not end-viewer accounting. A second relay reader session counts again and bills that subscriber owner's egress. The publisher owner's ingress is charged once.

The edge does not add a second session count or a second byte count for the connection it dialed.

The WHIP rail `INGEST_CAP_BPS` (2_500_000) stays a per-publisher safety rail. It is not the tenant meter.

A producer datagram insert is ingress only. It is not a pull. `Consumer::poll_recv` is a local take. The contract calls that take egress for datagrams because this pin has no datagram acknowledgement. It is not an ack.

An in-flight fetch is a pull for its lifetime. Its payload uses the same frame reserve and settle path as a subscribe.

## Trial configuration

Off unless `MJOLNIR_RELAY_LIMITS` is exactly `true`. With the flag on, every name in this table is a required positive integer. Missing, zero, or unparsable refuses new work. It does not mean unlimited.

| Env | Trial value | Meaning |
|---|---|---|
| `MJOLNIR_RELAY_MINT_PER_MIN` | 120 | success tokens per minute per owner; burst equal to that number |
| `MJOLNIR_RELAY_MAX_SESSIONS` | 64 | concurrent admitted relay connections per owner |
| `MJOLNIR_RELAY_MAX_PULLS` | 48 | concurrent pull sessions per owner |
| `MJOLNIR_RELAY_INGRESS_BPS` | 32000000 | ingress payload bits per second |
| `MJOLNIR_RELAY_EGRESS_BPS` | 64000000 | egress payload bits per second |
| `MJOLNIR_RELAY_BURST_MS` | 2000 | bucket depth, both directions |
| `MJOLNIR_RELAY_ROOM_BREAKOUT` | 64 | full roots remembered per owner |
| `MJOLNIR_RELAY_MAX_OWNERS` | 4096 | owner rows in that process; design choice |
| `MJOLNIR_RELAY_MINT_INFLIGHT` | 4 | concurrent sign attempts per owner; design choice |

Directional burst capacity is `floor(bps * burst_ms / 8000)` bytes, checked integer arithmetic, not float. At the trial rates that is 8_000_000 ingress bytes and 16_000_000 egress bytes. A rate or burst whose product overflows `u64`, or whose floor capacity is 0, is malformed and fails closed at startup (relay) or at that mint call (controller).

These sit below a measured large-room ceiling, with headroom for reconnect and the session pool. Revise them from real workloads before production.

## Startup configuration

The relay reads process environment in `settings()` once. It does not watch `relay.env`. Watchers in `main.rs` watch keys and certificates. Relay limits are immutable for the process. There is no mid-process flag transition and no residue reset from a file rewrite.

The mint reads `/etc/mjolnir-relay/relay.env` on each call, as it already does for the TTL ceiling, and validates the same names. That read is not a relay watch. A later call that sees a missing or bad number returns 503 `relay_unavailable` and does not reserve. A later call that sees a lower valid rate refills from the residue already stored. It does not grant a fresh burst. Raising the rate adds credit only through the normal refill, capped at the new capacity. The mint and the relay do not share counters.

A bad limit configuration refuses new mints and new relay sessions. It is not host-wide emergency key revoke. Sessions already admitted under the last good process keep the policy they were admitted with until they end. Because relay limits do not reload, that policy is the process policy.

## Storage

One owner map in the relay and one in the mint, keyed by the owner segment. The relay value is a fixed struct: `sessions`, `pulls`, ingress and egress residue (integer credit plus a fractional numerator), cumulative accepted ingress, cumulative settled egress, cumulative dropped ingress, cumulative dropped egress, `rooms_collapsed`, and the room breakout.

Hard cap `MJOLNIR_RELAY_MAX_OWNERS`. A new owner is refused when the map is full (`tenant_limited` on the relay, 503 `owner_table_full` on the mint). Rows are not evicted. Evicting a row would drop residue and hand the next reconnect a full burst, which this contract forbids. Idle rows occupy a slot until process restart. Cumulative totals stay in the row until restart. An export copies them. An export is not permission to drop the row.

No map per track, per participant, or per `jti`.

Room breakout: at most `MJOLNIR_RELAY_ROOM_BREAKOUT` full-root keys under the owner, each holding ingress and egress totals for that root. When the breakout is full, an inactive room (no live session on that root) may be replaced. The replaced room's bytes are already in the owner cumulatives, so replacement does not add them again. The slot then tracks the new root. If every remembered room is live, the new root does not get a key. Its bytes still add to the owner totals, and `rooms_collapsed` increments by one. `rooms_collapsed` counts replacements and refused breakout inserts. It does not count distinct rejected roots. Distinct rejected roots cannot be counted exactly without remembering them.

Closed rooms under the cap stay until restart so a short test can still read them. They are not a quota. Owner totals never move backward except by process restart.

The mint map holds residue, the fractional refill numerator, committed success count, and in-flight sign count. Same cap, same no-eviction rule, separate process.

No `stats::Registry`. No `moq-stats`. No typed-log event per byte.

## Session reservation

A counter increment inside `spawn_web_decider` is not a reservation. That function grants `Consumer::fixed` and does not retain the session (`lib.rs` 158–197). `moq-relay` `supervise` owns the live WebTransport session (connection.rs 412–448). `session_bytes` there is `Session::stats` transport totals.

The reservation is a guard installed when `supervise` begins, released by the proposed `on_end` callback once, on peer close, lease end, and drain. Handshake timeout, policy refusal, and cancellation before acceptance never take a slot. The same guard covers expiry because supervise already closes on `lease.ended`.

Iroh owns setup and `run` locally (`iroh_sessions.rs` 91–175). The guard is taken after `decide_within` succeeds and the session handshake has returned, and is dropped on every `run` exit, including `session.abort` on shutdown or expiry. A policy rejection closes the handshake and does not take a slot.

Check-then-increment of the session count happens under the owner mutex inside that guard's constructor. Over `MJOLNIR_RELAY_MAX_SESSIONS`, refuse this connection with `tenant_limited`. Do not mark the token invalid. Other connections stay, including another tenant's and a shared origin. A refused setup is not inserted.

A subscribe or fetch that would pass `MJOLNIR_RELAY_MAX_PULLS` is rejected by `begin_pull` returning false. The publisher session stays. The first accepted subscribe or fetch on that session increments. Further ones on it do not. The last one to end decrements. Two first subscribes racing, and a last cancellation racing a new subscribe, take the same mutex. The loser is rejected or sees the slot already free. Only that session is affected.

## Payload bucket

Ingress and egress are separate buckets. Refill is overflow-safe:

```text
numer = numer + bps * elapsed_ms
add = numer / 8000
numer = numer % 8000
residue = min(capacity, residue + add)
```

`bps * elapsed_ms` uses a widening or checked multiply. Elapsed time comes from a monotonic clock. A session never refills another session's bucket except through this shared owner residue.

Reserve runs under that mutex before the model commits the bytes. A reserve that does not fit refuses the whole chunk, datagram, or frame. It does not write it, does not debit residue, and does add the refused size to the dropped counter. The session whose own reserve failed is then closed with `tenant_limited`. Other sessions of that owner stay up until one of their own reserves fails. New sessions and new pulls from that owner are refused while residue is 0. A frame larger than `capacity` fails its reserve, is not charged, and closes that session.

Ingress overshoot of accepted bytes is 0, because `reserve_ingress` runs before `write_deferred` writes the chunk. Egress overshoot of settled bytes is 0 only because `reserve_egress` runs before the writer accepts the payload and `release_egress` returns reset or lost bytes that were reserved and not settled. `Delivery::deliver` alone can settle many queued frames in one acknowledgement, so an ack-only hook has no one-frame bound. This contract does not claim one. `settle_egress` debits nothing; the reserve already did. It adds the settled count to the cumulative. A settle after close is still recorded. It is not dropped on the floor and it is not double-charged.

Discarded payload is not billed. Attempted bytes that never reserved are not billed.

A known transfer of `N` payload bytes that completes without a close yields owner ingress `N` and, for each relay reader session, egress `N`. `N` plus one is not an allowance. The account is not the UDP size.

While the upstream observer does not exist, this bound is the contract the patch must meet. It is not a measured local result.

## Mint order

Today's `issue/1` order stands through owner resolution: principal, room segment, participant segment, ttl, kind, read env, configured, clamp ttl, owner. Limits-config failure is next, before `key_mode` and `load_key`: flag on and a required number missing, zero, or unparsable yields 503 `relay_unavailable`, no reserve, no key.

Otherwise reserve one success token under the owner mutex. If residue cannot spare it, 429 `mint_limited`, no key. If this owner's in-flight sign count is already `MJOLNIR_RELAY_MINT_INFLIGHT`, 503 `mint_busy`, and release the success token once. Otherwise increment in-flight, then `key_mode`, `load_key`, and `sign`.

Signature success commits the token (it stays spent) and decrements in-flight once. Key read failure, sign failure, and caller cancellation release the success token once and decrement in-flight once. A second release is a no-op for that attempt. Release returns the token to residue. It does not add a second token if a refill ran during the attempt. The mutex that refills is the mutex that reserves and releases.

A failed mint does not consume a success token. The in-flight cap is what stops a broken signer from unbounded key and sign work. Open and protected mints share the owner bucket. Existing 400, 403, and 503 answers that already fire before owner resolution still win, and they do not reserve.

## Export

One bounded snapshot, not a ledger. Every 60 seconds, and once more at process shutdown, write a structured snapshot: process generation (new on each start), units (bytes, counts), each live owner row's cumulatives and residue, `rooms_collapsed`, whether the owner map is full, and `export_failures`. The fixture reads this snapshot. After a room slot is reused, the owner cumulatives still hold that room's bytes. A snapshot taken before replacement is the last record of the old root. The slot itself shows only the new root.

Export failure increments `export_failures` and leaves memory unchanged. The typed log may carry a snapshot. It does not carry per-byte events. Snapshots omit credentials, query strings, JWTs, and signing material. Restart zeroes accounts, empties the maps, and changes the generation. The snapshot says so by being a new generation with empty totals.

## Cleanup

- The session guard releases its session count once, and its pull count if this session held one.
- Room replacement is the only way a full breakout forgets a root, and only for an inactive root.
- Restart zeroes everything.
- Emergency key revoke still drops every session on the host. This node does not change that. End guards run as those sessions die.

## Out of scope

Implementing the observer, editing moq, relay product, roster, page, mint code, per-participant kick, a durable bill, Prometheus, changing `INGEST_CAP_BPS`, and TURN class `c2`.
