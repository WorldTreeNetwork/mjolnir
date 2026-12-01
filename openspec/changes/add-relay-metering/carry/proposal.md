# Production carry proposal

Preparation only. Parent decision on `mjolnir-rurh.4` at 2026-12-01 09:09, after independent finalcheck `344b4cb5` accepted scoped hook feasibility of the 31 overlays on exact `5e37a0dd`. This document does not move the production pin, edit `native/mjolnir_relay/Cargo.toml`, edit `native/vendor`, publish upstream, or deploy.

Manifest: [`reviews/review5e37a0dd-independent-finalcheck.md`](../reviews/review5e37a0dd-independent-finalcheck.md). Finite seams: [`reviews/reviewcf83d67b.md`](../reviews/reviewcf83d67b.md). Contract: [`docs/decisions/0021-relay-metering.md`](../../../../docs/decisions/0021-relay-metering.md). Design and stages: [`design.md`](design.md). Split: [`runtime-vs-fixture.md`](runtime-vs-fixture.md).

## Decision requested of the next architecture review

Parent choice on C1: the carry is a repository-contained package. CI fetches the already-public base `4a6f522483168ace392718d68b58a402533c897d` from `https://github.com/moq-dev/moq` and applies a checked runtime patch that will live in this repo. There is no private fork and no unpublished rev. A commit that exists only in an author's Git object store is not a base. This amendment does not add that patch and does not change production Cargo.

Do not enable `hook-spike`, `spike-fixture`, or `resolving-hold` by default. Do not substitute the fixture Book for the production owner book.

`MJOLNIR_RELAY_LIMITS_PHASE=mint_iroh` stays the accepted partial phase at `3cf09e91171880528a06fd3836a34c7b67bd509c`: mint buckets and Iroh session admission only. The later full-enforcement phase is a different token, `owner_book`. It is not configured by this amendment. Omitted, `full`, and any other string still fail closed for new work. They do not turn on unimplemented dimensions and they do not mean `mint_iroh`.

## Packaging

Construction, artifact acceptance, and product wiring are different gates.

1. Construction is not authorized by this amendment. When a parent authorizes it, the runtime patch is `carry/runtime.patch`. It is the stripped runtime column from [`runtime-vs-fixture.md`](runtime-vs-fixture.md), not the 31 evidence overlays. `apply-evidence.sh` checks those overlays. Its success is not artifact acceptance.
2. Artifact acceptance is a clean CI job. It clones this repo, fetches the public base by hash, rejects a dirty or mismatched tree, applies `runtime.patch` with `patch --batch --fuzz=0`, and builds a source closure. A CI-only `[patch."https://github.com/moq-dev/moq"]` redirects every package that still requests that source, including transitives (`moq-json`, `moq-quic`, `moq-sock`, and every other name `cargo metadata` lists), onto that closure. `moq-webrtc` is the exception: its only path is `native/vendor/moq-webrtc`, ingest delta included. The closure's `rs/moq-webrtc` is not patched in. `iroh-live` stays `747b1bd`. The relay manifest constraint on `iroh` is caret `1.4.1`; the committed lock has resolved registry `1.5.0` since `26e74f41`. That resolution stays. Do not downgrade the lock or the scratch closure to 1.4.1. Caret compatibility is not a claim about transport behavior. Those manifests resolve moq crates through the same patch source, so they do not keep a second copy. The job fails unless each shared moq crate has one package id. It also fails if `runtime.patch` touches `rs/moq-webrtc`, if `spike-fixture` is a default feature, or if feature-off `moq-net` (`--features async` only) or the scratch relay consumer does not compile. The recorded result is the base hash, the runtime-patch SHA-256, and a hash of the constructed tree. No production `Cargo.toml` or lockfile is edited in that job.
3. Product wiring starts only after that artifact record is reviewed. It is a separate acceptance from construction. Publication of a fork is not a step. Deploy is not a step.

Construction after `e6da96fc` wrote `runtime.patch`, `test-overlay.patch`, and [`artifact.md`](artifact.md). That record is waiting for artifact acceptance. It does not change production Cargo.

## Rollback and retirement

Rollback restores the production manifest, lock, and patch set to pin `4a6f52248`, leaves `native/vendor/moq-webrtc` as it is, and turns the flag off. It does not apply old receipts to a new book.

Retirement removes `runtime.patch` and the patch table only when a newer public upstream commit already contains the accepted runtime behavior, the same single crate identity, and this webrtc path. A private rev is not a retirement condition.

## What ships later, and what does not

Ships, behind the flag, after activation review: registry-free observer accounting, verified-owner account id, lite-06 profile before listen, setup-owned admission, pull gate, datagram demand and route queue, payload reserve/commit/release/settle, session close of the offending reader, and a product owner/room book with snapshot export.

Does not ship: `hook_spike`, `datagram_compose` injection and trace, `handoff_ids`, report-pause, `charge_known`, historical `subscribe_refused_gen`, resolving-hold generation probe, partial-fetch and model-chunk bins, and every `required-features` test target. Those stay in `spikes/` as regression evidence. A supporting test may call the production observer. It may not turn a scratch feature on for the default build.

Restart zeroes the in-process book and bumps `process_generation`. Old receipts are rejected. They are not settled and not refunded into the new book. There is no ledger to migrate. `NOTICE` is unchanged until a reviewed product wiring commit, and that line cites the public base plus the in-repo patch hash, not a fork URL.
