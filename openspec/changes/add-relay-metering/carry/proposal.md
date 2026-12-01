# Production carry proposal

Preparation only. Parent decision on `mjolnir-rurh.4` at 2026-12-01 09:09, after independent finalcheck `344b4cb5` accepted scoped hook feasibility of the 31 overlays on exact `5e37a0dd`. This document does not move the production pin, edit `native/mjolnir_relay/Cargo.toml`, edit `native/vendor`, publish upstream, or deploy.

Manifest: [`reviews/review5e37a0dd-independent-finalcheck.md`](../reviews/review5e37a0dd-independent-finalcheck.md). Finite seams: [`reviews/reviewcf83d67b.md`](../reviews/reviewcf83d67b.md). Contract: [`docs/decisions/0021-relay-metering.md`](../../../../docs/decisions/0021-relay-metering.md). Design and stages: [`design.md`](design.md). Split: [`runtime-vs-fixture.md`](runtime-vs-fixture.md).

## Decision requested of the next architecture review

Carry moq as one private git revision of `https://github.com/moq-dev/moq` at base `4a6f522483168ace392718d68b58a402533c897d`, plus a reviewed runtime delta. Do not vendor the moq workspace. Do not enable `hook-spike`, `spike-fixture`, or `resolving-hold` by default. Do not substitute the fixture Book for the production owner book.

Activation is a later parent act. Until that review accepts this proposal, the relay keeps rev `4a6f52248` and `MJOLNIR_RELAY_LIMITS` stays off unless it is exactly `true` with phase exactly `mint_iroh`, which remains the accepted Phase B scope at `3cf09e91171880528a06fd3836a34c7b67bd509c`.

## What ships later, and what does not

Ships, behind the flag, after activation review: registry-free observer accounting, verified-owner account id, lite-06 profile before listen, setup-owned admission, pull gate, datagram demand and route queue, payload reserve/commit/release/settle, session close of the offending reader, and a product owner/room book with snapshot export.

Does not ship: `hook_spike`, `datagram_compose` injection and trace, `handoff_ids`, report-pause, `charge_known`, historical `subscribe_refused_gen`, resolving-hold generation probe, partial-fetch and model-chunk bins, and every `required-features` test target. Those stay in `spikes/` as regression evidence. A supporting test may call the production observer. It may not turn a scratch feature on for the default build.

## Rollback

Activation commit reverts to rev `4a6f52248`, drops the private `[patch]` if one was used only for the transition, and leaves the flag off. Restart zeroes the in-process book. There is no ledger to migrate. Vendored `moq-webrtc` stays the copy already in-tree at the same upstream revision so crate identity does not fork.
