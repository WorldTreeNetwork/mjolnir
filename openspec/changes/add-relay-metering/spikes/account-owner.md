# Verified owner is the observer account

Review `8827e8f8` accepts `bbe809e6` as a setup-release lifetime increment only. `Session::observer` still allocates `NEXT_ACCOUNT`. `charge_known` runs before any grant. This note is the next row only: the verified canonical owner is the account on a real WebTransport connection. The terminal proof is not repeated. Rows after this one (pull lifetime, datagram composition, remaining payload branches, protocol boundary) are not this run. Production pin, `main.rs`, and export stay unchanged.

`72376b44` mapped the account id from the first eight bytes of the owner. That is a truncation, not an identity. The corrected adapter keeps the full 32-byte owner as the table key and allocates a distinct opaque `u64`. The ten frozen patches and the moq account-owner patch bytes stay as they were. The moq callback is still `Fn(&str) -> Option<u64>`.

## Source

`moq-relay` must not depend on `mjolnir_relay`. The smallest callback is `set_account_of(Arc<dyn Fn(&str) -> Option<u64> + Send + Sync>)`. `cluster::scope` already holds the verified grant root (`token.root`, not a JWT payload and not `token.label`). It passes that string to the callback.

- No book: the old registry fallback, so frozen fanout tests are unchanged.
- Book and no callback: `Session::observer` and its synthetic account. That path is not this proof.
- Book and `Some(account)`: `Session::observer_account`. It does not allocate `NEXT_ACCOUNT`.
- Book and `None`: `Unmapped`. Scope refuses the session. A root `assess` already accepted cannot hit this arm, because `owner_of_root` and `assess` agree on those roots. The fixture does not invent a `None` for a valid owner.

The scratch product patch exports `owner_of_root` after the frozen admission-observe overlay. The fixture decodes that canonical owner to 32 bytes and looks it up in `OwnerTable`. The key is those 32 bytes. The value is an opaque `u64`, starting at 1, advanced with `checked_add`. The same owner returns the same id. A full table returns `None` and does not evict. Overflow of the counter returns `None` and does not insert. `None` refuses the session. The external `Reserve` book is keyed by the opaque id. Commit records non-egress. Settle records egress. Known-N is one 32-byte object (`0xA5`) written through a real publisher and read by a subscriber. There is no `charge_known` and no hand ledger settle.

`owner_of_root` allows another non-empty segment after `~open/<room>`. That path is not malformed. The fail-closed connection is `t/not-an-owner/room`, which `assess` refuses before a grant. The book stays empty.

`lease::Producer` must stay alive in the decider. `Admission::grant` takes the consumer only. Dropping the producer ends the lease with `Reason::Dropped`, and the session reports `Session(Unauthorized)`.

## Identity correction

Framework, one offline job, existing `/tmp/moq-hook-target`, rustc 1.98.1, `CARGO_BUILD_JOBS=1`, `RUSTUP_TOOLCHAIN` unset. No `hook-spike`. The moq and product patch hashes below are unchanged.

- Begin `2026-11-30T20:17:26Z`
- End `2026-11-30T20:17:58Z`
- `CARGO_STATUS=0`
- `owner_table_keeps_full_identity_and_refuses_when_full` and `verified_owner_is_the_account_for_real_known_n`: 2 passed, 1.77s
- Binary `/tmp/moq-hook-target/debug/deps/account_owner-37731e3335d215b2`
- Release `2026-11-30T20:17:58Z account-owner CARGO_STATUS=0`
- Scratch trees removed. Target dir kept. Log `/tmp/account-run.log`.

Two owners share the first eight bytes and differ at byte 31. Both tokens pass `assess`. Their real 32-byte ingress notes land on different opaque ids. Owner A's protected, open, and wide roots share one id and three notes. `t/not-an-owner/room` is refused before any table insert. The table unit test fills a cap of 2, refuses the next owner without eviction, then refuses `checked_add` at `u64::MAX`.

Fixture SHA-256 `54a15bfeab838ebc1c0f6029fdad8d50b83770e57dbb3bf0f4490db45a06cd64`.

## Earlier passing run

The run below used the truncated prefix as the account id. It is not an identity proof.

Framework, one offline job, existing `/tmp/moq-hook-target`, rustc 1.98.1, `CARGO_BUILD_JOBS=1`, `RUSTUP_TOOLCHAIN` unset. No `hook-spike`.

Earlier jobs on this slot, released before the pass:

- `2026-11-30T19:25:46Z` `CARGO_STATUS=101`. `owner_of_root` was not exported, and `Flow` is not `Ord`.
- `2026-11-30T19:26:50Z` and `19:27:53Z` `CARGO_STATUS=patch`. The product hunk's blank context line did not apply. The two-line hunk does.
- `2026-11-30T19:54:21Z` `CARGO_STATUS=101`. An extra segment after `~open` is a valid root.
- `2026-11-30T19:55:47Z` `CARGO_STATUS=101`. Publisher-only wrote no 32-byte note.
- `2026-11-30T19:56:59Z` `CARGO_STATUS=101`. `with_subscriber` moved the producer.
- `2026-11-30T19:57:53Z` and `19:58:54Z` `CARGO_STATUS=101`. `follow` returned `Error::Closed` because the session had already ended.
- `2026-11-30T20:11:02Z` `CARGO_STATUS=101`. Publisher closed `MoqNet(Session(Unauthorized))` after the decider dropped the lease producer.
- `2026-11-30T20:12:24Z` `CARGO_STATUS=101`. Known-N matched. B's two sessions had not released yet.

Passing job:

- Begin `2026-11-30T20:12:46Z`
- End `2026-11-30T20:13:18Z`
- `CARGO_STATUS=0`
- `verified_owner_is_the_account_for_real_known_n`: 1 passed, 1.78s
- Binary `/tmp/moq-hook-target/debug/deps/account_owner-37731e3335d215b2`
- Release `2026-11-30T20:13:18Z account-owner CARGO_STATUS=0`
- Scratch trees `/tmp/moq-admit` and `/tmp/relay-supervise` removed. Target dir kept. Log `/tmp/account-run.log`.

Owner A on `t/<A>/room`, `t/<A>/~open/studio`, and `t/<A>/extra/room` shares one account and three 32-byte ingress notes. Owner B on `t/<B>/room` is a different account and one 32-byte note. No other account id is charged. Both setup-guard session counts return to 0.

## Patch order

The ten frozen patches stay byte-identical (hook `-p1`, then `-p0` wt-setup, fanout, refusal, datagram, chunk, canon-scatter, admission-guard, report-barrier, observer-terminal). Then:

| file | strip | SHA-256 |
|---|---|---|
| `moq-4a6f52248-account-owner.patch` | `-p0` | `68b65c9ea7502118b024ef88d5076c7faede6b100275e3a37136b0388c13b506` |

Scratch product, after frozen `mjolnir-admission-observe.patch`:

| file | strip | SHA-256 |
|---|---|---|
| `mjolnir-account-owner.patch` | `-p0` | `d33850750cb193991f26417b17bdb4e03a26b0487676643692e01389c5ed258a` |

Fixture `account-owner.rs` SHA-256 `54a15bfeab838ebc1c0f6029fdad8d50b83770e57dbb3bf0f4490db45a06cd64`, copied to `tests/account_owner.rs`. The earlier fixture hash `616b6065…` is the truncated prefix.

```
unset RUSTUP_TOOLCHAIN
export PATH=/tmp/rust-1.98.1-root/bin:$PATH
cd /tmp/relay-supervise/native/mjolnir_relay
CARGO_TARGET_DIR=/tmp/moq-hook-target CARGO_BUILD_JOBS=1 \
  cargo test --offline --test account_owner -- --test-threads=1
```

Scratch `Cargo.toml` enables `spike-fixture` on the git `moq-relay` line and patches the moq crates onto `/tmp/moq-admit/rs/*`. It does not enable `hook-spike`.
