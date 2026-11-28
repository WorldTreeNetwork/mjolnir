# add-relay-metering

Node `mjolnir-rurh.4` (relay-limits-metering), parent `mjolnir-rurh` (platform-calls). Rigor: change. Depends on folded `mjolnir-rurh.3` (relay-room-auth). Contract only. No relay or mint code until this contract is accepted.

Roster files are out of scope while `56ded759` is in review. This change does not edit them.

## Why

A signed-in owner can mint without a rate limit, and a tenant can open sessions, pulls, and media with no tenant cap. The only live cap is the per-WHIP-publisher ingest rail at `INGEST_CAP_BPS` (2_500_000), which closes one publisher that ignores REMB. It is not a tenant quota, not a pull cap, and it does not record bytes.

The bead assumed counters would go to the typed log. ADR 0010 is an application syslog bus. A log line per byte is an unbounded series. This node does not use it.

## What

- **Identity.** The tenant is the canonical owner in the verified moq-auth root, the same owner `Mjolnir.Relay.Mint` puts in `t/<owner>/...` from `sub`. No second authenticator, no `x-owner-id`, no body `owner_id`.
- **Room key.** Attribution uses the full root: protected `t/<owner>/<room>`, open `t/<owner>/~open/<room>` (ADR 0019). Quotas sum every root under that owner, so an open sibling cannot evade a protected room's cap.
- **Four limits, all off until deploy.** Mint rate on the controller. Concurrent sessions, concurrent pulls, and a media-payload token bucket on the relay. Unset `MJOLNIR_RELAY_LIMITS` means today's behavior, including the existing 2.5 Mbit/s WHIP rail.
- **Bytes.** Media payload only, as moq-net pin `4a6f52248` defines `bytes` / `sent_bytes` / `received_bytes` in `rs/moq-net/src/stats.rs`. Not QUIC, UDP, TLS, announce names, inflated plaintext, SDP, roster, or the mint HTTP body. `moq_net::bandwidth::Limit` stores no cumulative total. `stats::Registry` also keeps a row per broadcast path, so this node does not attach it. The spike is `spikes/stats-hooks.md`.
- **Isolation.** One tenant over a limit is refused or closed. Another tenant's mint, session, and pull continue.
- **Tolerance.** A fixture that sends a known payload records that many ingress payload bytes, plus at most the one frame already charged when a close races the bucket. The account never includes transport overhead.

Parent sets the numbers and the bandwidth-overage fork. This contract names the knobs and the fail-closed behavior when the flag is on and a number is missing. It does not pick production thresholds.

## Impact

- Later code, not this revision: `lib/mjolnir/relay/mint.ex` for the mint bucket; the relay admission path in `native/mjolnir_relay` for session, pull, and payload bytes. Not `native/vendor`. Not the roster crate files. Not a `moq-stats` publisher.
- The edge does not keep a second bill. WHIP/WHEP become relay sessions when the edge dials with the participant token. Counting those sessions again on the edge would double-charge.

## User journey & surfaces

No new UI because limits are host configuration and a refusal the client already has to handle (`429` on the mint, a relay close on a session).

- **Limits off (default):** mint, join, publish, and subscribe behave as they do now.
- **Owner over the mint rate:** `429` `mint_limited` before a signature. A second owner still mints.
- **Owner over sessions or pulls:** the new session or subscribe is refused. Sessions already up stay up, including another tenant's.
- **Owner over the payload bucket:** the session that crossed is closed, or only new work is refused, whichever fork the parent accepts. Other tenants stay up.
