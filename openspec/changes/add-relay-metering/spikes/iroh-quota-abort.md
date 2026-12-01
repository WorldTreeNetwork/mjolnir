# Iroh payload weak abort

Review `b8ee277b` accepts the post-reserve abort in `7b15454a`. This row is the Iroh reader close. It mirrors the accepted WebTransport quota abort in `e1fee97a` (`e56a78ea`). It does not repeat the known-N profile. It is not a FETCH and not a full gate. Pin `4a6f52248` is unchanged. The 28 accepted moq patch bytes stay as they are, including post-reserve `8303b4d8b70dd16c32786146c58e357b9d4a6af09802f1bcc06ce849faac4b62`.

`IrohSessions::serve` holds `SessionGate` across `run` and drops it when that run returns. The stats clone shares the abort slot with the meters taken at `with_stats`. Arming the gate inside `admit` and dropping it before `run` would leave those meters with a dead weak handle.

## What the fixture drives

Loopback Iroh, `RelayMode::Disabled`, both ends bound on `127.0.0.1`. The handler and the client select `moq-lite-06`. Two verified owners differ at byte 31. The same `Admission` map admits the Iroh sessions. The book allows every reserve until both readers have subscribed, then returns `None` only for owner A's egress of 32 bytes. That is before the reader chunk is handed off. `Meter::refuse` records A and fires `session.abort(Error::Cancel)` once through the gate held for that run.

A's reader `closed()` Debug contains `Cancel`, does not contain `Unauthorized`, and is not a timeout. A's publisher and both of B's sessions stay open. B's reader receives 32 bytes `0xA5`. A's egress notes do not contain 32. A's admission count drops by one. A's `end_pull` and session-pull false edge each advance by one. B's session count stays.

The book is then disarmed. A new reader on A, same publisher, receives the cached 32 bytes `0xA5` and a later frame of 32 bytes `0xB6`. That reader stays open. A's egress notes then contain 32.

## Not claimed

No WebTransport payload path. Datagram handoff is [datagram-compose.md](datagram-compose.md). No export. The known-N profile matrix is not rerun. Not a full gate.

## Still open

- WebTransport datagram injection composition is narrowly accepted in [review02c7682f](../reviews/review02c7682f.md). Iroh composition and tagged handoff attribution remain finite carry-ins; no full matrix acceptance or Phase C implementation authorization. Preserve `c6cc42da`.
- Export, debt retention bounds, and enforcement. Phase C. Not started.

## Job

Framework `dorje@100.121.90.25`. rustc 1.98.1. `CARGO_BUILD_JOBS=1`. `--offline`. `CARGO_TARGET_DIR=/tmp/moq-hook-target`. `RUSTUP_TOOLCHAIN` unset. Slot released `2026-12-01T07:45:25Z`.

Product patch `mjolnir-iroh-quota-gate.patch` SHA-256 `75f9b4951ace18acc3ac0161604490a045b455b75058435e5a588deb5ef05d2b`. Apply `-p1` after `mjolnir-lite06-iroh.patch`. Fixture `iroh-quota-abort.rs` SHA-256 `6a85cb681bb8c573a31cc63625fe8dfce0b39b988ae55e2489ac92d8ce0469aa`.

```
cargo test --offline --test iroh_quota_abort -- --test-threads=1
```

- `2026-12-01T07:41:03Z`–`07:42:49Z` `CARGO_STATUS=101`. `Session::closed` returns `moq_net::Error`, not `moq_tokio::Error`.
- `2026-12-01T07:43:12Z`–`07:44:08Z` `CARGO_STATUS=101`. The reconnected reader returned the cached `0xA5` group before the later frame. The assertion was not weakened.
- `2026-12-01T07:44:47Z`–`07:45:25Z` `CARGO_STATUS=0`. `iroh_quota_abort_closes_only_the_offending_reader` passed, 5.74s.

`/tmp/moq-admit` and `/tmp/relay-supervise` were removed. The target directory stayed.
