# Canonicalization after reserve, and scatter/buffered cancel

Scratch only. Production pin `3cf09e91171880528a06fd3836a34c7b67bd509c` is unchanged. Review `4e68b6f3` accepts the scripted writer remainder in `13d91114`. This note does not rerun that test. Setup-slot lifetime and verified identity stay separate. This is not a full gate.

## Reachable boundary

`Producer::write_frame` in the accepted hook reserves the stored size, drops the model lock, takes it again, and then calls `canonicalize`. A second copy that shares content and writes a different length hits `Content::row`'s size mismatch: `Error::ProtocolViolation`. That arm releases the permit once and aborts the group. The next `write_frame` on that producer returns before reserve, so it does not release again.

The revalidation arm (`next_index` changed, or the group already finished, between the two locks) uses that same release. This single-threaded call cannot change the index in that window. No concurrent gate was added.

`write_frames` still canonicalizes inside the batch lock and was not given this permit. That path is not this test. `fail_next_chunk` is not used.

## Writer cancel

`canon_conflict_and_scatter_cancel` also drives `Writer`. A 16-byte frame is reserved, then `poll_write` of a two-chunk `Buf` (`poll_write_buf` takes the first chunk). The scripted pipe accepts 8 and then errors. Release is 8 once. The held row is `(0, Egress, 16, 8)`. A second error does not release again. Dropping the writer parks the written 8 as debt and does not refund it.

A separate writer reserves 12, buffers 12 raw bytes, and flushes through a pipe that accepts 4. Release is 8 once. The held row is `(0, Egress, 12, 4)`. A later empty flush does not release again. Drop parks 4 as debt. Residue returns only the released amount, once. Committed and settled stay 0. Nothing calls ledger settle or release directly.

## Framework run

Slot claimed `2026-11-29T21:27:46Z`. Clean archive of pin `4a6f522483168ace392718d68b58a402533c897d` at `/tmp/moq-canon-9fd7`. Ordered apply, all clean: hook `-p1` `2ab51db523f33dcbdc801c804ef3a272c79dc6f52eef2c9b8ef0d3fb2fe9e852`, wt-setup `-p0` `fe2153490aefe42f2b24e6ed6c16acbf531fd129a291a26c509c2a93bd151c1e`, fanout `-p0` `f8bcd9873461ecf7984b5985940a07af88b7f4fa8e12af0a58112d9629cc9873`, refusal `-p0` `f3032ea53b1cd0b1a316c859813f4ddd33b305c25e898c182bb6530d44806c81`, datagram `-p0` `c6cc42dae3e937dbe9ec48a693ff1c44d72c00993c245dffa265b27b12cc30c6`, chunk-remainder `-p0` `a385d6570cd3a74b5aac3a6e59e3561fa3ed45f85f9321d61ad37fc0b77c520d`, canon-scatter `-p0`.

First canon-scatter hash `9fd715ae1a749c92e76ebcb2230cbc29f016f8bd48b3f296695da8fc55c709c5` compiled to `CARGO_STATUS=101`. The only error was `E0369`: `assert_eq!` on `Poll<Result<usize, Error>>` because `error::Error` does not implement `PartialEq`. No accounting file was edited. The fixture comparison became `matches!`. Successor hash `892a88ce8d7f5e503a2d5205c7d1fb33c135eaebd46e419f3646834588463458`.

```bash
cd /tmp/moq-canon-9fd7
unset RUSTUP_TOOLCHAIN
PATH=/tmp/rust-1.98.1-root/bin:$PATH \
  CARGO_TARGET_DIR=/tmp/moq-hook-target \
  CARGO_BUILD_JOBS=1 \
  cargo test -p moq-net --offline --features hook-spike --lib canon_conflict_and_scatter_cancel -- --test-threads=1 --nocapture
```

`Finished test profile in 1m 04s`. Binary `/tmp/moq-hook-target/debug/deps/moq_net-04140146e0781a2c`. `test hook_spike::canon_conflict_and_scatter_cancel ... ok`. `1 passed; 3318 filtered out`. `CARGO_STATUS=0`. Log `/tmp/mj132-canon-892a.log`. The failed compile log is `/tmp/mj132-canon-9fd7.log`. Tree `/tmp/moq-canon-9fd7` and `/tmp/moq-canon-patches` removed. Target kept. Slot released `2026-11-29T21:33:40Z`.
