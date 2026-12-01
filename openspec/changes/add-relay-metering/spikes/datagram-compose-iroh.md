# Iroh datagram composition and handoff trace

Review `1c518ce9` accepts `02c7682f` only as a WebTransport pre-send injection. This row is the two carry-ins: a tagged handoff trace, and one negotiated Iroh datagram composition on the same `DatagramSend`. It is still a labeled injection before `send_datagram`, not an Iroh transport `Err`. The scripted unit `c6cc42da` is not repeated. Pin `4a6f52248` is unchanged. The 29 frozen patches stay byte-identical, including datagram-compose `256fca66f52141b425818662c5b1064bef6a56ea1f0e0fc41105811aaf97750f`.

## Trace

`spike-fixture` only. Cap 32 rows. Each `DatagramSend` records request id, path, side, dialer, peer hop, connection address, then the permit account, slot, and tracked bit, then `injected_presend` or `send_ok` or `send_err`, then drop. `Scope::is_tagged` is false on the delegated consumer scope. The permit tracked bit is the account signal.

The passing log has three rows, all dropped after the sessions drop:

- Id 1: dialer, empty path, request 0, permit untracked, `send_ok`. That is the publisher client's upstream send. It does not enter the book. It is not an idle object and not a permit leak.
- Id 3: relay path `t/<owner>/grams`, request 1, account of the verified owner, permit tracked, slot 3, `injected_presend`. That slot is the egress release.
- Id 2: same path and account, permit tracked, slot 5, `send_ok`. That slot is the egress commit.

No constructed row lacked an outcome. No second local take.

## What the fixture drives

Loopback Iroh, `RelayMode::Disabled`, both ends on `127.0.0.1`. ALPN and client versions are `moq-lite-06`. `set_lite06_only(true)`. One verified owner `[0x31; 32]`. The publisher connects and appends 32 bytes `0xA5` at sequence 0 on `t/<owner>/grams` track `tone`. Two readers finish `info()` first. `arm_next_handoff` then claims the next construction. Ingress reserve and commit are 32 once. Ingress release is empty. Egress reserve is `[32, 32]`, one release, one commit, outstanding 0. One reader receives the 32 bytes. The other misses. All three sessions stay open at 400 ms. Admission sessions are at least 3, then 0 after drop. `begin_pull` and `end_pull` match. Session-pull true and false edges match.

## Iroh datagram semantics, from source

Pinned `iroh-live` `747b1bd` depends on `iroh` 1.4.1. `moq-transport-iroh` `transport.rs` `send_datagram` forwards `Connection::send_datagram` and ignores `SendOptions`. `max_datagram_size` is `connection.max_datagram_size().unwrap_or(0)`. Iroh 1.4.1 documents that `send_datagram` returns `Result`, and that older queued datagrams may be dropped to make room without that call returning `Err`. `SendDatagramError` maps to `TransportError::Datagram`. This job does not force that `Err`. A full queue that returns `Ok` while dropping is still not a refund.

## Not claimed

Not an actual Iroh adapter failure. Not a full gate. Not export, debt bounds, or enforcement. WebTransport composition stays the accepted `02c7682f` row.

## Still open

The two integration defects from review `80e5a965` are compiled in [fixture-compat.md](fixture-compat.md). Full feasibility acceptance is that next review. Phase C is not started: export, debt retention bounds, and enforcement.

## Job

Framework `dorje@100.121.90.25`. rustc 1.98.1. `CARGO_BUILD_JOBS=1`. `--offline`. `CARGO_TARGET_DIR=/tmp/moq-hook-target`. One cargo. Slot claimed `2026-12-01T08:41:49Z`, released `2026-12-01T08:42:30Z`. Scratch trees removed. Target kept.

Successor `moq-4a6f52248-datagram-iroh.patch` SHA-256 `2daf63cc7dfce859b978845802b5503d3ea590617faeec913980883e15f13d5e` (6511 bytes). Apply `-p1` after frozen datagram-compose. Fixture `datagram-compose-iroh.rs` SHA-256 `05a08cf9d3849da2b87cc0211c0cd270cfa5d14afcb5a7a936e955b1e9e80ad1`.

```
cargo test --offline --test datagram_compose_iroh -- --test-threads=1 --nocapture
```

- `2026-12-01T08:36:26Z`–`08:36:51Z` `CARGO_STATUS=101`. The else arm was not patched, so the trace module was not installed.
- `2026-12-01T08:37:49Z` edit failed before cargo (`EDIT_FAIL`). The real else calls `note_dropped` before `release`.
- `2026-12-01T08:38:00Z`–`08:40:12Z` `CARGO_STATUS=101`. Relative name `grams` did not announce on Iroh.
- `2026-12-01T08:40:45Z`–`08:41:24Z` `CARGO_STATUS=101`. Book matched. `Scope::is_tagged` is false on the delegated scope. The permit tracked bit is true for both relay sends. Id 1 is the untracked dialer `send_ok`.
- `2026-12-01T08:41:49Z`–`08:42:30Z` `CARGO_STATUS=0`. `iroh_datagram_handoff_releases_one_reader` passed, 11.68s. Compile 29.05s. Binary `datagram_compose_iroh-b63f5ac46ec66032`.
