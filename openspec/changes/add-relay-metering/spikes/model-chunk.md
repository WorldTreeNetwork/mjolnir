# Evidence index after 49945731, and the model-chunk slice

Review `49945731` accepts `aeb28012`: a displaced datagram route drops its raw queue once, and a held consumer recovers `0xC6` at `3_000_000` MICRO after `pending_drop` / `deadline`. The R3 guard (`506ff8fb`), scale-less delivery (`f2f9601b`), and the timed-queue positives (`73f537b9`, `0924b776`, `49945731`) stay inside those reviews. This is not a full meter, not every R3 schedule, and not a pin move. `mjolnir-rurh.4` stays open.

Fresh review [review328fc3f7](../reviews/review328fc3f7.md) accepts the model-chunk increment at its local ingress seam and corrects this index. The successor [reviewed6638ea](../reviews/reviewed6638ea.md) accepts partial FETCH/parked-operation byte cancellation at the scripted lite-06 RequestServe seam; local producer Drop alone is not that proof.

The rows below are the finite list from review `8827e8f8` of `bbe809e6` (and `e521f1a1`), minus every later accept. They are not a new wishlist.

## Closed inside the recorded seams

1. Verified account composition. Full 32-byte owner table `8390c00d`. Full-owner WebTransport ingress `d8c0f593` of `098d0365`. Same book is not a quota ledger.
2. Accepted pull occupancy and refusal lifetime seams (not partial-FETCH cancellation byte accounting). Pull slot `f03bbb40`, historical refusal `9efab972`, gate `1819530c`, proof `e069c4cc`, resolving hold `389c2942` (`ce43705e` accepts the held query only), datagram guard `dc6bdbac` (`506ff8fb`), scale-less marker, post-answer MICRO, early provisional queue, and replacement plus deadline recovery. Payload-quota weak abort on negotiated lite-06 WebTransport is `e56a78ea` (`d3baa693`). Do not rerun it.
3. Direct scripted datagram size rejection and injected send-Err, with an unaffected scripted reader: `c6cc42da` (`c1742201`). Not a negotiated composition.
4. Two Writer frame reservations, scripted partial-write tail, and terminal settlement: `a385d657` (`4e68b6f3`). Canonical size-conflict refund and scripted scatter/buffered write-error then Drop: `892a88ce`. Retained Terminal after setup release: `19b47dce` (`8827e8f8`). `write_frames` is test/fuzz-only at this pin and is not a production gate.

5. Local model multi-chunk partial acceptance, over-burst and residue refusal, WrongSize ordering, unfinished producer Drop and subsequent group charge: `328fc3f7`, reviewed in `review328fc3f7.md`. This is a 64-byte frame larger than the 48-byte budget and 20-byte burst, not a multi-segment allocation proof.

6. Partial FETCH cancellation through actual RequestServe<FetchServe>, with injected window/ACK: `ed6638ea`, reviewed in [reviewed6638ea](../reviews/reviewed6638ea.md). Ingress 32 committed, egress 8 settled/24 released, debt 0, one pull open/close, independent subsequent owner 4/4. No real WebTransport SETUP or negotiation run.

7. Reachable post-reserve `write_frame` abort: `7b15454a`, now narrowly accepted in [review7b15454a](../reviews/review7b15454a.md). One ingress reserve of 8 at range 0, one release of the same 8-byte permit, commit 0, debt 0. The second write returns Cancel before reserve; independent owner B commits 4 and releases 0. Local model seam only; no next_index race, FETCH or WebTransport SETUP claim. Landing alone was not acceptance.

8. Iroh payload weak-abort: `8e1c1600`, narrowly accepted in [review8e1c1600](../reviews/review8e1c1600.md). Negotiated loopback lite-06 closes only the refused reader with Cancel; A publisher and both B sessions remain open, B receives 32 bytes. Setup/pull cleanup deltas are once-only. A reconnect receives cached 0xA5 then newly produced 0xB6 after disarm. No public-network, full-ledger or datagram-composition claim.

9. Negotiated WebTransport datagram composition: `02c7682f`, narrowly accepted in [review02c7682f](../reviews/review02c7682f.md). Verified remote ingress 32 once, pre-send injected egress release 32 once, other peer receives actual payload and commits 32, outstanding 0. Not an actual transport Err or Iroh composition.

## Source invariants

- `frame::Producer::write` reserves the chunk that is about to be stored, at the byte offset already written. It does not reserve the declared size. `Error::WrongSize` returns before that reserve when the chunk is longer than `remaining`.
- A refused reserve (`None`) calls `refuse` and does not `release`. Residue is unchanged.
- Ledger `deny_over` runs before `open`. A chunk with `len > deny_over` is over-burst even when `len <= residue`. A chunk with `len <= deny_over` and `len > residue` is exhaustion. `len > deny_over` is strict, so a chunk equal to the burst is not over-burst.
- `Book::refill` can raise residue without retiring `committed_total`. `assert_settled_books` then fails because it still counts those commits against the cap. This slice does not refill.
- Dropping an unfinished `frame::Producer` aborts that group with `Error::Dropped` (`cancel_on_drop` is false). It does not walk the meter. Committed chunks stay committed. The unwritten declared tail was never a permit, so release stays 0 and debt stays 0. That is not the Writer path, where a reserved frame releases its unwritten tail and parks the written prefix.
- In `group::Producer::write_frame`, the changed-index/finished conditional after successful relock is defensive under the current ownership invariant: the non-Clone Producer exclusively writes its own GroupState; shared-content producers have separate GroupStates, not shared next_index/outcome. Only that Producer advances next_index or finishes that copy. An abortable Handle can close that state during reserve; that path is the `modify` error arm and is exercised by [post-reserve-abort.md](post-reserve-abort.md). The conditional was not raced. Canonical size-conflict refund stays a different accepted case.
- Queue `Ok` while a datagram is dropped is still not `Err` and not a refund. `sent == 1` is still the publisher send, not a client delivery.

## Still open

- Finite carry-ins: one targeted Iroh datagram composition and tagged handoff attribution, as bounded by [review02c7682f](../reviews/review02c7682f.md). Three process-wide construction ids do not establish a leak or an idle sender. Preserve the accepted WT injection and scripted `c6cc42da` rows. Phase C planning is ready; full feasibility acceptance and implementation authorization are not supplied.
- Export, debt retention bounds, and enforcement. Phase C. Not started. Full feasibility is not accepted.

## This slice

Successor only, `-p1` after frozen route-replace `2e6b2260e6955f3a02b1e18f8f7b44644d5cea2f96a01187746cd06b20145f5e`. The twenty-five accepted patch bytes are unchanged. Production pin stays `4a6f522483168ace392718d68b58a402533c897d`. No `hook-spike` on the committed pin.

`moq-4a6f52248-model-chunk.patch` SHA-256 `5fc3079d723fafb77a3e34e5e696eb0ba9d5245e7e0930c862dbc4be8b25413e`. It adds `model_chunk` and `hook_spike::model_chunk_partial_then_cancel`. The binary calls only that function. It does not rerun `hook_spike::run`.

The frame is declared 64 bytes on `frame::Producer::write`, with cap 48 and burst 20:

- 16 bytes `0x11` commit. Residue 32. Release 0.
- 24 bytes `0x44` are over-burst (`24 > 20` and `24 <= 32`). `Error::Cancel`. Residue stays 32. Nothing stored.
- 16 bytes `0x22` commit. Residue 16.
- 20 bytes `0x33` fit the burst and miss the residue. `Error::Cancel`. Residue stays 16.
- 8 bytes `0x55` commit. Residue 8. Committed 40. Remaining 24.
- 32 bytes `0x66` are `Error::WrongSize` before reserve. Refused count does not grow.
- The untagged subscriber reads `[0x11; 16][0x22; 16][0x55; 8]` and then parks.
- Drop of the producer leaves committed 40, released 0, debt 0, residue 8, active 0. The next read is `Error::Dropped`. The 24-byte tail was never reserved.
- A later group commits 4 bytes `0x77`. Committed 44, residue 4, released 0. The account survived the group abort.

## Job

Framework `dorje@100.121.90.25`. rustc 1.98.1. `CARGO_BUILD_JOBS=1`. `--offline`. `CARGO_TARGET_DIR=/tmp/moq-hook-target`. `RUSTUP_TOOLCHAIN` unset. One cargo process per attempt. Slot file `/tmp/mj132-slot-held`.

- `2026-12-01T05:21:07Z`–`05:21:15Z` `CARGO_STATUS=101`. `Poll<Result<Option<Consumer>, Error>>` is not `Debug`.
- `2026-12-01T05:22:05Z` `CARGO_STATUS=101`. A refill made residue + committed exceed the cap (`48` vs `80`). The assertion was not weakened. The refill was removed.
- Builder-reported, not independently rerun: `2026-12-01T05:23:11Z`–`05:23:15Z` `CARGO_STATUS=0`. The `cargo run` binary `model_chunk` printed `committed=44 released=0 parked_tail_unreserved=24`.

This is a binary assertion run, not a test-harness pass count. Exact source and clean-apply recipe are recorded in [the review](../reviews/review328fc3f7.md).

`/tmp/moq-admit` and `/tmp/moq-model-base` were removed. The target directory stayed. The laptop driver applies this patch after route-replace; its filter is still the six datagram tests, which do not enable `hook-spike`.

```
cargo run --offline --features hook-spike -p moq-net --bin model_chunk
```
