# ADR 0021 — Relay tenant limits

**Status:** Proposed. Contract only. No relay code, no moq fork, no deploy.
**Date:** 2026-11-28
**Change:** [`add-relay-metering`](../../openspec/changes/add-relay-metering/proposal.md)
**Node:** `mjolnir-rurh.4`
**Supersedes the fork in:** `5a9653cc`. Review `0f2cd346` sent that text back. This revision is the one a fresh review should read.

## Decision

1. The tenant key is the canonical owner segment of a root `assess` already verified. Room attribution is the full root, protected `t/<owner>/<room>` or open `t/<owner>/~open/<room>`. Quotas add across both. There is no second login and no kind claim.
2. Bytes are moq model payload at pin `4a6f522483168ace392718d68b58a402533c897d`, not socket bytes and not `Session::stats`. The existing WHIP `Limit` stays a per-publisher safety rail. `stats::Registry` is not attached. `Meter`, `Scope`, and `Delivery` are crate-private on this pin, so billing waits on the observer in `spikes/stats-hooks.md`. That observer is not implemented here.
3. A reserve that does not fit drops the chunk, records it as dropped, and closes the session whose reserve failed. Accepted ingress overshoot is 0. Settled egress overshoot is 0 only with reserve plus release of undelivered bytes. An acknowledgement-only callback does not promise one frame. A finished transfer of `N` bytes is `N`, not `N` plus one.
4. Counters are one fixed struct per owner, capped by `MJOLNIR_RELAY_MAX_OWNERS`, plus a capped room breakout. Rows are not evicted in process. They live in the relay process and the mint process. They are not the typed log. A snapshot exports them.
5. Enforcement is off until `MJOLNIR_RELAY_LIMITS=true`. Relay numbers are startup-only. The mint validates the same names per call. When the flag is on, a missing number refuses new work for every tenant. It does not fall open and it does not revoke the host.
6. The mint reserves a success token after owner resolution and before the key read, commits it on signature success, and releases it once on failure. A separate in-flight cap bounds failed sign work.
7. Parent trial values, disabled by default, not a capacity promise: mint 120/min burst 120, sessions 64, pulls 48, ingress 32_000_000 bit/s, egress 64_000_000 bit/s, burst 2000 ms, room breakout 64. Byte bursts are 8_000_000 and 16_000_000. Design choices sitting with this ADR for review: 4096 owner rows, 4 in-flight mints, a 60 second export.

## Consequences

- A process restart zeroes the account and the buckets and changes the export generation. Reconnect does not. This node does not write a ledger.
- The edge must not count the same MoQ session again. A pooled connection is one relay session.
- WebTransport session lifetime is `moq-relay` `supervise`, not `spawn_web_decider`. Iroh session lifetime is local `run`. Payload enforcement cannot ship on this pin without the observer.
- Implementing the observer, the mint, or the relay buckets is a later change, after this contract is accepted.
