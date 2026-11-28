# ADR 0021 — Relay tenant limits

**Status:** Proposed. Contract only. No relay code, no deploy.
**Date:** 2026-11-28
**Change:** [`add-relay-metering`](../../openspec/changes/add-relay-metering/proposal.md)
**Node:** `mjolnir-rurh.4`
**Parent fork:** numeric thresholds, and what a payload-bucket overrun does. Named in the design. Not chosen here.

## Decision

1. The tenant key is the canonical owner segment of a root `assess` already verified. Room attribution is the full root, protected `t/<owner>/<room>` or open `t/<owner>/~open/<room>`. Quotas add across both. There is no second login and no kind claim.
2. Bytes are moq model payload bytes at pin `4a6f52248`, not socket bytes. The existing WHIP `Limit` stays a per-publisher safety rail. It is not the tenant meter. `stats::Registry` is not attached, because it stores one row per broadcast path (`spikes/stats-hooks.md`).
3. Counters are one fixed struct per live owner, plus a capped room breakout. They live in the relay process and the mint process. They are not the typed log.
4. Enforcement is off until `MJOLNIR_RELAY_LIMITS=true`. When the flag is on, a missing number refuses new work for every tenant. It does not fall open.

## Consequences

- A process restart zeroes the account and the buckets. Reconnect does not. This node does not write a ledger.
- The edge must not count the same MoQ session again.
- Parent still has to set the caps and pick the overrun behavior before a deploy.
