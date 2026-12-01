# Narrow recheck of 5e37a0dd: S1 and S2 fixture-compat seams

**Verdict: S1 and S2 are repaired. The named finite evidence is feasibility-ready at the seams review `80e5a965` already accepted.** This is not a completed meter. Phase C stays owed. `mjolnir-rurh.4` stays open. No product pin move, export, or deployment is authorized. Accepted behavioral rows are not reopened.

Exact target `5e37a0dd23a227a859ef05c81c7478273bc733a0`. Fresh review, no children, no Cargo. Runtime is builder-reported. Local work is the successor diff, frozen hashes, and the retained fixture call.

## S1 — repaired

`moq-4a6f52248-fixture-compat.patch` puts `#[cfg(feature = "spike-fixture")]` on `note_permit`, on the `injected_handoff_err` branch (including its release, outcome, and early return), and on both `note_outcome` statements (`send_ok` and `send_err`). The ordinary `send_datagram` success path (`note_sent`, `meter.datagram`) and the error path (`note_dropped`, `meter.release`) stay outside those gates. After the gates, those statements no longer name `receipt`, `self.handoff`, or `datagram_compose` when the feature is off. `datagram_compose` stays module-gated and `DatagramSend.handoff` stays field-gated in the frozen datagram-compose overlay.

`spike-fixture` is not a default feature. Frozen datagram-compose adds `spike-fixture = []` beside `test-support` and `resolving-hold`, not into a default feature list. Builder log: `rs/moq-net/Cargo.toml` line 41 is `spike-fixture = []`. The feature-off check used `--features async` only.

## S2 — repaired

The same successor adds `handoff_ids()` as `handoff_rows().into_iter().map(|row| row.id).collect()`. Frozen datagram-iroh defines `HandoffRow.id` as `pub u64` and replaces the old accessor with `handoff_rows()`. Frozen `spikes/datagram-compose.rs:353` still calls `moq_net::datagram_compose::handoff_ids()`. The retained fixture bytes are unchanged.

## Artifact identity

Successor SHA-256 `e2b448e92d40b2b9e6255316dcb40532571c2b445bcabb4e519a3d44bf0188e8` (1497 bytes). Apply `-p1` after the frozen thirty. Parent `bddd8da4` did not apply (publisher hunk 2 at 3095; datagram hunk at 78). This file is the same intended cfg gates plus the `handoff_ids` projection.

Frozen and still byte-identical:

- datagram-compose `256fca66f52141b425818662c5b1064bef6a56ea1f0e0fc41105811aaf97750f`
- datagram-iroh `2daf63cc7dfce859b978845802b5503d3ea590617faeec913980883e15f13d5e`

Pin `4a6f52248` is unchanged. No accounting matrix was rerun.

## Builder-reported compile (not rerun here)

Framework `dorje@100.121.90.25`, rustc 1.98.1, `CARGO_BUILD_JOBS=1`, `--offline`, `CARGO_TARGET_DIR=/tmp/moq-hook-target`. Slot `2026-12-01T08:59:52Z`–`09:01:00Z`. Scratch trees removed. Target kept.

- `2026-12-01T08:59:52Z`–`09:00:10Z` `CHECK_STATUS=0`. `cargo check -p moq-net --offline --lib --features async`, 17.56s. Feature `async` only; `spike-fixture` off.
- `2026-12-01T09:00:10Z`–`09:01:00Z` `NORUN_STATUS=0`. `cargo test --offline --no-run --test datagram_compose`, 50.34s. Binary `datagram_compose-a4cc56019fa40ac7`. Compiles the retained WebTransport fixture. Does not execute it.

No remaining compile defect is identified at these two seams.

## Still owed

Phase C still owes bounded production owner/room state, serialized checked residue/refill and configuration behavior, zero-residue new-work policy, retained outstanding/debt bounds and late settlement, session-scoped enforcement and production wiring, and bounded cumulative snapshot/export acceptance. The fixture Book is not that implementation. This note does not authorize a product pin change or an upstream publish.
