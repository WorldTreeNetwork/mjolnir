# add-relay-metering

Node `mjolnir-rurh.4` (relay-limits-metering), parent `mjolnir-rurh` (platform-calls). Rigor: change. Depends on folded `mjolnir-rurh.3` (relay-room-auth). Contract and feasibility only. No relay, mint, roster, page, or moq edit until a fresh review accepts this revision.

Roster product at `fb9f7367` is in review. This change does not edit it.

## Why

A signed-in owner can mint without a rate limit, and a tenant can open sessions, pulls, and media with no tenant cap. The only live cap is the per-WHIP-publisher ingest rail at `INGEST_CAP_BPS` (2_500_000), which closes one publisher that ignores REMB. It is not a tenant quota, not a pull cap, and it does not record bytes.

The bead assumed counters would go to the typed log. ADR 0010 is an application syslog bus. A log line per byte is an unbounded series. This node does not use it as the store.

Review `0f2cd346` of `5a9653cc` sent the contract back. Review of `8c8ebe42` accepted the negative public-hook proof and sent the boundary back. This revision names the reservation, settlement, datagram, admission, mint, and export rules from that review. It does not implement them. The positive hook is still unproved. An isolated scratch probe is allowed after this amendment is accepted. It is not a production pin change.

## What

- **Identity.** The tenant is the canonical owner in the verified moq-auth root, the same owner `Mjolnir.Relay.Mint` puts in `t/<owner>/...` from `sub`. No second authenticator, no `x-owner-id`, no body `owner_id`.
- **Room key.** Attribution uses the full root: protected `t/<owner>/<room>`, open `t/<owner>/~open/<room>` (ADR 0019). Quotas sum every root under that owner. The breakout is capped. A full breakout replaces an inactive room or collapses into the owner totals. `rooms_collapsed` counts those events, not distinct rejected roots.
- **Limits, off until the flag.** Parent trial values, not a capacity promise: mint 120/min burst 120, sessions 64, pulls 48, ingress 32_000_000 bit/s, egress 64_000_000 bit/s, burst 2000 ms (8_000_000 and 16_000_000 byte buckets), room breakout 64. Design choices for review: 4096 owner rows, 4 in-flight mints per owner. Unset `MJOLNIR_RELAY_LIMITS` means today's behavior, including the existing 2.5 Mbit/s WHIP rail.
- **Relay config is startup-only.** `settings()` reads the process environment once. The relay does not watch `relay.env`. The mint validates the same names on each call. A bad number fails closed for new work and does not reset residue. It is not emergency key revoke.
- **Bytes.** Media payload at pin `4a6f522483168ace392718d68b58a402533c897d`. Ingress is a chunk `reserve_ingress` accepted. Egress is bytes reserved and then settled, minus reset or lost bytes released. Datagram egress is the local `poll_recv` take, not an ack. A fetch counts as a pull for its lifetime and its payload uses the frame path. Not QUIC, UDP, TLS, announce names, inflated plaintext, SDP, roster, or the mint HTTP body. `Session::stats` is a transport sample and is not the bill. An application read of a frame is not the bill.
- **Hooks.** `Meter`, `Scope`, and `Delivery` are crate-private. The public probe compiles `Bill::default().deliver` and nothing else. The two-track fixture cannot be compiled on this pin. The smallest change is an optional observer on `Session::default` with no `Registry`, plus one `on_end` callback on moq-relay `supervise`. WebTransport reservation lives in that callback's guard. Iroh holds its guard across `run`. Neither is a counter in the decider. Spike: `spikes/stats-hooks.md`.
- **Overshoot.** With reserve before commit and egress release on reset or loss, accepted ingress overshoot is 0 and settled egress overshoot is 0. An ack-only hook does not get a one-frame claim, because one `Delivery::deliver` can settle many frames. The session whose own reserve fails is closed. Other sessions stay. A completed transfer of `N` bytes is ingress `N` and egress `N` per relay reader.
- **Cardinality.** Owner maps are hard-capped and are not evicted, so a reconnect cannot receive a fresh burst. Export copies totals. Export does not drop the row.
- **Mint.** Reserve after owner resolution and before `key_mode` / `load_key`. Commit on signature success. Release once on failure. A separate in-flight cap bounds work against a broken signer. A failed mint does not consume a success token.
- **Export.** Periodic and final cumulative snapshots, with generation, units, and truncation. No per-byte log, no ledger, no credentials.
- **Isolation.** One tenant over a limit is refused or closed. Another tenant's mint, session, and pull continue. A pooled connection is one relay session.

## Impact

- This revision: contract docs, ADR 0021, and `spikes/hook-probe` (the public compile). Not `native/mjolnir_relay`, not `native/mjolnir_room`, not `native/vendor`, not a moq checkout edit.
- Later, only after accept: the observer in moq-net, the `supervise` callback in moq-relay, then `lib/mjolnir/relay/mint.ex` and the relay admission path. The edge does not keep a second bill.

## User journey & surfaces

No new UI because limits are host configuration and a refusal the client already has to handle (`429` on the mint, a relay close on a session).

- **Limits off (default):** mint, join, publish, and subscribe behave as they do now.
- **Owner over the mint rate:** `429` `mint_limited` before a key read. A second owner still mints. A broken signer hits `503` `mint_busy` without spending success tokens.
- **Owner over sessions or pulls:** the new session or subscribe is refused. Sessions already up stay up, including another tenant's. The publisher stays up when only the subscribe is over the pull cap.
- **Owner over the payload bucket:** the session whose reserve does not fit is closed after the chunk is dropped, not charged. Other sessions of that owner stay up until their own reserve fails.
- **Owner table full:** a new owner is refused. Existing owners keep their residue.
