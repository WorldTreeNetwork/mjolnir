# Runtime artifact record

Construction only. This file does not accept the artifact, does not move the pin, and does not start phase `owner_book`. Architecture accept remains `reviews/revieweb88c59b-architecture-advise.md` (`e6da96fc`). Parent activation for this construction is the instruction that produced this record.

## Identity

| Item | Value |
|---|---|
| Public base | `4a6f522483168ace392718d68b58a402533c897d` (`rev = 4a6f52248`) |
| `runtime.patch` | 21 files, 118247 bytes, SHA-256 `0c1ed479325379993540caed18ac1d5ef4a1d93d55b8595fc0fbbf5b73700070` |
| `test-overlay.patch` | 33 files, 238170 bytes, SHA-256 `cba5611f192402eb8a8c94ceb4b17e2244c8e9b3a85659b8f97cdf2f80df569d` |
| `repair-test-overlay.patch` | 1 file, 1420 bytes, SHA-256 `8fbd662588522c2cc0681ed467f6dc3c04d4ab84853c5ae14951f63dfcdb26d9` |
| Runtime tree | git tree `414417c3c6e3499ff972e57ca99579f5d074ba0a` after `runtime.patch` |
| 31-overlay postimage | git tree `4f290268c7f6b3405433c903f3527d592759582b`, excluding `*.orig`. Historical. Not rewritten |
| Repair tree | git tree `c107fb07d1067171991b71d53f2314f30e8e168c` after postimage plus `repair-test-overlay.patch` |
| WebRTC | `runtime.patch` does not name `rs/moq-webrtc`. Vendor tree `3ec96c5de36872960ab1a8e8263a0d2cb631e83a` |
| Resolved `iroh` | registry `1.5.0` since lock `26e74f41`. Manifest caret is `1.4.1`. No downgrade |

`reproduce.sh` fetches the public base by full hash when `DEST` is missing, detaches there, and refuses an existing dirty, untracked, or wrong-HEAD checkout before any patch. It checks patch SHA-256s before `patch --batch --fuzz=0 -p1`, then `git write-tree`. `--with-tests` expects the historical postimage `4f290268`. `--with-repair` applies `repair-test-overlay.patch` after that postimage and expects `c107fb07`. Fresh fetch on Framework `2026-12-01T10:21:11Z` produced runtime tree `414417c3`. Dirty status `1`. Wrong HEAD `6b50af77` status `1` and was not reset. `--with-tests` produced `4f290268`. The repair apply was checked locally on that same postimage: two applies both wrote `c107fb07`. Framework did not run this repair.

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

`cargo check -p moq-net --offline --tests --lib --features async,spike-fixture` on the unrepaired postimage is `FIXTURE_STATUS=101` `2026-12-01T10:28:03Z`–`10:28:38Z`. `rs/moq-net/src/lite/publisher.rs:7974` is `fn datagram_send`, a `cfg(test)` struct literal. `DatagramSend::new` already calls `alloc_handoff`. This literal did not. `handoff: 0` is not the repair: `alloc_handoff` starts at 1, and `injected_handoff_err` treats 0 as absent.

`repair-test-overlay.patch` is the named repair on top of postimage `4f290268`. It does not change `runtime.patch` or the historical overlay bytes. The helper calls `alloc_handoff` with `request: 0` (the struct's subscribe id), `path` and `tracked` from the `Scope::default()` it stores, `side: "cfg-test"`, `dialer: false`, an empty peer, and `conn` from `session.address()`. `cfg-test` keeps the row off the relay egress side. The helper has no client flag and no peer node, so those two fields record that absence.

Framework `dorje@100.121.90.25` answered at `2026-12-01T16:37:07Z`. Load `1.37`. No cargo process. Slot file was absent. One job, `CARGO_TARGET_DIR=/tmp/moq-hook-target`, rustc `1.98.1`, `CARGO_BUILD_JOBS=1`, `--offline`.

`reproduce.sh --with-repair` on a clean clone of public base `4a6f52248` wrote tree `c107fb07d1067171991b71d53f2314f30e8e168c`. Patch hashes matched `0c1ed479`, `cba5611f`, and `8fbd6625`.

```
cargo check -p moq-net --offline --tests --lib --features async,spike-fixture
```

`FIXTURE_STATUS=0` `2026-12-01T16:39:30Z`–`16:41:13Z`.

`consumer-graph.sh` on that repair tree: `GRAPH_STATUS=0` `16:41:40Z`. Nineteen packages on the repair tree, vendor `moq-webrtc` tree `3ec96c5d`, `iroh-live` `747b1bd`. Resolved `iroh` is registry `1.5.0`, checksum `40ac5d8330439176254581b6db4bc6f1d947d7cc741fda4e04b96d758addf1db`. The relay lock SHA-256 is `449efdac5ac45397673ec036ab21a30cd88d659f93306bcc3af21ecc580803bd`. The manifest constraint stays caret `1.4.1`. No downgrade.

The retained WebTransport fixture was not recompiled. `repair-test-overlay.patch` does not change `datagram_compose.rs`, `handoff_ids`, or `DatagramSend::new`. The `cfg(test)` helper was the compile break, and the check above covers it.

That loopback copied production `IrohSessions`. Production `admit` never calls `account_session` or `with_stats`. The accepted adapter is the scratch relay patches named in [`loopback-untracked.md`](loopback-untracked.md). Omitting it is fixture assembly. It is not an Iroh 1.5.0 regression. The runtime still has `account_session`: installed book, then `set_account_of`, then `Session::observer_account`. [`test-consumer.patch`](test-consumer.patch) is the named scratch consumer that restores that call path, the `SessionGate` hold, and the `Guard` / `owner_of_root` exports. [`iroh-loopback.sh`](iroh-loopback.sh) applies it. Production pin and wiring stay unchanged.

```
cargo test --offline --test datagram_compose_iroh --features spike-fixture -- --test-threads=1
```

`LOOP_STATUS=101` `2026-12-01T16:51:05Z`–`16:53:01Z`. The test ran 11.75s. One reader received the payload and one missed. Ingress reserve was `[]`, expected `[32]`. All three handoff rows were `side: egress`, empty path, `account: Some(0)`, `permit_tracked: Some(false)`. Outcomes were `send_ok`, `send_ok`, `injected_presend`. The book did not record the ingress reserve. Host log `/tmp/mj132-r4-loop2.log` is the diagnostic. This is not a public-network run and not artifact acceptance.

The recipe commit `cf829259b87a1083273ed855b346e0bff2b620ad` names `test-consumer.patch` SHA-256 `3ce7069d03da2ad0303fdecf9d4ab028ab0141adbae9eac8c8735f5949474c03`. `reproduce.sh --with-repair` wrote tree `c107fb07` again. `iroh-loopback.sh` applied that patch onto a copy of production and the same 19-package path table. One job, existing `/tmp/moq-hook-target`, `--offline`, `spike-fixture` only. The pre-payload assert is `account_session(&name)` with account nonzero and `mapped.account()` equal to that account. Book assertions were not weakened.

`LOOP_STATUS=0` `2026-12-01T16:59:22Z`–`17:00:54Z`. Finished the test profile in 1m 19s. `iroh_datagram_handoff_releases_one_reader` passed in 11.70s. Binary `datagram_compose_iroh-ca487e444c82cade`. Id 1 stays the dialer upstream `send_ok`: empty path, account `Some(0)`, slot `Some(0)`, `permit_tracked: Some(false)`. Id 2 is path `t/4K2V1kpVycZ6qSFsNdz2FtpNxnJs17eBNzf9rdCMcKoe/grams`, account `Some(1)`, slot `Some(5)`, `permit_tracked: Some(true)`, `send_ok`. Id 3 is the same path, account `Some(1)`, slot `Some(3)`, `permit_tracked: Some(true)`, `injected_presend`. The row field `tracked` stayed false on all three. `UPSTREAM_UNTRACKED 1 ROWS 3`. The runtime tree stayed `414417c3`. Resolved iroh stayed the existing registry 1.5.0 closure. Production pin and wiring stayed unchanged. This pass is not artifact acceptance.

## Counts

- Runtime patch files: 21. Historical overlay files: 33. Repair patch files: 1 (`lite/publisher.rs` only).
- Redirected moq-source packages: 19, one path each.
- Vendor WebRTC path: 1 (`moq-webrtc` 0.3.12).
- iroh-live git packages left on `747b1bd`: 6, including `moq-transport-iroh` and the `moq-ext-*` crates from that repo.
- Production Cargo, vendor, and pin files changed: 0.

## Gates still open

1. Artifact acceptance of this record. This construction does not accept itself. The `async,spike-fixture` check passed. The named test-consumer loopback passed. Neither is acceptance.
2. The omitted-adapter log stays the diagnostic (`LOOP_STATUS=101`). The named adapter run is the book check (`LOOP_STATUS=0`). Product Iroh wiring is still absent.
3. Product wiring for phase `owner_book`. `mint_iroh` stays the partial phase. No deploy.
4. Fork publication is not a gate.

License draft: [`NOTICE-moq.md`](NOTICE-moq.md). Patch table template: [`scratch-patch.toml`](scratch-patch.toml).
