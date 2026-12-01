# Partial lite-06 FETCH cancel

Review `e5192fc6` accepts the model-chunk increment in `328fc3f7` and leaves this row open. Local `frame::Producer` Drop is not a wire FETCH. This successor drives `RequestServe<FetchServe>`.

The version is the parsed token `moq-lite-06`, the same token a lite-06-only SETUP selects. This probe does not open a WebTransport session and does not run connection setup. `ScriptedSession::with_send_window(10)` is an injected window. `Log::ack` is an injected ack. Neither is a QUIC credit update or a QUIC ACK frame.

## Bytes

Owner A publishes 32 bytes `0xF6` and fetches them. The book is a `Reserve` implementation. The probe only reads it.

| callback | range | len | flow |
| --- | --- | --- | --- |
| reserve, commit | 0 | 32 | ingress |
| reserve | 2 | 32 | egress |
| settle | 2 | 8 | egress |
| release | 2 | 24 | egress |

The two bytes before offset 2 are the lite-06 frame header (timestamp 0, size 32). The injected window accepts those two bytes plus 8 payload bytes, then parks. The injected ack covers that 10-byte prefix and settles the 8 payload bytes. The requester then FINs. `FetchServe` is not graceful, so the serve aborts. The 24 unwritten payload bytes release once. The 8 written payload bytes are not released. Debt stays 0. Ingress stays committed at 32. Egress commit stays 0. Cap 64, residue 24, and `assert_settled_books` holds.

Owner B is a second book. It publishes and fetches 4 bytes `0xB2` with no window and an injected ack of the whole reply. Ingress commit 4 at range 0. Egress reserve and settle 4 at range 2. Release 0. Debt 0. That positive traffic is unchanged by A's cancel.

## Pull and setup

Each fetch meter takes one session-pull edge and drops it (`true` then `false`, `ops` back to 0). That edge is not the byte release: the 8 settled bytes stay settled. This path never calls connection setup, so it does not hold a relay setup slot.

## Not claimed

No WebTransport SETUP exchange. No remote-publisher lookup. No post-reserve `write_frame` abort. No export or enforcement. Not a full gate. Production pin stays `4a6f522483168ace392718d68b58a402533c897d`. Frozen 26 patches are unchanged. `hook-spike` stays off the committed pin. The scratch feature also enables `kio/sim` so the origin driver can run.

## Next residual

Reachable post-reserve abort. `Handle::abort` / `abort_open` (review `e5192fc6`: group.rs 2605, 2612) can close the copy while reserve has dropped the model lock. `commit_abort` marks the copy aborted (2884–2926). `modify` (1482) then returns an error. The `write_frame` error arm (1839–1845) releases the full reserved size once and does not store or commit. A later write must not reserve again. The changed-index check after relock (1847) stays defensive. This FetchServe probe does not enter that window.

## Job

Framework `dorje@100.121.90.25`. rustc 1.98.1. `CARGO_BUILD_JOBS=1`. `--offline`. `CARGO_TARGET_DIR=/tmp/moq-hook-target`. `RUSTUP_TOOLCHAIN` unset. Slot `/tmp/mj132-slot-held`, released `2026-12-01T05:52:28Z`.

`moq-4a6f52248-partial-fetch.patch` SHA-256 `9687184fc82b7a6b37ac73363150bc3e0721fead647a7044858d88c16caa3e06`. Apply `-p1` after frozen model-chunk `5fc3079d723fafb77a3e34e5e696eb0ba9d5245e7e0930c862dbc4be8b25413e`.

```
cargo run --offline --features hook-spike -p moq-net --bin partial_fetch
```

The binary calls only `hook_spike::partial_fetch_cancel`. It does not rerun `hook_spike::run` or the six datagram tests.

- `2026-12-01T05:47:58Z` `CARGO_STATUS=101`. Test-only helpers and `{:?}` on the scripted streams.
- `2026-12-01T05:49:58Z`–`05:50:07Z` `CARGO_STATUS=101`. `Reserve` is implemented for the ledger, not for `Arc`.
- `2026-12-01T05:50:28Z`–`05:50:51Z` `CARGO_STATUS=101`. A noop poll parked before the origin driver wrote any byte.
- `2026-12-01T05:51:40Z`–`05:51:47Z` `CARGO_STATUS=101`. Byte rows matched. The assertion that session-pull events stay empty did not. The edge is one open and one close.
- `2026-12-01T05:52:24Z`–`05:52:28Z` `CARGO_STATUS=0`. Printed `partial-fetch ingress_committed=32 egress_settled=8 egress_released=24 debt=0 other_committed=4 other_settled=4 pull_edges=1`.

`/tmp/moq-admit` was removed. The target directory stayed.
