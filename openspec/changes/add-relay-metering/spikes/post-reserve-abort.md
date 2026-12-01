# Post-reserve write_frame abort

Review `007e714d` accepts the partial FETCH seam in `ed6638ea`. This row is the reachable abort that review `e5192fc6` left open. It is a local `group::Producer::write_frame`. It is not a FETCH and it does not open a WebTransport SETUP.

`write_frame` drops the group lock, then calls `reserve`. The reserve callback lets the ledger open the permit, then calls `Handle::abort(Error::Cancel)` on a clone of that writer's handle. The book mutex and the re-entry guard are already clear. The callback does not release, commit, or edit ledger fields. Abort takes the group lock after the account lock has been released. `commit_abort` does not call the meter.

The relock `modify` then returns `Error::Cancel`. The existing error arm releases the full reserved size once and returns before canonicalize, store, and commit. A second `write_frame` on the same producer returns `Error::Cancel` before reserve, so the trace does not gain a second reserve or a second release. `next_index` is not asserted. The producer is not `Clone`, and this probe does not invent a private index race.

## Bytes

Owner cap 64. One 8-byte frame `0xA1` at range 0.

| callback | range | len | flow |
| --- | --- | --- | --- |
| reserve | 0 | 8 | ingress |
| release | 0 | 8 | ingress |

Commit, settle, and park stay empty. Committed 0. Settled 0. Released 8. Debt 0. Residue 64. Active 0. `assert_settled_books` holds. The subscriber poll does not observe a stored frame. It accepts a missing group, an empty finished group, or a read error, and it rejects a stored frame or a still-open frame.

Owner B is a second book and a second group. It commits 4 bytes `0x77` at range 0. Release 0. Debt 0. Residue 4. Owner A's counts stay at committed 0 and released 8.

## Not claimed

No WebTransport SETUP. No wire FETCH. No `next_index` movement. No production pause. `fail_next_chunk` and `write_frames` are not this path. Canonical size-conflict refund stays the accepted `892a88ce` case. Not a full gate. Production pin stays `4a6f522483168ace392718d68b58a402533c897d`. Frozen 27 patch bytes are unchanged, including partial-fetch `9687184fc82b7a6b37ac73363150bc3e0721fead647a7044858d88c16caa3e06`.

## Still open

- WebTransport datagram injection composition is narrowly accepted in [review02c7682f](../reviews/review02c7682f.md). Iroh composition and tagged handoff attribution remain finite carry-ins; no full matrix acceptance or Phase C implementation authorization. Preserve `c6cc42da`.
- Iroh payload weak-abort: landed in [iroh-quota-abort.md](iroh-quota-abort.md). Loopback lite-06. The gate is held for `IrohSessions::run`. A's reader closes `Cancel`. B receives 32 bytes `0xA5`. A reconnects after the book allows the size. Do not rerun it as a new proof.
- Export, debt retention bounds, and enforcement. Phase C. Not started.

## Job

Framework `dorje@100.121.90.25`. rustc 1.98.1. `CARGO_BUILD_JOBS=1`. `--offline`. `CARGO_TARGET_DIR=/tmp/moq-hook-target`. `RUSTUP_TOOLCHAIN` unset. Slot `/tmp/mj132-slot-held`, released `2026-12-01T07:27:28Z`.

`moq-4a6f52248-post-reserve-abort.patch` SHA-256 `8303b4d8b70dd16c32786146c58e357b9d4a6af09802f1bcc06ce849faac4b62`. Apply `-p1` after frozen partial-fetch.

```
cargo run --offline --features hook-spike -p moq-net --bin post_reserve_abort
```

The binary calls only `hook_spike::post_reserve_abort`.

- `2026-12-01T07:27:17Z`–`07:27:27Z` `CARGO_STATUS=0`. Printed `post-reserve-abort reserved=8 released=8 committed=0 debt=0 second_before_reserve=1 other_committed=4 other_released=0`.

`/tmp/moq-admit` was removed. The target directory stayed.
