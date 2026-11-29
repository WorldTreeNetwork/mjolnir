# Hook spike at moq `4a6f52248` (send-back 71422953)

Scratch only. Production pin, `native/vendor`, mint, and Iroh admission at `3cf09e91171880528a06fd3836a34c7b67bd509c` are unchanged. The shared checkout `~/.cargo/git/checkouts/moq-71b39088639cef96/4a6f522` was not edited. The patch is `moq-4a6f52248-hook.patch` against that pin. Apply it to a copy, then from that copy:

```bash
export CARGO_TARGET_DIR="$MJOLNIR/native/mjolnir_relay/target"
export CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=1
cargo run --offline --bin hook_stream -p moq-net --features hook-spike
```

`CARGO_TARGET_DIR` is the existing relay target. Do not cargo-clean it and do not start a second target. The clone for this run was `/tmp/moq-hook-4a6f522`. Mac free space before the run was 3 GiB. Dev profile, incremental off, one job, offline, about 24s. Exit 0.

```text
hook-spike pin=4a6f52248 matrix=asserted debt=0
gated: webtransport setup is moq-relay, not this crate
gated: ietf fetch state machine and live QUIC datagram send are patched, not driven
batched write_frames is cfg(test) and is not a relay path
```

`debt=0` is `known_n_debt()`, and `assert_settled_books` requires unexplained (non-debt) held bytes to be 0. The deliberate pending case is a separate function. It parks 40 bytes as explicit debt, dropping the session does not refund them, and a later `settle` of that permit clears the debt. Warnings that do not fail the bin: unused `Delivery::frame`, unused `Scope::pulling`, unread `Row.account` and `Row.range` (the row is keyed by permit id; settle and release look up that id and reject a second settle).

## Matrix the binary asserted

- Known N. Publisher ingress commits 16 then 16 (32). Fan-out: reader A with `deny_over=8` gets `hook_buffer_frame` `Error::Cancel`, the recording pipe stays 0, settled stays 0. Reader B reserves, flushes, and settles 16. Then two further readers, each with room under the cap, each settle 16 through their own writer. Those two are independent writers of a 16-byte frame, not one relay group delivered to two sessions. Books have no unexplained held bytes.
- Refusal boundary. One session bills both a lite `hook_buffer_frame` and an IETF `hook_buffer_object`. Both return `Cancel` at `deny_over=4`. Writers are dropped without flush. Recorded stream bytes stay 0. `refuse` contains that session account.
- Chunks and refund. Cap 24. First 16 commits. The next 16 is refused whole. `fail_next_chunk` is a test seam after a successful reserve: it releases that permit and returns `ProtocolViolation`. It is not a canonicalize conflict.
- Writer identity. A pipe writes 12 then errors. The tail is released. Drop parks debt 12 and does not refund. A second writer that also starts at offset 0 settles 40 and does not touch that debt. Settling the debt permit once works. Settling it again is rejected. `with_version` Lite05 to Lite07 and `Closing` keep the billing.
- Pull admission. Two subscribes on one account are two ops and one session slot. A second account's `begin_pull` is false while that slot is held. Dropping the last op frees the slot. A fetch takes the slot and its drop rolls it back. `fail_pulls` makes the fetch `Cancel` with slots still 0, before a group is exposed.
- Datagram directions. Three consumers join the datagram producer before the append (a join is live-from-now). Ingress commits 8 before any take. The open reader `poll_recv` returns the 8-byte payload and commits datagram egress 8. The denied reader (cap 4) returns `Cancel` twice, commits 0, and does not advance its cursor. The delegated consumer returns the same payload and datagram egress stays 8.

`Writer::frame` false is honored on the lite and IETF buffer helpers this binary calls: they return `Cancel` before payload bytes. `reserve_frame` calls `refuse` when `reserve` returns `None`. A refused datagram egress reserve returns `Cancel` without advancing the cursor. Quota reserve on datagram ingress runs before `ModelHold` and the state lock. Hook callbacks assert `!model_held()` and a thread-local non-reentrancy flag.

## Still gated

WebTransport setup-owned context is not in this crate. Attaching a verified owner before SETUP OK, and releasing a cancelled pending setup, is `moq-relay` `connection.rs` (about lines 412–448). Doing that here is a relay-crate rewrite, not a `moq-net` hook. Alternative, for the parent: apply the existing Iroh session-guard shape (after decide, through ok/run, release once) to the WebTransport decider as a product change. This spike does not patch production or `moq-relay`. The in-crate analogue that did run is subscribe/fetch admit-before-exposure, and fetch drop rollback.

Also not executed, though call sites are patched: the IETF fetch state machine, lite `DatagramSend::send`, and IETF datagram emit. `group::Producer::write_frames` stays `cfg(any(test, feature = "fuzz"))` and is not a relay path. This is not a full meter. `mjolnir-rurh.4` stays open.
