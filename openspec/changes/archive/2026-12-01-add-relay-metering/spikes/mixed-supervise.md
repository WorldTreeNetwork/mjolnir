# Setup-owned shared Admission (scratch successor)

Review `9c2d5b1f` sent back `87c12ba9`: the decider reserved, called `ok`/`run` before SETUP OK, and dropped the guard from a detached `Producer::poll_closed` waiter. That is not `connection::start` / `supervise` ownership, and a "not connected" dial is not `AdmitError::SessionsFull`.

This row is that ownership on one scratch tree. Product pin `4a6f52248` and `main` wiring (`spawn_web_decider`, `with_limits`) are unchanged. Frozen patch bytes were not edited. No second slot map and no Held latch. This is not a full gate. The observer book and Writer/Terminal settlement after setup release are still later.

## Passing run

Framework `dorje@100.121.90.25`, one job, existing `/tmp/moq-hook-target`, offline, rustc 1.98.1 from `/tmp/rust-1.98.1-root/bin`, `RUSTUP_TOOLCHAIN` unset, `CARGO_BUILD_JOBS=1`.

- Begin `2026-11-29T23:09:33Z`
- End `2026-11-29T23:10:59Z`
- `CARGO_STATUS=0`
- `test result: ok. 1 passed; 0 failed; finished in 1.24s`
- Binary `/tmp/moq-hook-target/debug/deps/mixed_supervise-a044b6a98b03a869`
- Release `2026-11-29T23:10:59Z mixed-supervise CARGO_STATUS=0`
- Scratch trees `/tmp/moq-admit` and `/tmp/relay-supervise` removed. Target dir kept.

Earlier attempts on the same slot, all released before the next claim: fanout `lib.rs` rejected when the successor was applied first (`CARGO_STATUS=patch`, `22:52:18Z`); `RwLockReadGuard` held across `await` (`101`, `22:55:54Z`); two `moq-auth` / two `moq-net` crate identities when only `moq-relay` was a path dep (`101`, `22:56:56Z` and `22:58:41Z`); notifying the hold gate before the client close let `request.ok` succeed and set the report flag (`101`, `23:01:17Z` and `23:02:40Z`); a 3s Iroh wait counted three `SessionsFull` retries (`101`, `23:06:14Z`).

## Ordered patches

Copy pin checkout `~/.cargo/git/checkouts/moq-71b39088639cef96/4a6f522` to `/tmp/moq-admit`. Do not edit the checkout. `patch --batch --fuzz=0`:

| order | file | strip | SHA-256 |
|---|---|---|---|
| 1 | `moq-4a6f52248-hook.patch` | `-p1` | (frozen; unchanged) |
| 2 | `moq-4a6f52248-wt-setup.patch` | `-p0` | `fe215349` bytes, unchanged |
| 3 | `moq-4a6f52248-fanout.patch` | `-p0` | frozen |
| 4 | `moq-4a6f52248-refusal.patch` | `-p0` | frozen |
| 5 | `moq-4a6f52248-datagram-send.patch` | `-p0` | frozen |
| 6 | `moq-4a6f52248-chunk-remainder.patch` | `-p0` | frozen |
| 7 | `moq-4a6f52248-canon-scatter.patch` | `-p0` | `892a88ce` bytes, unchanged |
| 8 | `moq-4a6f52248-admission-guard.patch` | `-p0` | `a344f99c582556adef04d70b823890ec4aefed428c2fbecfa92b298225d68fa2` |

The successor is last because fanout inserts `mod observe` in the same `lib.rs` region. It adapts the fe215349 guard: `AdmitRoot` is one `Arc` callback, `connection::start` clones that callback out of the `RwLock` and calls it after the verified grant and before SETUP OK, `admitted()` runs only after `request.ok` succeeds, and `supervise` drops the `Box<dyn SetupHold>` after `reported.await` via `note_report_held`. `slots.reserve` is not called. `slots.rs` is not in the successor diff.

Product scratch `/tmp/relay-supervise` (rsync of `native/mjolnir_relay` and `native/vendor/moq-webrtc`, no `target`):

- `mjolnir-admission-observe.patch` `-p0`, SHA-256 `9e4026776283cbba155ef604bfa473ed85c75ac0b4cdec7443c742d0f31c765e`. Adds `Admission::full_refusals`, incremented only on the `SessionsFull` return of `decide`, and exports `AdmitError` and `Guard`. Not applied to `main`.
- `mixed-supervise.rs` copied to `tests/mixed_supervise.rs`, SHA-256 `17cd5eb3b20257235f818603e351b98ccf9501fa485c05766ed17d5e3caf60f3`.
- Remove `rust-toolchain.toml` on the scratch copy.
- Scratch `Cargo.toml` only: add `features = ["spike-fixture"]` on the existing git `moq-relay` line, and append

```
[patch.'https://github.com/moq-dev/moq']
kio = { path = "/tmp/moq-admit/rs/kio" }
hang = { path = "/tmp/moq-admit/rs/hang" }
moq-auth = { path = "/tmp/moq-admit/rs/moq-auth" }
moq-crypto = { path = "/tmp/moq-admit/rs/moq-crypto" }
moq-mux = { path = "/tmp/moq-admit/rs/moq-mux" }
moq-net = { path = "/tmp/moq-admit/rs/moq-net" }
moq-pattern = { path = "/tmp/moq-admit/rs/moq-pattern" }
moq-relay = { path = "/tmp/moq-admit/rs/moq-relay" }
moq-tokio = { path = "/tmp/moq-admit/rs/moq-tokio" }
```

A path dep on `moq-relay` alone compiled a second `moq-auth` (`moq_auth::Error` vs `moq_auth::error::Error`) and, once those were pathed too, a second `moq-net` (`moq_net::Error` vs `moq_net::error::Error`, `Path` vs `path::Path`, `moq_transport_iroh::Transport: Boxable`). The patch table is what made vendored `moq-webrtc` and `moq-transport-iroh` use the same crates as the relay. Committed `native/mjolnir_relay/Cargo.toml` still has `rev = "4a6f52248"`.

## Command

```
unset RUSTUP_TOOLCHAIN
export PATH=/tmp/rust-1.98.1-root/bin:$PATH
cd /tmp/relay-supervise/native/mjolnir_relay
CARGO_TARGET_DIR=/tmp/moq-hook-target CARGO_BUILD_JOBS=1 \
  cargo test --offline --test mixed_supervise -- --test-threads=1 supervise_owns_the_shared_admission_guard
```

## What the passing test showed

Decider only assesses (`web_grant`) and grants a lease. It does not call `Admission::decide`. The same `Arc<Admission>` is the Iroh `with_admission` budget and the `set_setup_admit` callback (`decide` + `setup` before OK; `ok` + `run` inside `admitted()`).

- Pre-OK: hold gate armed, pending 1, sessions 0. The gate stayed closed. The 400ms listen timeout made `request.expired` win that select, so the pending guard dropped with an empty setup-branch list and `report_held == false`. Notifying the gate instead let `request.ok` succeed; that is why those earlier runs are not this claim. This row is the setup-deadline error before OK, not the wt-setup client-close `OkErr` branch.
- Owner A WebTransport then reached `note_report_held` with the guard still unreleased and `sessions == 1`. Revoke was `Reason::Refused` on the live producer. After supervise returned, sessions was 0 and the guard drop flag was set.
- Same-owner Iroh while that session was held: one `full_refusals` increment, counts unchanged, status not connected. `shutdown` ran before the WebTransport slot was released, and the counter did not move in the following 200ms.
- Owner B Iroh connected (`sessions == 1`). Owner A reconnected after the guard drop. The reverse direction, Iroh holding the cap, refused WebTransport with one more `SessionsFull` and unchanged counts.

`spawn_shared_web_guard` is still in the product crate and is not on this path.
