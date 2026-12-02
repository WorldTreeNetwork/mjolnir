# ADR 0021 — Relay tenant limits

**Status:** Local product accepted by the independent full gate at `c9addc9f`; [review](../../openspec/changes/archive/2026-12-01-add-relay-metering/reviews/reviewc9addc9f-full-product-gate.md). Carry, owner book, enforcement and exports are accepted. Folded 2026-12-01 into living spec [`relay-metering`](../../openspec/specs/relay-metering/spec.md); deployment and enablement are unauthorized. `mint_iroh` remains partial. Earlier implementation-status statements below record the proposal history and are superseded by this disposition.
**Date:** 2026-11-28
**Change:** [`add-relay-metering`](../../openspec/changes/archive/2026-12-01-add-relay-metering/proposal.md) (archived 2026-12-01). Historical paths below that name `openspec/changes/add-relay-metering/` now live under that archive directory.
**Node:** `mjolnir-rurh.4`
**Supersedes the fork in:** `5a9653cc`. Review `0f2cd346` sent that text back. Review of `8c8ebe42` (`8e064cd5`) sent the boundary back. This revision answers that send-back. A fresh review should read this hash.

## Decision

1. The tenant key is the canonical owner segment of a root `assess` already verified. Room attribution is the full root, protected `t/<owner>/<room>` or open `t/<owner>/~open/<room>`. Quotas add across both. There is no second login and no kind claim.
2. Bytes are moq model payload at pin `4a6f522483168ace392718d68b58a402533c897d`, not socket bytes and not `Session::stats`. The existing WHIP `Limit` stays a per-publisher safety rail. `stats::Registry` is not attached. `Meter`, `Scope`, and `Delivery` are crate-private on this pin, so billing waits on the observer in `spikes/stats-hooks.md`. That observer is not implemented here.
3. A chunk that does not fit is not written, is counted as dropped, and closes the session whose reserve failed. A frame larger than the bucket may already have accepted earlier chunks. Zero overshoot means no accepted payload without a prior reservation. It does not mean acknowledgements arrive inside one frame time. Settlement counts observed delivery once. A FIN or a drop does not by itself refund. A finished transfer whose reservations all settle is `N`, not `N` plus one. That bound is not yet measured.
4. Counters are one fixed struct per owner, capped by `MJOLNIR_RELAY_MAX_OWNERS`, plus a capped room breakout. Rows are not evicted in process. They live in the relay process and the mint process. They are not the typed log. A snapshot exports them.
5. Enforcement is off until `MJOLNIR_RELAY_LIMITS=true`. Relay numbers are startup-only. The mint validates the same names per call. When the flag is on, a missing number refuses new work for every tenant. It does not fall open and it does not revoke the host.
6. The mint reserves a success token after owner resolution and before the key read, commits it on signature success, and releases it once on failure. Failure attempts are a separate budget, 60 per minute per owner, burst 10, taken before key work. In-flight sign work is 4 per owner and 32 process-wide. A busy refusal does not reserve. A monitor releases in-flight work if the caller dies. Flag off and flag on keep retained residue. A new rate refills at the old rate up to the change, then clamps.
7. Parent trial values, disabled by default, not a capacity promise: success mint 120/min burst 120, sessions 64, pulls 48, ingress 32_000_000 bit/s, egress 64_000_000 bit/s, burst 2000 ms, room breakout 64. Byte bursts are 8_000_000 and 16_000_000. Owner rows 4096 with no eviction. Export every 60 seconds, at most 4 MiB per batch, at most two pending snapshots.

## Consequences

- A process restart zeroes the account and the buckets and changes the export generation. Reconnect does not. This node does not write a ledger.
- The edge must not count the same MoQ session again. A pooled connection is one relay session.
- WebTransport session lifetime is `moq-relay` `supervise`, not `spawn_web_decider`. Iroh session lifetime is local `run`. Payload enforcement cannot ship on this pin without the observer.
- Implementing the observer, the mint, or the relay buckets is a later change, after this contract is accepted.

## Carry preparation (not activated)

Added 2026-12-01 after independent finalcheck `344b4cb5` accepted scoped hook feasibility of the 31 overlays on `5e37a0dd`. Parent decision on `mjolnir-rurh.4`: prepare the carry. Do not move the pin, wire the product, or deploy until a fresh architecture review accepts `openspec/changes/add-relay-metering/carry/` and the parent activates it.

The production book is the owner row in this ADR. The spike Book is not a substitute. Scratch features `hook-spike`, `spike-fixture`, and `resolving-hold` stay out of default features.

Amended after architecture send-back `10c20c7d`. Parent choice: no private fork. A later carry is an in-repo runtime patch applied by clean CI onto the public base `4a6f522483168ace392718d68b58a402533c897d`, redirecting every crate that requests that source, including transitives. `native/vendor/moq-webrtc` stays the only webrtc path and keeps the ingest delta. That artifact is accepted before any production Cargo change. `mint_iroh` stays the partial phase. Full enforcement, if later accepted, is phase `owner_book`, not a reinterpretation of `mint_iroh` or of the fail-closed token `full`.

Conservation is `reserved = settled + terminally_released + live_outstanding + parked_debt`. Slot release is not reservation end. A late live observation settles once and does not debit residue or refund. A snapshot copies and does not erase. Live receipts are at most 128 and 8_000_000 bytes per owner, 8_192 and 67_108_864 bytes per process. Parked aggregates are the same per-owner caps and 8_192 / 268_435_456 process-wide. Checked overflow refuses new reserves. Restart rejects the old generation and does not refund it.

Export bounds are parent `design.md` lines 172–182, including partial-batch discard. No new export design. No new lite-06 field.
