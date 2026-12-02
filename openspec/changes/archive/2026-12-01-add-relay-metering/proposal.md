# add-relay-metering

Node `mjolnir-rurh.4` (relay-limits-metering), parent `mjolnir-rurh` (platform-calls). Rigor: change. Depends on folded `mjolnir-rurh.3` (relay-room-auth).

**Status: FOLDED 2026-12-01** into living spec [`relay-metering`](../../../specs/relay-metering/spec.md); archived here. Not deployed, not enabled.

Status before fold: ACTIVE BUILD, implemented and locally accepted; ready for the parent to fold.
- **Default off.** No deployment, no operator enablement, no upstream publication. `mint_iroh` stays the partial phase.
- **Full local product gate:** accepted at `c9addc9f` (tests `5700a620`), [reviews/reviewc9addc9f-full-product-gate.md](reviews/reviewc9addc9f-full-product-gate.md) (`c21f6833`).
- **Acceptance chain:**
  - architecture `eb88c59b` ([review](reviews/revieweb88c59b-architecture-advise.md))
  - runtime artifact `7c5e6da2` (accepted for activation `7fb9b922`)
  - product core `22946d50` ([review](reviews/review22946d50-product-core.md))
  - enforcement and setup-account successor `13f96fd5` ([review](reviews/review13f96fd5-product-successor.md))
  - relay export `9a130124` ([review](reviews/review9a130124-product-export.md))
  - mint `850afecc` ([review](reviews/review850afecc-product-mint-export.md))
- **Pre-fold packaging.** The production moq carry now lives at `native/mjolnir_relay/carry/` (byte-identical patches, graph, gate, verifier, and a production-only `reproduce-runtime.sh`), so archiving this change does not break the build. This change's `carry/` keeps the full history and the test overlays.
- **Status record:** [final-status.md](final-status.md).

Historical (the contract stage; superseded by the status above, not an active instruction): Contract and feasibility only. No relay, mint, roster, page, or moq edit until a fresh review accepts this revision.

Roster product at `fb9f7367` is in review. This change does not edit it.

## Why

A signed-in owner can mint without a rate limit, and a tenant can open sessions, pulls, and media with no tenant cap. The only live cap is the per-WHIP-publisher ingest rail at `INGEST_CAP_BPS` (2_500_000), which closes one publisher that ignores REMB. It is not a tenant quota, not a pull cap, and it does not record bytes.

The bead assumed counters would go to the typed log. ADR 0010 is an application syslog bus. A log line per byte is an unbounded series. This node does not use it as the store.

Review `0f2cd346` of `5a9653cc` sent the contract back. Review of `8c8ebe42` accepted the negative public-hook proof and sent the boundary back. This revision names the reservation, settlement, datagram, admission, mint, and export rules from that review. It does not implement them. The positive hook is still unproved. An isolated scratch probe is allowed after this amendment is accepted. It is not a production pin change.

Parent decision on assessment `85245099`, option 1, recorded for fresh advise before any R1 implementation. Pull exposure means admitted relay service and payload. A pending local Subscriber and TRACK_INFO are not a positive acknowledgement. One over-cap request ends with terminal Unauthorized before any new payload from that request. Unrelated queries and other owners stay up. The same session can explicitly retry after capacity returns. Metadata authorization is unchanged. An independent datagram wire demand counts as a pull. A passive local handle does not. The active design does not use a session-wide refusal generation. The historical refusal patch stays as evidence. Lite-06 gains no proprietary field and the pin does not move. R2's session gate may be prepared as a state machine. Its code does not land until this clarification is accepted.

## What

- **Identity.** The tenant is the canonical owner in the verified moq-auth root, the same owner `Mjolnir.Relay.Mint` puts in `t/<owner>/...` from `sub`. No second authenticator, no `x-owner-id`, no body `owner_id`.
- **Room key.** Attribution uses the full root: protected `t/<owner>/<room>`, open `t/<owner>/~open/<room>` (ADR 0019). Quotas sum every root under that owner. The breakout is capped. A full breakout replaces an inactive room or collapses into the owner totals. `rooms_collapsed` counts those events, not distinct rejected roots.
- **Limits, off until the flag.** Parent trial values, not a capacity promise: mint 120/min burst 120, sessions 64, pulls 48, ingress 32_000_000 bit/s, egress 64_000_000 bit/s, burst 2000 ms (8_000_000 and 16_000_000 byte buckets), room breakout 64. Design choices for review: 4096 owner rows, 4 in-flight mints per owner. Unset `MJOLNIR_RELAY_LIMITS` means today's behavior, including the existing 2.5 Mbit/s WHIP rail.
- **Relay config is startup-only.** `settings()` reads the process environment once. The relay does not watch `relay.env`. The mint validates the same names on each call. A bad number fails closed for new work and does not reset residue. It is not emergency key revoke.
- **Bytes.** Reserve before ingress model commit or egress payload handoff. Count accepted ingress only after successful insertion; count observed delivered/taken egress once on settlement. Confirmed terminal unsettled remainder alone is refundable; never subtract settled totals. Publisher datagrams have their own insertion ingress; each reader has exclusive wire-handoff or local-take egress. Fetch is a pull. See design boundary rules; application frame reads and transport samples are not billing.
- **Hooks.** Public hooks are absent at the pin (negative proof in stats-hooks). The proposed registry-free observer and fallible setup-owned admission context require an isolated positive feasibility spike before payload/pull implementation. WebTransport reserves before SETUP OK and transfers the guard to supervision; an end callback alone is insufficient. Iroh owns its guard across setup/run. No production pin change is authorized by this contract.
- **Overshoot.** With reserve before commit and egress release on reset or loss, accepted ingress overshoot is 0 and settled egress overshoot is 0. An ack-only hook does not get a one-frame claim, because one `Delivery::deliver` can settle many frames. The session whose own reserve fails is closed. Other sessions stay. A completed transfer of `N` bytes is ingress `N` and egress `N` per relay reader.
- **Cardinality.** Owner maps are hard-capped and are not evicted, so a reconnect cannot receive a fresh burst. Export copies totals. Export does not drop the row.
- **Mint.** Reserve after owner resolution and before `key_mode` / `load_key`. Commit on signature success. Release once on failure. A separate in-flight cap bounds work against a broken signer. A failed mint does not consume a success token.
- **Export.** Periodic and final cumulative snapshots, with generation, units, and truncation. No per-byte log, no ledger, no credentials.
- **Isolation.** One tenant over a limit is refused or closed. Another tenant's mint, session, and pull continue. A pooled connection is one relay session.

## Impact

**As built:**
- `native/mjolnir_relay`: owner book, enforcement, export, product carry under `carry/`, and tests
- `lib/mjolnir/relay/{quota,quota_export,mint}.ex` and `lib/mjolnir/application.ex`: mint quota and the mint snapshot
- tests under `test/mjolnir/relay` and `test/mjolnir/api/relay_mint_router_test.exs`
- `docs/runbooks/edge-relay.md`, `NOTICE`, ADR 0021

No `native/vendor` edit, no moq pin move, no fork. Historical plan of the contract stage:

- This revision: contract docs, ADR 0021, and `spikes/hook-probe` (the public compile). Not `native/mjolnir_relay`, not `native/mjolnir_room`, not `native/vendor`, not a moq checkout edit.
- Later, only after accept: the observer in moq-net, the setup-owned admission context in moq-relay, then `lib/mjolnir/relay/mint.ex` and the relay admission path. The edge does not keep a second bill.

## User journey & surfaces

No new UI because limits are host configuration and a refusal the client already has to handle (`429` on the mint, a relay close on a session).

- **Limits off (default):** mint, join, publish, and subscribe behave as they do now.
- **Owner over the mint rate:** `429` `mint_limited` before a key read. A second owner still mints. A broken signer consumes failure-attempt credit (`429 mint_attempt_limited` when depleted); concurrent work hits `503 mint_busy`. Failed attempts refund success credit once.
- **Owner over sessions or pulls:** the new session or subscribe is refused with terminal Unauthorized before any new payload from that request. A pending local Subscriber or cached TRACK_INFO is not admission. Sessions already up stay up, including another tenant's and an unrelated info query. The publisher stays up when only the subscribe is over the pull cap. After the holder releases, an explicit retry on the same session can be admitted. An independent datagram wire subscription counts. A passive local datagram handle does not.
- **Owner over the payload bucket:** the session whose reserve does not fit is closed after the chunk is dropped, not charged. Other sessions of that owner stay up until their own reserve fails.
- **Owner table full:** a new owner is refused. Existing owners keep their residue.

Configuration bound: `MJOLNIR_RELAY_MAX_OWNERS` must be an integer in `[1, 4096]` in BOTH relay startup configuration and the mint per-call configuration. Values above 4096 are invalid, not an export-size override; fail closed using the established invalid-config behavior and retain last-valid state for outstanding reservations. This hard ceiling supports the fixed all-owner summary/export budget. Raising it requires a reviewed export-budget change.
