# Delegated datagram send failure

Scratch only. Production pin `3cf09e91171880528a06fd3836a34c7b67bd509c` is unchanged. MoQ pin stays `4a6f522483168ace392718d68b58a402533c897d`. Hook hash stays `2ab51db523f33dcbdc801c804ef3a272c79dc6f52eef2c9b8ef0d3fb2fe9e852`. Refusal patch `f3032ea53b1cd0b1a316c859813f4ddd33b305c25e898c182bb6530d44806c81` is unchanged. This note does not rerun the accepted refusal rows in review `e521f1a1`.

Not compiled. Packaging holds Framework for control-only diagnosis. No cargo was started.

## What is not a transport failure

Leave these labels as they are:

- Client `Error::FrameTooLarge` on a 65536-byte datagram is `Producer::push` before accept commits. It is not `send_datagram`.
- `append` returning `Ok(2)` on a 4000-byte datagram is the sequence number. It is not a queue error.
- The fanout case that allows one datagram-egress reserve and times out the second reader is a reserve refusal. Ingress stayed charged. Egress releases stayed 0.

## Boundary at `DatagramSend::send`

`rs/moq-net/src/lite/publisher.rs`, pin plus the hook patch. The function is unchanged by this spike.

1. A stamp that cannot be written returns `Ok(())` before reserve.
2. `body.len() > session.max_datagram_size().min(lite::Datagram::MAX_SIZE)` (1200) returns `Ok(())` before reserve. Nothing is committed and nothing is released. That is size rejection, not the refund arm.
3. `meter.reserve(..., Flow::DatagramEgress)` returning `None` calls `refuse()` and returns `Err(Cancel)`. `poll_send` then ends the subscription. That is not a transport error.
4. `session.send_datagram` `Ok`: `meter.datagram(n)` and `commit(permit, n)`. `n` is the payload length, not the encoded body length.
5. `session.send_datagram` `Err`: `release(permit, n)` once, then `Ok(())`. `poll_send` treats that `Ok` as one datagram handled, so the subscription stays up. The bytes were not committed.

Producer `accept` reserves `DatagramIngress` and commits it only after `push` succeeds. A later reader send failure does not release that ingress.

`Consumer::poll_recv` reserves `DatagramEgress` only when `delegated` is false. `delegate()` sets that flag and returns the scope the wire publisher bills. A delegated read must not commit, and the serve path must not commit a second time on top of a local take.

## Why a live full queue is not this arm

`Transport::send_datagram` does not block. The trait says a transport with no room drops a queued datagram, and accepting is not delivery. `Result::Err` is a session or transport failure.

- `transport/memory.rs`: a closed connection returns `Err`. A payload within `MAX_DATAGRAM_SIZE` `try_push`es and ignores a full queue. Anything else, including an oversized payload, returns `Ok(())`.
- `moq-tokio` `Connection::send_datagram`: `Err` is the connection already failed, `TooLarge`, or `Unsupported`. The comment on that send says a full buffer drops the oldest datagram and still returns `Ok`.

A saturated live queue is therefore not a deterministic `send_datagram` `Err`. Do not call it proof of the release arm. `TooLarge` can still race if the path MTU shrinks after the lite size check. That `Err` is a size failure at the driver, not queue saturation.

## Fixture

`moq-4a6f52248-datagram-send.patch` (`089d4cb37d3a7064928cc10ec172eba94172ccb9101dc05be0e3f54d16c5dc8a`, `-p0`, after the refusal patch).

`Log::fail_datagrams` is test-only. The three scripted `send_datagram` impls return `SinkError` and do not record a take. That is fault injection. It is not Quinn and not the in-memory queue.

`datagram_send_releases_unsent_once` is `#[cfg(feature = "hook-spike")]` in `lite/publisher.rs` tests. It calls `DatagramSend::send` on three delegated readers of one accepted 8-byte datagram:

- Ingress account stays committed at 8 and has no ingress release.
- After `delegate` and `poll_recv`, both reader egress books are still 0. The local take did not charge.
- `max_datagram_size` 0 returns `Ok` with no reserve and no release.
- The failing transport releases exactly `[8]` once, commits 0, and records no datagram. `send` still returns `Ok`.
- The other transport, which is the unchanged `Ok` path, commits 8 once, releases nothing, and records one datagram whose body contains those 8 bytes.

"Receives known N" here is that transport accept plus one egress commit of the payload length. It is not a second peer decoding the datagram.

Command, when a slot is free. Do not run it while packaging holds Framework:

```bash
cd <archive-plus-patches-1-through-5>
PATH=/tmp/rust-1.98.1-root/bin:$PATH \
  CARGO_TARGET_DIR=/tmp/moq-hook-target \
  CARGO_BUILD_JOBS=1 \
  cargo test -p moq-net --offline --features hook-spike --lib datagram_send_releases_unsent_once -- --test-threads=1 --nocapture
```

Readiness: source and patch apply (`patch -p0 --dry-run` on the post-hook `publisher.rs` and `test_transport.rs`). Not executed.
