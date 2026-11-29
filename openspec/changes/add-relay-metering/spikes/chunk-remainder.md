# Multi-chunk writer remainder

Scratch only. Production pin `3cf09e91171880528a06fd3836a34c7b67bd509c` is unchanged. MoQ pin stays `4a6f522483168ace392718d68b58a402533c897d`. Hook hash stays `2ab51db523f33dcbdc801c804ef3a272c79dc6f52eef2c9b8ef0d3fb2fe9e852`. Review `c1742201` accepts the scripted datagram accounting in `31b30838`. This note does not rerun that test. It is not a full gate.

Not compiled. Packaging holds Framework for Hang and hog.

## What this fixture is

`multi_chunk_remainder` in `rs/moq-net/src/hook_spike.rs`. It uses `coding::Writer::frame`, `poll_flush`, and `into_terminal`. It does not call `Ledger` settle or release itself. The book only records what `Meter` forwards.

Quota is 30. The scripted pipe accepts 18 bytes across writes, then returns an error, and stays unacknowledged until a flag. That pipe is fault injection. It is not a live QUIC window and not the datagram `SinkError` test.

1. `frame(10)` reserves range 0. Those 10 bytes flush. `written` is 10. Settled is 0.
2. `frame(20)` reserves range 10. `frame(4)` returns false. Residue is 0, so nothing is reserved and nothing is released. `refused` contains the session account.
3. Flushing the 20 bytes accepts 8 and then errors. `release_unwritten` releases exactly 12, the unwritten tail of range 10. The held rows are `(0, Egress, 10, 10)` and `(10, Egress, 20, 8)`. Committed stays 0. This path reserves and later settles. It does not commit on accept.
4. `into_terminal` does not release that 12 again. `Terminal::poll` stays pending and settled stays 0.
5. Dropping the `Session` leaves both observation rows. The terminal still holds them.
6. The ack flag then settles 18: the written 10 and the written 8. It does not settle the released 12. A second poll settles nothing and releases nothing. Dropping the terminal leaves settled 18, released 12, and debt 0.

## Still open

Canonicalization and revalidation refund-once are not this test. Buffered and scatter cancellation are not this test. The model `create_frame` / `fail_next_chunk` case in `chunks_and_refund` is unchanged and is not this writer path.

## Ready command

Apply rows 1 through 6 from `combined-4a6f52248.md` onto a clean archive of the pin. Do not run this while packaging holds Framework.

```bash
cd <archive-plus-patches-1-through-6>
unset RUSTUP_TOOLCHAIN
PATH=/tmp/rust-1.98.1-root/bin:$PATH \
  CARGO_TARGET_DIR=/tmp/moq-hook-target \
  CARGO_BUILD_JOBS=1 \
  cargo test -p moq-net --offline --features hook-spike --lib multi_chunk_remainder -- --test-threads=1 --nocapture
```

Patch `moq-4a6f52248-chunk-remainder.patch` sha256 `a385d6570cd3a74b5aac3a6e59e3561fa3ed45f85f9321d61ad37fc0b77c520d`, strip `-p0`, after datagram `c6cc42da…`. `patch -p0 --dry-run` applied on the post-refusal `hook_spike.rs`.
