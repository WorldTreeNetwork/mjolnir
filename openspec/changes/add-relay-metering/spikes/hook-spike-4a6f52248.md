# Hook spike at moq `4a6f52248` (send-back 176a9fc9)

Scratch only. Production pin, `native/vendor`, mint, and Iroh admission at `3cf09e91171880528a06fd3836a34c7b67bd509c` are unchanged. The shared checkout `~/.cargo/git/checkouts/moq-71b39088639cef96/4a6f522` was not edited. The patch is `moq-4a6f52248-hook.patch` against that pin. Apply it to a copy, then from that copy:

```bash
export CARGO_TARGET_DIR="$MJOLNIR/native/mjolnir_relay/target"
export CARGO_BUILD_JOBS=1
cargo run --offline --bin hook_stream -p moq-net --features hook-spike
cargo run --offline -p hook-ext
```

Do not set `CARGO_INCREMENTAL=0`. That rebuilds from zlib and filled the disk on the previous review. `CARGO_TARGET_DIR` is the existing relay target. Do not cargo-clean it and do not start a second target. The clone for this run was `/tmp/moq-hook-4a6f522`. The 176a9fc9 rerun was incremental, one job, offline, on the existing relay target. Free space was 3.3 GiB before and 3.0 GiB after. `hook_stream` finished in about 12s. `hook-ext` finished in about 1s. Both exited 0.

```text
hook-spike pin=4a6f52248 matrix=asserted completed_debt=0
unresolved_drop_debt stays debt; it is not settled known-N
gated: webtransport setup is moq-relay connection ownership, not the web decider
gated: ietf fetch state machine and live QUIC datagram send are patched, not driven
batched write_frames is cfg(test) and is not a relay path
hook-ext settled=40 settle_calls=1 foreign_released=0 replay_released_delta=0 short_panic=0
```

`completed_debt=0` is only the known-N books (publisher, reader A, reader B, and the two later independent writers). It is not the drop-reset case. That case keeps 40 bytes of unresolved debt. The binary does not call `Reserve::settle` to clear it.

Warnings that do not fail either binary: unused `Delivery::frame`, unused `Scope::pulling`, unused `Ledger::rejected`, and missing docs on `Permit::{account,range,flow,len}` and on `Meter`. `missing_docs` is a warning in this crate.

## Send-back 176a9fc9

A permit that does not bind, or whose id was already accepted, is refused. The meter does not call `release` on it. Accepted ids live in one process set, so a replayed `Copy` of a settled permit is not a second reservation. `hook-ext` covers a foreign account, a short permit, a long permit, a foreign range, a foreign flow, and reuse of a permit that was actually settled. None of those calls panic, and none of them release the old row.

Rate credit is `residue`, capped at the burst. Reserve deducts once. Release of an unwritten tail returns that remainder. Settlement adds the cumulative and does not deduct residue again. Parked bytes stay outstanding debt and do not shrink the cap. `refill` raises residue only. Dropping the session while a `Terminal` still holds the hook leaves the row and the residue. A later ack settles 40 once. A failed ack returns `Ready(false)` on the next poll as well. Debt stays 40 and residue stays `cap - 40`.

This is still not one relay group fanned to two readers, and it is not a WebTransport connection proof.

## Send-back repairs

Permit ids are minted inside `Permit::issue(account, range, len, flow)` from a process counter that starts at 1. There is no public `Permit::tracked(u64)`. `id` is `pub(crate)`. A caller cannot choose an id. `Meter::reserve` accepts the permit only when `binds` matches that call's account, range, length, and direction. A mismatch is `release`d and the reserve returns `None`.

`rs/hook-ext` is a separate workspace crate, not a module of `moq-net`. Its `Reserve` impl calls `Permit::issue`. `cargo run -p hook-ext` drives `hook_spike::run_external`: a real `Writer` bills the external observer, flushes 40 bytes, becomes a `Terminal`, stays pending, then the shared gate moves to delivered. The terminal's poll settles 40 once (`settle_calls=1`). A second poll does not settle again. A second observer that issues `account + 1` is refused: `frame(8)` is false and those 8 bytes are released, not charged. The external crate cannot construct `Writer` itself (`lite` is private). The writer and the terminal stay in `moq-net`. The observer that mints and records the charge does not.

`Writer::into_terminal` releases the unwritten tail, then keeps the stream and the billing. `Terminal::poll` is what observes a later acknowledgement. `Ready(true)` means the written prefix was delivered and settled inside `Delivery::deliver`. `Ready(false)` means acknowledgement ended; the remainder is parked. Drop of a `Terminal` parks whatever is still open and does not reset the stream.

Plain `Writer` drop still resets the stream. It cannot observe a later ACK. Bytes the stream never took are released. Bytes it already took are parked. That parked remainder is unresolved debt. The ledger row is the memory. It lives as long as the observer keeps the row. The transport state does not survive the reset, so a later ACK, taken, or close of that writer cannot be observed. This is not settled known-N. Parent review of that bound is still required. The gate path above is the one that keeps the transport and settles from it.

## Matrix `hook_stream` asserted

- Known N. Publisher ingress commits 16 then 16 (32). Reader A with `deny_over=8` gets `Cancel`, records 0, and settles 0. Reader B settles 16. Two further independent writers each settle 16. Those two are not one relay group delivered to two sessions. Their debt sum is the printed `completed_debt`, which was 0.
- Refusal boundary. One session bills both a lite `hook_buffer_frame` and an IETF `hook_buffer_object`. Both return `Cancel` at `deny_over=4`. Writers are dropped without flush. Recorded stream bytes stay 0. `refuse` contains that session account.
- Chunks and refund. Cap 24. First 16 commits. The next 16 is refused whole. `fail_next_chunk` is a test seam after a successful reserve: it releases that permit and returns `ProtocolViolation`. It is not a canonicalize conflict.
- Writer identity. A pipe writes 12 then errors. The tail of 28 is released. Drop parks debt 12 and does not refund it, and nothing settles that permit. A second writer that also starts at offset 0 settles 40 and leaves the debt at 12. `with_version` Lite05 to Lite07 and `Closing` keep that second writer's billing. `assert_settled_books` allows the explicit debt row.
- Retained terminal. A gate pipe flushes 40, `into_terminal` polls pending with settled 0 and debt 0, then the gate is stored delivered. The next poll is `Ready(true)`, settled 40, debt 0. The poll after that is `Ready(true)` and settled stays 40.
- Drop without a terminal. A hold pipe flushes 40 and the writer is dropped. Settled 0, released 0, debt 40. A second hold writer reserves 40 and is dropped before any write: released 40, debt 0.
- Pull admission. Two subscribes on one account are two ops and one session slot. A second account's `begin_pull` is false while that slot is held. Dropping the last op frees the slot. A fetch takes the slot and its drop rolls it back. `fail_pulls` makes the fetch `Cancel` with slots still 0, before a group is exposed.
- Datagram directions. Three consumers join the datagram producer before the append (a join is live-from-now). Ingress commits 8 before any take. The open reader `poll_recv` returns the 8-byte payload and commits datagram egress 8. The denied reader (cap 4) returns `Cancel` twice, commits 0, and does not advance its cursor. The delegated consumer returns the same payload and datagram egress stays 8.

`Writer::frame` false is honored on the lite and IETF buffer helpers this binary calls: they return `Cancel` before payload bytes. `reserve_frame` calls `refuse` when `reserve` returns `None`. A refused datagram egress reserve returns `Cancel` without advancing the cursor. Quota reserve on datagram ingress runs before `ModelHold` and the state lock. Hook callbacks assert `!model_held()` and a thread-local non-reentrancy flag.

## Parent decision, not implemented

WebTransport context is setup-owned, on the accepted contract. The product relay checks a grant and hands out `moq_auth::lease::Consumer::fixed(grant)`. It owns neither `request.ok` nor the session. Upstream `rs/moq-relay/src/connection.rs` is the admission, setup, ok, and supervise boundary. A guard has to be carried from verified admission through setup into supervision, with Drop rollback on every pre-success exit, a once-only live release, and terminal byte ownership that survives. A web-decider guard is the wrong lifetime. This spike does not add that guard, does not patch `moq-relay`, and does not patch production.

Still later, on an actual WebTransport relay: pending cancel before SETUP OK, handshake timeout, and run-close. Mixed Iroh is later too. The in-crate analogue that did run is subscribe/fetch admit-before-exposure, and fetch drop rollback.

## Still not a meter

Not executed, though call sites are patched: the IETF fetch state machine, lite `DatagramSend::send`, and IETF datagram emit. `group::Producer::write_frames` stays `cfg(any(test, feature = "fuzz"))` and is not a relay path. Known N is still two independent lite writers, not one group fanned to two sessions. `fail_next_chunk` is a seam. The datagram consumer has no pull guard. Stream refusal helpers drop without flush and do not run the complete serve or fetch machines. This is not a full meter and it is not integrated. `mjolnir-rurh.4` stays open. Parent review comes before any hook integration.
