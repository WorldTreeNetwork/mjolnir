# Delegated datagram send failure

Scratch only. Production pin `3cf09e91171880528a06fd3836a34c7b67bd509c` is unchanged. MoQ pin stays `4a6f522483168ace392718d68b58a402533c897d`. Hook hash stays `2ab51db523f33dcbdc801c804ef3a272c79dc6f52eef2c9b8ef0d3fb2fe9e852`. Refusal patch `f3032ea53b1cd0b1a316c859813f4ddd33b305c25e898c182bb6530d44806c81` is unchanged. This note does not rerun the accepted refusal rows in review `e521f1a1`.

Framework ran this fixture once. That run is not a full matrix gate. Live queue saturation was not executed.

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

`moq-4a6f52248-datagram-send.patch` (`c6cc42dae3e937dbe9ec48a693ff1c44d72c00993c245dffa265b27b12cc30c6`, `-p0`, after the refusal patch). `PublisherConfig.version` is `lite::Version`, and `Publisher::new` calls `time::sim()`, which must run inside `kio::test`. The fixture uses `Version::Lite06`, drops the three senders and the three readers, and asserts the failed release is still exactly `[8]`.

`Log::fail_datagrams` is test-only. The three scripted `send_datagram` impls return `SinkError` and do not record a take. That is fault injection. It is not Quinn and not the in-memory queue.

`datagram_send_releases_unsent_once` is `#[cfg(feature = "hook-spike")]` in `lite/publisher.rs` tests. It calls `DatagramSend::send` on three delegated readers of one accepted 8-byte datagram:

- Ingress account stays committed at 8 and has no ingress release.
- After `delegate` and `poll_recv`, both reader egress books are still 0. The local take did not charge.
- `max_datagram_size` 0 returns `Ok` with no reserve and no release.
- The failing transport releases exactly `[8]` once, commits 0, and records no datagram. `send` still returns `Ok`.
- The other transport, which is the unchanged `Ok` path, commits 8 once, releases nothing, and records one datagram whose body contains those 8 bytes.

"Receives known N" here is that transport accept plus one egress commit of the payload length. It is not a second peer decoding the datagram.

The command that passed is in the Framework run section. It is one lib test:

```bash
cd <archive-plus-patches-1-through-5>
PATH=/tmp/rust-1.98.1-root/bin:$PATH \
  CARGO_TARGET_DIR=/tmp/moq-hook-target \
  CARGO_BUILD_JOBS=1 \
  cargo test -p moq-net --offline --features hook-spike --lib datagram_send_releases_unsent_once -- --test-threads=1 --nocapture
```

## Framework run

Slot marker was `released 2026-11-29T20:02:48Z after control-only`. Held from 2026-11-29T20:10:20Z. Released 2026-11-29T20:14:24Z. Tree `/tmp/moq-dgram-e317` removed. `/tmp/moq-hook-target` kept. Log `/tmp/mj132-dgram-e317.log`.

Clean `git archive` of `4a6f522483168ace392718d68b58a402533c897d`, then:

| order | sha256 | strip |
| --- | --- | --- |
| hook | `2ab51db523f33dcbdc801c804ef3a272c79dc6f52eef2c9b8ef0d3fb2fe9e852` | `-p1` |
| wt-setup | `fe2153490aefe42f2b24e6ed6c16acbf531fd129a291a26c509c2a93bd151c1e` | `-p0` |
| fanout | `f8bcd9873461ecf7984b5985940a07af88b7f4fa8e12af0a58112d9629cc9873` | `-p0` |
| refusal | `f3032ea53b1cd0b1a316c859813f4ddd33b305c25e898c182bb6530d44806c81` | `-p0` |
| datagram-send | `c6cc42dae3e937dbe9ec48a693ff1c44d72c00993c245dffa265b27b12cc30c6` | `-p0` |

`e317bd42` recorded the uncompiled patch `089d4cb3…`. Two compiles of later hashes exited 101 before this pass: `294653a9…` passed `crate::Version` into `PublisherConfig` (E0308), and `347df82f…` called `time::sim()` outside `kio::test`. Those were fixture fixes. The passing hash is `c6cc42da…`.

```bash
cd /tmp/moq-dgram-e317
unset RUSTUP_TOOLCHAIN
PATH=/tmp/rust-1.98.1-root/bin:$PATH \
  CARGO_TARGET_DIR=/tmp/moq-hook-target \
  CARGO_BUILD_JOBS=1 \
  cargo test -p moq-net --offline --features hook-spike --lib datagram_send_releases_unsent_once -- --test-threads=1 --nocapture
```

`Finished test profile in 25.35s`. `1 passed; 0 failed; 3316 filtered out; finished in 0.00s`. `CARGO_STATUS=0`.

The failure is `Log::fail_datagrams` returning `SinkError` from the scripted `send_datagram` into `DatagramSend::send`. It is not a full Quinn or in-memory queue. The test asserts ingress stays 8, the failed reader releases `[8]` once and commits 0, the unaffected reader commits 8 and records one datagram containing that payload, delegated `poll_recv` commits nothing before send, and dropping the senders and readers leaves that same `[8]` release.
