# Relay tenant limits

Contract for `mjolnir-rurh.4`. ADR [`0021`](../../../docs/decisions/0021-relay-metering.md). Spike [`spikes/stats-hooks.md`](spikes/stats-hooks.md).

## Identity

`assess` (`native/mjolnir_relay/src/lib.rs`) returns a `Grant` only after the pinned verifier accepts the token. The owner is the second segment of `claims.root` when the first segment is the literal `t` and the owner segment is canonical 32-byte base58, the same alphabet the mint uses. Open roots are `t/<owner>/~open/<room>` (four segments after the split, marker exactly `~open`). Protected roots are `t/<owner>/<room>` (three segments). The classifier is literal slash, exact arity, no percent-decode, no trim. Anything else that `assess` still allows (a wide root the relay already admits) bills the owner segment and does not get its own counter series.

A mint uses `Mjolnir.Deploy.Owner.mint_owner/1` on the caller `sub`. That result is the owner key. `x-owner-id` and `owner_id` stay ignored, as `relay-room-auth` already requires.

Open and protected rooms of one owner share session, pull, mint, and payload budgets. The room breakout still records the full root so a bill can show which room, but the quota does not.

## What is counted

| Name | Unit | Where | Resets |
|---|---|---|---|
| Mint | accepted mint attempts | controller, before `sign` | token bucket, by time |
| Sessions | admitted WebTransport or Iroh connections | relay, after `assess` succeeds and before the MoQ session runs | when that connection's drop guard runs |
| Pulls | subscriber sessions that hold at least one active subscribe | relay | when the last subscribe on that session ends, or the session drops |
| Ingress payload | media bytes written into the model by that owner's publishers | relay | process restart only; the bucket refills by time |
| Egress payload | media bytes acknowledged or taken toward that owner's subscribers | relay | same |

Not counted: UDP, QUIC, TLS, and WebTransport framing; `announced_bytes`; `inflated`; SDP; roster SSE; mint request and response bodies; the WHIP REMB and `b=TIAS` lines themselves.

One pull is one subscriber session, not one track. A session subscribed to many tracks counts once. A second viewer counts again.

The edge's `Shared` connection is the relay session. The relay meters it. The edge does not add those bytes again.

The WHIP rail `INGEST_CAP_BPS` (2_500_000) stays. It closes one publisher that overruns its own encoder cap. It does not decrement the tenant bucket by itself; the payload counter does, when those frames are written.

## Storage

One map in the relay process, keyed by the owner segment. The value is a fixed struct: `sessions`, `pulls`, `ingress`, `egress`, plus the token-bucket residue. No map per path, per track, per participant, or per `jti`.

Room breakout: a second map under that owner, keyed by the full root string, holding only `ingress` and `egress`. Cap is `MJOLNIR_RELAY_ROOM_BREAKOUT` (parent sets it). When the cap is full, a new root increments `rooms_collapsed` on the owner struct and still adds to the owner totals. It does not grow a new key. Closed rooms are the ones dropped first. The owner totals never move backward except by process restart.

The mint process holds one token bucket per owner. It does not see media bytes.

No `stats::Registry`. No `moq-stats` broadcast. No typed-log event per byte. A refusal logs one line: owner, full root when the relay has one, which limit, and the cap. It does not log the token.

## Enforcement

`MJOLNIR_RELAY_LIMITS` unset or any value other than `true` disables this node. The WHIP rail stays.

When the flag is `true`, these are required positive integers. A missing or unparsable one refuses new mints with `503` `relay_unavailable` and refuses new relay sessions. It does not leave that dimension unlimited.

| Env | Meaning |
|---|---|
| `MJOLNIR_RELAY_MINT_PER_MIN` | mint tokens added per minute per owner, burst equal to that number |
| `MJOLNIR_RELAY_MAX_SESSIONS` | concurrent admitted connections per owner |
| `MJOLNIR_RELAY_MAX_PULLS` | concurrent pull sessions per owner |
| `MJOLNIR_RELAY_INGRESS_BPS` | ingress payload token bucket, bits per second of media payload |
| `MJOLNIR_RELAY_EGRESS_BPS` | egress payload token bucket |
| `MJOLNIR_RELAY_BURST_MS` | bucket depth, both directions, as milliseconds of the rate |
| `MJOLNIR_RELAY_ROOM_BREAKOUT` | max full roots remembered per owner |

The relay reads its numbers from the relay env file it already watches. The mint reads the same names from `/etc/mjolnir-relay/relay.env` on each call, next to the ceiling it already reads. The two processes do not share counters. Mint rate and media limits are different buckets on purpose.

### Mint order

Today's order stands through owner resolution. The new check is next, before the key file is read and before `sign`: if the owner's bucket cannot take one token, `429` `mint_limited`. A failed mint does not consume a token. Open and protected both consume from that owner. The existing `400` / `403` / `503` answers still win when they are earlier.

### Session and pull

Check-then-increment under one lock, before the session is allowed to publish or subscribe. If the increment would pass `MJOLNIR_RELAY_MAX_SESSIONS`, refuse this connection with close reason `tenant_limited`. Do not mark the token invalid. Other connections stay. A `Drop` guard decrements even when setup fails after the increment.

A subscribe that would pass `MJOLNIR_RELAY_MAX_PULLS` is rejected. The session stays. The first accepted subscribe on that session increments; further subscribes on it do not. The last one to end decrements.

Expiry, relay drain, and peer close all run the same guard. A refused connection does not stick in the map.

### Payload bucket

Ingress and egress are separate buckets. Each refill is `rate * elapsed`, capped at `rate * BURST_MS`. The charged amount is the payload size from the byte definition above.

**Fork for the parent, default in this contract until they reverse it:** the session whose frame would overdraw is closed with `tenant_limited` after that frame is charged. Other sessions of the same owner are not closed until one of their own frames would overdraw. New sessions and new subscribes from that owner are refused while the bucket is empty. The other fork, if the parent takes it, is to refuse only new sessions and subscribes and let every session already up run until `exp`. Say which one in the accept note. Do not do both.

## Tolerance

The acceptance fixture publishes `N` media payload bytes on a loopback session and subscribes them back. After the subscriber has acknowledged them:

- owner `ingress` is `N`, or `N` plus the size of one frame that was in flight at close, and no more
- owner `egress` is `N` on the same rule
- the full-root breakout for that room matches the owner delta for that transfer
- a second owner, under its caps, still mints, connects, and receives its own payload
- neither account grows by the UDP datagram sizes

`N` is the sum of the frame payloads the fixture wrote, not the size of the QUIC packets.

## Cleanup

- Session map entry and pull count release in `Drop`, once.
- Room breakout keys are removed when that room has no live session and the breakout is over cap. Under cap they may stay until restart so a short test can still read them. They are not a quota.
- Restart zeroes everything. A tenant is not "over" across a restart until the new process charges them again.
- Emergency key revoke still drops every session on the host. This node does not change that. The drop guards run as those sessions die.

## Out of scope

Per-participant kick, revocation before `exp`, a durable bill, Prometheus labels, `moq-stats`, changing `INGEST_CAP_BPS`, roster behavior, and TURN class `c2`.
