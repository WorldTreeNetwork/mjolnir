# Hook spike at moq `4a6f52248` (issuer-scoped permit)

`Permit` and `Notice` are moved, not `Clone` and not `Copy`. A `PermitIssuer` is an opaque `Arc` owned by the account book. `issue` stamps that issuer, plus account, range, length, flow, slot, and generation, onto a `Receipt`. The receipt is `Clone` and holds a strong `Arc` of the issuer allocation. Equality is `Arc::ptr_eq` while that allocation is live. Dropping the book does not free the allocation while a permit, receipt, or notice still holds it, so a new book cannot reuse the address and compare equal. A receipt clone is the same identity and cannot mint a second notice. It is not a capability: settle, release, and park require a `Notice` taken from the permit's private remainder.

`Meter::reserve` builds one `Request` of the hooked issuer, the session account, and the requested range, flow, and length. `Request::matches` is the only comparison. The returned permit is admitted only when that match holds and `remaining` is still the full requested length. A mismatch is dropped before `notice`. The meter does not release it and does not refund either book. A later forward still refuses a receipt whose stamped tuple is not this meter's issuer and account, and it does not consume remainder on that refusal. The book checks issuer, account, range, flow, length, slot, and generation against the live reservation. There is no process-wide set of historical ids and no signature. Generation uses `checked_add`. `u64::MAX` retires the slot. It does not become 0.

The account book is process-owned. A `Session` or `Reserve` adapter is disposable. Completed ingress and egress land in fixed totals. Only live observations occupy a slot, and the slot cap is separate from the byte residue. Abandoning a terminal adds the remaining bytes to one aggregate debt, removes that slot, and does not refund or settle. Debt is that aggregate. The process book keeps it after every adapter is dropped. A later callback for the old generation does not change the reused slot. Refill restores residue only. A finished reservation is not a retained row.

Scratch only. Production pin, `native/vendor`, mint, and Iroh admission at `3cf09e91171880528a06fd3836a34c7b67bd509c` are unchanged. The shared checkout `~/.cargo/git/checkouts/moq-71b39088639cef96/4a6f522` was not edited. The patch is `moq-4a6f52248-hook.patch` against that pin. Apply it to a copy, then from that copy:

```bash
export CARGO_TARGET_DIR="$MJOLNIR/native/mjolnir_relay/target"
export CARGO_BUILD_JOBS=1
cargo run --offline --bin hook_stream -p moq-net --features hook-spike
cargo run --offline -p hook-ext
```

Do not set `CARGO_INCREMENTAL=0`. That rebuilds from zlib and filled the disk on the previous review. `CARGO_TARGET_DIR` is the existing relay target. Do not cargo-clean it and do not start a second target. The clone for this run was `/tmp/moq-hook-4a6f522`. The 176a9fc9 rerun was incremental, one job, offline, on the existing relay target. Free space was 3.3 GiB before and 3.0 GiB after. `hook_stream` finished in about 12s. `hook-ext` finished in about 1s. Both exited 0.

Framework `dorje@100.121.90.25`, rustc 1.98.1 already installed, `CARGO_TARGET_DIR=/tmp/moq-hook-target`, one job. This repair recompiled `moq-net` and `hook-ext` (not a cached binary). Mac disk was left alone. Feature-off test:

```text
test stats::tests::unhooked_delivery_counts_covered_bytes ... ok
```

`hook_stream` and `hook-ext` both exited 0:

```text
bounded slots=2 cycles=8 debt=100 settled=18 active=0 stale_generation_ignored=1
same_slot stale_ignored=1 generation_max_retired=1 foreign_unrefunded=1
hook-spike pin=4a6f52248 matrix=asserted completed_debt=0
unresolved_drop_debt stays debt; it is not settled known-N
gated: webtransport setup is moq-relay connection ownership, not the web decider
gated: ietf fetch state machine and live QUIC datagram send are patched, not driven
batched write_frames is cfg(test) and is not a relay path
hook-ext foreign_unrefunded=1 repeat_boundary=1 wrong_length_refused=1
hook-ext forwarded_refused=3
hook-ext retained_notice=1 receipt_clone_once=1
hook-ext settled=48 book_survived=1 slots=4 external_reserve=1
```

`forwarded_refused=3` is an external `Reserve` that returns the same issuer and the requested account with a wrong range, a wrong flow, or a 4-byte permit for a requested 40. `probe_frame` is false. Settled stays 0. Residue is not refunded. The planted slot stays live. `retained_notice=1` drops the book while a notice and a receipt clone still hold the issuer `Arc`, then settles that notice into a new book. The new book is a different issuer. Its residue and settled total do not move. The new permit still notices once.

Clean apply of the standalone patch onto an empty archive of `4a6f52248` exited 0. `diff -rq` against the edited tree was empty. The patch contains all 18 source files, including `hook_spike.rs`, `hook_stream.rs`, and `hook-ext`.

`completed_debt=0` is only the known-N books (publisher, reader A, reader B, and the two later independent writers). It is not the drop-reset case. That case keeps 40 bytes of unresolved debt. The binary does not call `Reserve::settle` to clear it.

Warnings that do not fail either binary: unused `Delivery::frame`, unused `Scope::pulling`, unused `Ledger::rejected`, and missing docs on `Permit::{account,range,flow,len}` and on `Meter`. `missing_docs` is a warning in this crate.

## Ownership

The writer or the model accept is the only owner of a `Permit`. Observers borrow a `Receipt`. The owner's private remainder is what a second settle can still report; spending it does not consult a historical id set. Slots are `(account, generation)` inside the cap. A full cap returns no permit and does not touch residue. Reuse bumps the generation. A receipt from the previous occupant is ignored.

`rs/hook-ext` implements `Reserve` itself with `PermitIssuer`. It does not import `hook_spike::Accounts`. `run_external` settles 40 through a real `Writer` and `Terminal`. Dropping the adapter leaves `settled=40` on that external book. A second adapter on the same book settles 8 more (`settled=48`). The external crate does not construct `Writer` (`lite` is private). The in-crate `Accounts` driver remains for the matrix.

Rate credit is `residue`, capped at the burst. Reserve deducts once. Release of an unwritten tail returns that remainder. Settlement adds the cumulative and does not deduct residue again. Abandoned bytes add to the aggregate debt and do not shrink the cap. `refill` raises residue only. Dropping the session while a `Terminal` still holds the permit leaves that slot and the residue. A later ack settles once. A failed ack returns `Ready(false)` on the next poll as well.

This is still not one relay group fanned to two readers, and it is not a WebTransport connection proof.

`Writer::into_terminal` releases the unwritten tail, then keeps the stream and the billing. `Terminal::poll` is what observes a later acknowledgement. `Ready(true)` means the written prefix was delivered and settled inside `Delivery::deliver`. `Ready(false)` means acknowledgement ended; the remainder is parked. Drop of a `Terminal` parks whatever is still open and does not reset the stream.

Plain `Writer` drop still resets the stream. It cannot observe a later ACK. Bytes the stream never took are released. Bytes it already took are parked. That parked remainder is added to the aggregate debt and the slot is removed. The process book keeps the aggregate after the session and the adapter are dropped. There is no per-reservation row for the life of the process. The transport state does not survive the reset, so a later ACK, taken, or close of that writer cannot be observed. This is not settled known-N. The gate path above is the one that keeps the transport and settles from it.

An unhooked `Delivery` still adds covered payload bytes to the registry counters. `Permit::untracked().remaining` is 0, so quota notices stay empty. The feature-off test is `unhooked_delivery_counts_covered_bytes` (known N = 40).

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
