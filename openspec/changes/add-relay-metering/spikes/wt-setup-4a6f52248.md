# WebTransport setup guard at moq `4a6f52248`

Superseded for the Dave/Eve proof by `combined-4a6f52248.md`. The patch path is the same file, regenerated.

Scratch only. The reviewed moq-net permit patch (`0707ff5a`) is not in this tree. Production pin `3cf09e91171880528a06fd3836a34c7b67bd509c` is unchanged. Apply `moq-4a6f52248-wt-setup.patch` onto a copy of `4a6f522483168ace392718d68b58a402533c897d`. It touches `moq-relay` only: `connection.rs`, `slots.rs`, `cluster.rs`, `lib.rs`, the two `supervise` call sites, and `tests/wt_setup.rs`.

After a verified grant and before `request.ok`, `connection::start` reserves one slot keyed by the owner segment of the verified root (`t/<owner>/<room>` and `t/<owner>/~open/<room>`). The guard moves into `supervise` and drops when that future ends. Cap refusal is `SessionError::TooManyRequests` and takes no slot. The decider only returns a grant.

While `MOQ_RELAY_SPIKE_HOLD` is armed, the pending stage selects the drain deadline, `request.expired()`, and the test gate together. Drain or the handshake deadline returns and drops the guard with no notify. Notifying the gate only falls through into `request.ok`. With the gate off, the select is drain against `request.ok`.

Framework `dorje@100.121.90.25`, rustc 1.98.1, `CARGO_TARGET_DIR=/tmp/moq-hook-target`, one job, offline:

```text
CARGO_TARGET_DIR=/tmp/moq-hook-target CARGO_BUILD_JOBS=1 RUSTUP_TOOLCHAIN=1.98.1 \
  cargo +1.98.1 test -p moq-relay --test wt_setup --offline -- --test-threads=1 --nocapture
```

```text
wt-setup refusal class=timeout
wt-setup t=406.918486ms pre-grant timeout slot=0
wt-setup t=414.986277ms bob established
wt-setup t=420.974548ms alice slot=1 before setup deadline
wt-setup refusal class=timeout
wt-setup t=818.770251ms alice setup deadline slot=0 bob=1
wt-setup refusal class=cap
wt-setup t=834.041094ms alice established; open room refused; bob=1
wt-setup t=842.868716ms dave request.ok failure slot=0
wt-setup t=849.432473ms eve slot=1 before setup drop
wt-setup t=1.245920911s setup future drop eve=0 bob=0
wt-setup t=1.263355121s carol slot=1 drain armed
wt-setup refusal class=cancel
wt-setup t=1.464981666s drain released carol=0 bob=0 class=cancel
wt-setup cases=pregrant,post_reserve_timeout,established_cap,ok_fail,setup_drop,drain

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.47s
```

Cases in that one test:

- `pregrant`: dial `t/nobody/lobby` times out before a grant. `slot_count("nobody")` stays 0.
- `post_reserve_timeout`: gate armed, alice reaches 1, nobody notifies. Handshake expiry drops her to 0. Established bob stays 1.
- `established_cap`: alice reaches `established` on `t/alice/studio`. `t/alice/~open/lobby` is refused `cap` and alice stays 1. Bob stays 1.
- `ok_fail`: dave is reserved under the gate, the client is aborted, then the gate is notified so `request.ok` runs. The error return drops dave to 0. Bob stays 1.
- `setup_drop`: eve is reserved under the gate. Aborting the relay task drops `start` with no notify. Eve goes to 0. That abort also drops bob.
- `drain`: fresh relay, bob established, carol reserved under the gate. `shutdown.start()` with no notify. Carol goes to 0 with class `cancel`. The same drain also closes supervised bob (0).

Still gated: one group fanned out to two readers, the fetch state machine, and delegated datagram send. This is not a full transport gate.
