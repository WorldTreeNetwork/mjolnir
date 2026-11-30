# Observer book and retained terminal after setup release

Review `607f91fd` accepts the report-pause proof at `1b0cc124`. Those patch bytes stay frozen. This note is the next row: the same verified-owner WebTransport setup guard, plus a process-owned `Accounts` book, plus a retained `Writer` terminal.

## Source

A lite session builds its `coding::Writer` inside the session task. Closing the WebTransport connection drops that writer in `supervise`. `Writer` drop resets the stream. The hook comment says a later acknowledgement cannot be observed after that reset. Written bytes stay unresolved debt. This test does not invent a live-QUIC late ack on that session writer.

The retained terminal is a different object. `Accounts::charge_known` is a `hook-spike` test accessor, not a production API. It bills a real `Writer` through `Session::observer` on the same `Accounts` the relay installs with `install_observer`. `into_terminal` runs before that writer can drop. The acknowledgement gate is `Pipe::budget`: `0` pending, `1` delivered. That is the scripted seam from `multi_chunk_remainder`, not a live QUIC window. `HeldWrite::deliver` only stores the flag. `HeldWrite::poll` calls `Terminal::poll`. The fixture never calls ledger settle or release.

Known-N here is 32 egress bytes, one frame, fully flushed. Release stays 0 for those bytes. Settlement adds 32 once and does not return residue.

## Passing run

Framework, one offline job, existing `/tmp/moq-hook-target`, rustc 1.98.1, `CARGO_BUILD_JOBS=1`, `RUSTUP_TOOLCHAIN` unset.

Two earlier compiles on this slot were released before the pass:

- `2026-11-30T15:49:37Z` `CARGO_STATUS=101`. Scratch `Cargo.toml` had not requested `hook-spike`, so `moq_net::hook_spike` was configured out.
- `2026-11-30T15:50:04Z` `CARGO_STATUS=101`. `Terminal` was named without `crate::coding::`.

Passing job:

- Begin `2026-11-30T15:50:26Z`
- End `2026-11-30T15:53:08Z`
- `CARGO_STATUS=0`
- `setup_release_keeps_terminal_then_settles_once`: 1 passed, 0.06s
- Binary `/tmp/moq-hook-target/debug/deps/observer_terminal-c4b3ebbca31791ef`
- Release `2026-11-30T15:53:08Z observer-terminal CARGO_STATUS=0`
- Scratch trees `/tmp/moq-admit` and `/tmp/relay-supervise` removed. Target dir kept. Log `/tmp/observe-run.log`.

## Patch order

Same nine frozen patches as `report-barrier.md`, then:

| file | strip | SHA-256 |
|---|---|---|
| `moq-4a6f52248-observer-terminal.patch` | `-p0` | `19b47dce45a48052290817d86395a6fc17c2076dd78b318fb1c7c2eb97bcab31` |

Fixture `observer-terminal.rs` SHA-256 `0f47b9a5d9bbfdff0cebdf0e97d2f91ad4a4a81f212295ef9be0c5e1114b58c9`, copied to `tests/observer_terminal.rs`.

Scratch product still gets `mjolnir-admission-observe.patch`. Committed pin stays `moq-relay` git rev `4a6f52248`. The scratch `Cargo.toml` adds `spike-fixture` on that line, adds `hook-spike` beside `async` on the `moq-net` git line, and appends the `[patch]` table. The `moq-net` patch entry also lists `hook-spike`. None of that is committed. `main.rs` is unchanged.

## Command

```
unset RUSTUP_TOOLCHAIN
export PATH=/tmp/rust-1.98.1-root/bin:$PATH
cd /tmp/relay-supervise/native/mjolnir_relay
CARGO_TARGET_DIR=/tmp/moq-hook-target CARGO_BUILD_JOBS=1 \
  cargo test --offline --test observer_terminal -- --test-threads=1
```

## What passed

Owner A connects through the real relay, signed grant, and shared `Admission`. Dropping that session reaches sessions 0 and the setup-hold drop flag while `poll` is still pending, settled is 0, and released is 0. Owner B then connects and counts 1. Delivering the scripted ack makes one `Ready(true)`. Settled increases by 32. Released and residue stay put. A second poll does not settle or release again. Owner A stays at 0. Owner B stays at 1.

Not a full gate. Meter export and enforcement stay next. This is not a live QUIC acknowledgement.
