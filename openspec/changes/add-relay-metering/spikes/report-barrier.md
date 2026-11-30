# Report-pause barrier after 75c807d8

Review `75c807d8` accepts the `88f213f3` ownership code and both `SessionsFull` checks. The remaining gap is that `note_report_held` runs synchronously after `reported.await`, so a detached `poll_closed` waiter can still be unpolled while that hook samples the guard.

This patch does not change that ownership. It adds a `spike-fixture` pause after lease close and `session.closed().await`, and before `reported.await` / `drop(hold)`. The accepted admission-guard patch bytes stay `a344f99c582556adef04d70b823890ec4aefed428c2fbecfa92b298225d68fa2`. Product pin stays `4a6f52248`.

## Passing run

Framework, one offline job, existing `/tmp/moq-hook-target`, rustc 1.98.1, `CARGO_BUILD_JOBS=1`, `RUSTUP_TOOLCHAIN` unset.

- Begin `2026-11-30T15:19:57Z`
- End `2026-11-30T15:20:47Z`
- `CARGO_STATUS=0`
- `report_barrier`: 2 passed, 0.04s
- Binary `/tmp/moq-hook-target/debug/deps/report_barrier-c97fd68a6403c969`
- Release `2026-11-30T15:20:47Z report-barrier CARGO_STATUS=0`
- Scratch trees removed. Target dir kept.

Earlier compiles on the same slot, released before the next claim: `CARGO_STATUS=101` at `15:19:07Z` (`Grant::new` array) and `15:19:38Z` (pattern type inference).

## Patch order

Same eight patches as `mixed-supervise.md`, then:

| file | strip | SHA-256 |
|---|---|---|
| `moq-4a6f52248-report-barrier.patch` | `-p0` | `d1f0c71a019f308b15c5088e7238bcec467e818075591b3318ec075df21ab798` |

Scratch product still gets `mjolnir-admission-observe.patch` and the git pin plus the same `[patch]` table and `spike-fixture`. Fixture `report-barrier.rs` SHA-256 `82e75d0068b83fb3bc722827c2d1273e0a4282077e3ec6825c37c70253bad338`, copied to `tests/report_barrier.rs`. The `88f213f3` fixture is not edited.

## Command

```
unset RUSTUP_TOOLCHAIN
export PATH=/tmp/rust-1.98.1-root/bin:$PATH
cd /tmp/relay-supervise/native/mjolnir_relay
CARGO_TARGET_DIR=/tmp/moq-hook-target CARGO_BUILD_JOBS=1 \
  cargo test --offline --test report_barrier -- --test-threads=1
```

## What passed

`detached_waiter_fails_the_held_assertion`: real `Producer::poll_closed`, then the task drops the Admission guard, then it acks. The held check (`sessions == 1` and not released) panics. The test requires that panic, and the count is 0.

`supervise_pause_acks_poll_closed_while_guard_held`: WebTransport owner A reaches the pause. A `poll_closed` probe is acked, with a 2s bound, while sessions is still 1 and the guard drop flag is false. Releasing the pause drops the guard (sessions 0). The same owner connects again and counts 1.

Not a full gate. Observer book and Writer/Terminal settlement stay later.
