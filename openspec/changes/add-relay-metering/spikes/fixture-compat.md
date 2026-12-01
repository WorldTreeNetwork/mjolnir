# Fixture compat compile

Review `80e5a965` accepts the finite behavioral matrix except two scratch integration defects. This successor gates the receipt, injection, and outcome statements, and restores `handoff_ids` as a projection of `handoff_rows`. `spike-fixture = []` stays off the default feature set. No accounting matrix was rerun. Pin `4a6f52248` is unchanged. The thirty frozen patches stay byte-identical.

The parent file `bddd8da4f833226f787692c787ad73930a2d5fa2b19d484c22e84468f0e91fe0` did not apply. Hunk 1 of `publisher.rs` matched at 3074. Hunk 2 failed at 3095. The `datagram_compose.rs` hunk failed at 78 because `handoff_rows` is space-indented. The canonical diff is the same intended edit against the clean thirty-overlay postimage.

Successor `moq-4a6f52248-fixture-compat.patch` SHA-256 `e2b448e92d40b2b9e6255316dcb40532571c2b445bcabb4e519a3d44bf0188e8` (1497 bytes). Apply `-p1` after frozen datagram-iroh `2daf63cc7dfce859b978845802b5503d3ea590617faeec913980883e15f13d5e`.

## Commands

Framework `dorje@100.121.90.25`. rustc 1.98.1. `CARGO_BUILD_JOBS=1`. `--offline`. `CARGO_TARGET_DIR=/tmp/moq-hook-target`. One cargo at a time. Slot claimed `2026-12-01T08:59:52Z`, released `2026-12-01T09:01:00Z`. Scratch trees removed. Target kept.

```
cargo check -p moq-net --offline --lib --features async
cargo test --offline --no-run --test datagram_compose
```

The check is the moq workspace after the thirty plus this successor, feature `async` only. The test target is the scratch relay with frozen product overlays, `spike-fixture` on `moq-net` and `moq-relay`, and the retained `datagram-compose.rs`. `--no-run` compiles that target and does not execute it.

- `2026-12-01T08:59:52Z`–`09:00:10Z` `CHECK_STATUS=0`. `cargo check -p moq-net --offline --lib --features async` finished in 17.56s. No other feature-off defect.
- `2026-12-01T09:00:10Z`–`09:01:00Z` `NORUN_STATUS=0`. `datagram_compose` compiled in 50.34s. Binary `datagram_compose-a4cc56019fa40ac7`.

## Still open

Full feasibility acceptance is a fresh review of this compile, not this note. Phase C is not started. No product carry.
