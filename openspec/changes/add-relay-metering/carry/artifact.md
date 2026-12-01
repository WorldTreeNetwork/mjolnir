# Runtime artifact record

Construction only. This file does not accept the artifact, does not move the pin, and does not start phase `owner_book`. Architecture accept remains `reviews/revieweb88c59b-architecture-advise.md` (`e6da96fc`). Parent activation for this construction is the instruction that produced this record.

## Identity

| Item | Value |
|---|---|
| Public base | `4a6f522483168ace392718d68b58a402533c897d` (`rev = 4a6f52248`) |
| `runtime.patch` | 21 files, 134799 bytes, SHA-256 `32f0e486df44824cb810d521229b7d7bb5cd28883bc493296a667f9f052eb2ef` |
| `test-overlay.patch` | 31 files, 186152 bytes, SHA-256 `77eec3ce68336b5d7e8e2e89a2ae5dbdd3c0649df1215e3443db39659c327863` |
| Runtime tree | git tree `f270c9ccf2f90f5c42cb981f1eca1223a2e713fe` after `runtime.patch` |
| 31-overlay postimage | git tree `4f290268c7f6b3405433c903f3527d592759582b`, excluding `*.orig` |
| WebRTC | `runtime.patch` does not name `rs/moq-webrtc` |

`reproduce.sh` checks a clean `HEAD` equal to the base, then `patch --batch --fuzz=0 -p1`. `--with-tests` applies the overlay. On Framework, apply of both patches onto a pristine local clone of the base matched the evidence postimage with `diff -rq` (`.git`, `target`, and `*.orig` excluded). A dirty status is a script failure. This turn did not fetch GitHub; the object was already the detached HEAD of that clone. The script's missing-directory path is `git clone https://github.com/moq-dev/moq`.

`.orig` files from offset hunks in `apply-evidence.sh` are not part of either patch.

## What the runtime patch keeps

Observer and `Meter` reserve/commit/release/settle, writer debt, canonicalize after the model lock drop, setup admission and `supervise` hold (`no_hold` so the existing relay auth test matches the new argument), `set_account_of`, `set_lite06_only`, pull gate, datagram demand and the pending queue, and a real `send_datagram` `Err` release. `auth_lifetime.rs` passes `no_hold()` because that signature is production.

`demand_watch.rs` stays in the runtime tree. Route notes, `watch`, and the metadata gate are called from the pending-queue path and default off (`watch` false, gate unarmed). They are not behind `spike-fixture`. That is residual observation in the runtime patch, recorded for review rather than claimed as stripped.

## What the test overlay adds back

`hook-spike`, `spike-fixture`, `resolving-hold`, `hook-ext`, the four bins, `hook_spike.rs`, `datagram_compose.rs`, `fanout.rs`, `wt_setup.rs`, report-pause, labeled handoff injection, `fail_datagrams` on the scripted test transport, cfg widening (`hook-spike` beside `test`), and the Cargo.lock `hook-ext` package. Applying runtime then overlay reproduces the postimage byte for byte. Those cfg and file differences are the overlay, not a second runtime behavior.

Scratch features are absent from `runtime.patch`. `spike-fixture` is not a default feature.

## Build

Host `dorje@100.121.90.25`. `PATH=/tmp/rust-1.98.1-root/bin` first, `RUSTUP_TOOLCHAIN` unset, `CARGO_TARGET_DIR=/tmp/moq-hook-target`, `CARGO_BUILD_JOBS=1`, `--offline`. One cargo at a time.

Feature-off, inside the runtime tree:

```
cargo check -p moq-net --offline --lib --features async
```

`CHECK_STATUS=0` `2026-12-01T09:40:26Z`–`09:40:33Z`, 7.25s. Warnings only (dead code and missing docs on the observation module). An earlier check the same minute failed on two strip leftovers (`subscriber.rs` doc comment, `stats.rs` extra brace) and those leftovers were removed before this green check. `test_transport.rs` was returned to the base after this check; that file is `cfg(test)` and is not in the lib the check compiled. It now lives only in the overlay.

Scratch consumer `/tmp/moq-consumer/mjolnir_relay` (copy of `native/mjolnir_relay` plus `native/vendor/moq-webrtc`, not a committed Cargo edit). `[patch."https://github.com/moq-dev/moq"]` redirected 19 packages onto `/tmp/moq-runtime/rs`: hang, kio, kio-macros, moq-auth, moq-congestion, moq-crypto, moq-json, moq-loc, moq-msf, moq-mux, moq-net, moq-pattern, moq-quic, moq-relay, moq-sock, moq-stats, moq-tokio, moq-uring, qmux.

```
cargo check -p mjolnir-relay --offline --lib
```

`CHECK_STATUS=0` `2026-12-01T09:42:22Z`–`09:44:37Z`, 2m 14s. The scratch lock has 33 interesting rows and no duplicate name. None of hang, kio, kio-macros, qmux, or the `moq-*` crates that come from `moq-dev/moq` still use that git source. `moq-webrtc` compiled from `/tmp/moq-consumer/vendor/moq-webrtc`. `iroh-live`, `iroh-live-node`, `moq-ext-access`, `moq-ext-adaptive`, `moq-ext-json`, and `moq-transport-iroh` stayed `747b1bd0567d2f6b019a89633c04e6561ccac460`. `iroh` stayed registry `1.5.0`, the version already in `native/mjolnir_relay/Cargo.lock` (the manifest constraint is caret `1.4.1`). `cargo metadata --offline` then tried to fetch `gloo-timers` and was not used; the lock above is the identity record.

No second run of the hook matrix or `datagram_compose`.

## Counts

- Runtime patch files: 21. Overlay files: 31.
- Redirected moq-source packages: 19, one path each.
- Vendor WebRTC path: 1 (`moq-webrtc` 0.3.12).
- iroh-live git packages left on `747b1bd`: 6, including `moq-transport-iroh` and the `moq-ext-*` crates from that repo.
- Production Cargo, vendor, and pin files changed: 0.

## Gates still open

1. Artifact acceptance of this record. This construction does not accept itself.
2. Product wiring for phase `owner_book`. `mint_iroh` stays the partial phase. No deploy.
3. Fork publication is not a gate.

License draft: [`NOTICE-moq.md`](NOTICE-moq.md). Patch table template: [`scratch-patch.toml`](scratch-patch.toml).
