# Payload quota weak abort on negotiated lite-06

Successor of review `1beca00a`, which accepts `098d0365` as the lite-06 stream profile and canonical-owner known-N. Owner-level WebTransport notices in that run are not reader-labelled. This row is the payload-quota close. It is not a production change and not a full gate. Pin `4a6f52248` is unchanged. Frozen patches through lite-06 stay byte-identical, including moq lite-06 `50d677cebb4e2b8886bfd371c43f14c8b987fb722a154d6aa1660525b455ecec`, Iroh adapter `c87c324b46c43d34b14d7027d06b80863ddc171034bc116870e05e6226658aa4`, moq account-owner `68b65c9ea7502118b024ef88d5076c7faede6b100275e3a37136b0388c13b506`, and product export `d33850750cb193991f26417b17bdb4e03a26b0487676643692e01389c5ed258a`.

The new moq patch applies `-p0` after that series. `stats::Session` carries an `AbortSlot` (`Arc<Mutex<Weak<SessionGate>>>`). `connection::start` clones the stats session before `with_stats`, and after the setup guard is admitted calls `SessionGate::hold`. The strong gate lives in the supervise join. Meters copy the slot. `Meter::refuse` calls `hook.refuse` and then fires `session.abort(Error::Cancel)` once. The book is not the closer. A second refuse does not abort again.

## What the fixture drives

One flag-on WebTransport relay, moq-lite-06 only. Two verified owners. The book allows every reserve until both readers have subscribed, then returns `None` only for owner A's egress of 32 bytes. That is the reader serve path: `Writer::frame` reserves and returns before the payload chunk is buffered. A's publisher ingress is not refused. Owner B then publishes and reads the same 32-byte object.

A's reader `closed()` is an error whose `Debug` contains `Cancel` and does not contain `Unauthorized`. A's publisher and both of B's sessions are still open after that close. B's reader payload equals the 32 `0xA5` bytes. A's egress notes do not contain 32. The refuse callback recorded A and not B. A's admission session count drops by one. A's `end_pull` and session-pull false edge each advance by one. B's session count stays.

Request-local fetch `Unauthorized` (review of `b677d830`) stays a stream error on a live session. This row does not rebuild that matrix. `begin_pull` false is also not this close: the book admits the pull, then the payload reserve fails.

Datagram lifetime, a coalesced pull, and a shared-owner first/last race are not in this fixture. Scripted datagram accounting and the scripted Writer remainder stay in their accepted scopes.

## Run

Framework, one offline job, existing `/tmp/moq-hook-target`, rustc 1.98.1 first on `PATH`, `unset RUSTUP_TOOLCHAIN`, `CARGO_BUILD_JOBS=1`, `--offline`, `--test-threads=1`.

`CARGO_BEGIN 2026-11-30T21:41:35Z`, `CARGO_END 2026-11-30T21:44:07Z`, `CARGO_STATUS=0`. Test `quota_abort_closes_only_the_offending_reader` passed, 1.26s. Binary `/tmp/moq-hook-target/debug/deps/quota_abort-0375a614a05561dd`. Slot released with `CARGO_STATUS=0`. Scratch trees removed. `/tmp/moq-hook-target` kept.

```
cargo test --offline --test quota_abort -- --test-threads=1
```

The driver applies the frozen series, then `moq-4a6f52248-quota-abort.patch` `-p0`, the unchanged product observe, account-export, and lite-06 Iroh patches, and copies `quota-abort.rs` to `tests/quota_abort.rs`. Scratch `Cargo.toml` adds `spike-fixture` and `[patch]` onto `/tmp/moq-admit/rs/*`. No `hook-spike`. Committed `native/mjolnir_relay/Cargo.toml` is not edited.

## Artifacts

- `moq-4a6f52248-quota-abort.patch` `e56a78eac4a608d9f3939a25faca581ff6b078182ca2751c2507e3eaf3e61904`
- `quota-abort.rs` `05fd0a74206d91a35ae29b18310e09bdaee1711b419bc2bc7770f4637787c431`

Not a full gate.
