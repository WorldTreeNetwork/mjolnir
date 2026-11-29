# WebTransport setup guard at moq `4a6f52248`

Scratch only. The reviewed moq-net permit patch is not in this tree. Production pin `3cf09e91171880528a06fd3836a34c7b67bd509c` is unchanged. Apply `moq-4a6f52248-wt-setup.patch` onto a copy of `4a6f522483168ace392718d68b58a402533c897d`. It touches `moq-relay` only: `connection.rs`, `slots.rs`, `cluster.rs`, `lib.rs`, the two `supervise` call sites, and `tests/wt_setup.rs`.

After a verified grant and before `request.ok`, `connection::start` reserves one owner slot from `lease.token().root`. The guard is moved into `supervise` and dropped when that future ends. Cap refusal is `SessionError::TooManyRequests` and takes no slot. A test latch, `pause_before_ok`, sits between preparing and the drain-or-`request.ok` select so the test can observe the pending slot. It is not a decider phase.

Framework `dorje@100.121.90.25`, rustc 1.98.1, `CARGO_TARGET_DIR=/tmp/moq-hook-target`, one job, offline. The test crate was recompiled. `moq_tokio::Connection` is not `Debug`; the test matches `Err` and does not format the `Result`.

```text
test webtransport_setup_guard_owns_cancel_timeout_and_the_other_owner ... wt-setup refusal class=timeout
wt-setup refusal class=cap
wt-setup refusal class=cancel
ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.70s
```

`timeout` is the unanswered dial (`moq_net::Error::Timeout`) with `slot_count("nobody") == 0`. `cap` is the second alice while the first is still before SETUP OK (`SessionError::TooManyRequests`); alice stays at 1. Bob reserves beside her. Aborting alice and releasing the latch drops alice to 0 and leaves bob at 1. Bob and the next alice both reach `established`. Dropping each connection releases only that owner. Carol reserves, the relay drain starts, and after the latch her slot returns to 0 with `moq_net::Error::Cancel`.

Still gated: one group fanned out to two readers, the fetch state machine, and delegated datagram send.
