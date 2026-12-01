# Runtime artifact record

Construction only. This file does not accept the artifact, does not move the pin, and does not start phase `owner_book`. Architecture accept remains `reviews/revieweb88c59b-architecture-advise.md` (`e6da96fc`). Parent activation for this construction is the instruction that produced this record.

## Identity

| Item | Value |
|---|---|
| Public base | `4a6f522483168ace392718d68b58a402533c897d` (`rev = 4a6f52248`) |
| `runtime.patch` | 21 files, 118247 bytes, SHA-256 `0c1ed479325379993540caed18ac1d5ef4a1d93d55b8595fc0fbbf5b73700070` |
| `test-overlay.patch` | 33 files, 238170 bytes, SHA-256 `cba5611f192402eb8a8c94ceb4b17e2244c8e9b3a85659b8f97cdf2f80df569d` |
| Runtime tree | git tree `414417c3c6e3499ff972e57ca99579f5d074ba0a` after `runtime.patch` |
| 31-overlay postimage | git tree `4f290268c7f6b3405433c903f3527d592759582b`, excluding `*.orig` |
| WebRTC | `runtime.patch` does not name `rs/moq-webrtc`. Vendor tree `3ec96c5de36872960ab1a8e8263a0d2cb631e83a` |
| Resolved `iroh` | registry `1.5.0` since lock `26e74f41`. Manifest caret is `1.4.1`. No downgrade |

`reproduce.sh` fetches the public base by full hash when `DEST` is missing, detaches there, and refuses an existing dirty, untracked, or wrong-HEAD checkout before any patch. It checks both patch SHA-256s before `patch --batch --fuzz=0 -p1`, then `git write-tree`. `--with-tests` expects the postimage tree. Fresh fetch on Framework `2026-12-01T10:21:11Z` produced runtime tree `414417c3`. Dirty status `1`. Wrong HEAD `6b50af77` status `1` and was not reset. `--with-tests` produced `4f290268`.

`.orig` files from offset hunks in `apply-evidence.sh` are not part of either patch.

## What the runtime patch keeps

Observer and `Meter` reserve/commit/release/settle, writer debt, canonicalize after the model lock drop, setup admission and `supervise` hold (`no_hold` so the existing relay auth test matches the new argument), `set_account_of`, `set_lite06_only`, pull gate, datagram demand and the pending queue, and a real `send_datagram` `Err` release. `auth_lifetime.rs` passes `no_hold()` because that signature is production.

`demand_watch.rs` in the runtime tree is only `pending_deadline()`, fixed at two seconds. Route notes, watches, maps, the metadata gate, setters, the report hook, `LAST_ACCOUNT`, scratch slots, `MOQ_RELAY_SPIKE_SLOTS`, and `pull_gate_probes` are not in the runtime patch. The overlay puts them back. The postimage tree stays `4f290268`.

## What the test overlay adds back

`hook-spike`, `spike-fixture`, `resolving-hold`, `hook-ext`, the four bins, `hook_spike.rs`, `datagram_compose.rs`, `fanout.rs`, `wt_setup.rs`, report-pause, labeled handoff injection, `fail_datagrams` on the scripted test transport, cfg widening (`hook-spike` beside `test`), and the Cargo.lock `hook-ext` package. Applying runtime then overlay reproduces the postimage byte for byte. Those cfg and file differences are the overlay, not a second runtime behavior.

Scratch features are absent from `runtime.patch`. `spike-fixture` is not a default feature.

## Build

Host `dorje@100.121.90.25`. `PATH=/tmp/rust-1.98.1-root/bin` first, `RUSTUP_TOOLCHAIN` unset, `CARGO_TARGET_DIR=/tmp/moq-hook-target`, `CARGO_BUILD_JOBS=1`, `--offline`. One cargo at a time.

Feature-off, inside the runtime tree:

```
cargo check -p moq-net --offline --lib --features async
```

On the fresh tree `414417c3`:

`CHECK_STATUS=0` `2026-12-01T10:23:12Z`–`10:23:20Z`.

Runtime-default tests, same tree, `--features async` only, filter `runtime_default_seams`, `--test-threads=1`. No `hook-spike`, `spike-fixture`, or `resolving-hold`. `SEAM_STATUS=0` `2026-12-01T10:17:09Z`–`10:18:23Z`. Five passed: `datagram_send_releases_unsent_once`, `pending_deadline_is_fixed_two_seconds`, `pending_deadline_drops_a_backdated_body_once`, `replaced_route_releases_its_queue_and_keeps_the_new_one`, `pull_drop_ends_once_and_returns_idle`. The overlay deletes that module so the postimage stays exact.

Scratch consumer from `consumer-graph.sh` (new directory, copy of `native/mjolnir_relay` plus `native/vendor/moq-webrtc`). `[patch."https://github.com/moq-dev/moq"]` redirected the nineteen packages onto the fresh runtime tree. `cargo metadata --filter-platform x86_64-unknown-linux-gnu` `GRAPH_STATUS=0` `2026-12-01T10:21:56Z`–`10:21:57Z`. Record: [`consumer-graph.json`](consumer-graph.json). One path each. No `github.com/moq-dev/moq` git identity left. Vendor tree `3ec96c5de36872960ab1a8e8263a0d2cb631e83a`. Six `iroh-live` packages stayed `747b1bd0567d2f6b019a89633c04e6561ccac460`. Resolved `iroh` is registry `1.5.0`.

```
cargo check -p mjolnir-relay --offline --lib
```

`RELAY_CHECK=0` `2026-12-01T10:23:25Z`–`10:23:54Z`.

Opt-in, on the postimage tree, separate from the runtime check:

```
cargo check -p moq-net --offline --tests --bins --features hook-spike
```

`OPTIN_STATUS=0` `2026-12-01T10:27:08Z`–`10:27:47Z`.

`cargo check -p moq-net --offline --tests --lib --features async,spike-fixture` is `FIXTURE_STATUS=101` `2026-12-01T10:28:03Z`–`10:28:38Z`: `DatagramSend` missing `handoff`. That initializer is in the frozen postimage. This send-back does not edit it. The established Iroh loopback test was not re-run. The closure's resolved `iroh` is still `1.5.0`. No downgrade. No public-network run.

## Counts

- Runtime patch files: 21. Overlay files: 33.
- Redirected moq-source packages: 19, one path each.
- Vendor WebRTC path: 1 (`moq-webrtc` 0.3.12).
- iroh-live git packages left on `747b1bd`: 6, including `moq-transport-iroh` and the `moq-ext-*` crates from that repo.
- Production Cargo, vendor, and pin files changed: 0.

## Gates still open

1. Artifact acceptance of this record. This construction does not accept itself.
2. Product wiring for phase `owner_book`. `mint_iroh` stays the partial phase. No deploy.
3. Fork publication is not a gate.

License draft: [`NOTICE-moq.md`](NOTICE-moq.md). Patch table template: [`scratch-patch.toml`](scratch-patch.toml).
