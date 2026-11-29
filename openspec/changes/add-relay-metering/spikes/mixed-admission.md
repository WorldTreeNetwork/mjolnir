# Mixed WebTransport and Iroh admission

Product pin stays `4a6f522483168ace392718d68b58a402533c897d`. `d2460fa0` remains the in-process assess unit only.

## What this row is

`tests/mixed_admission.rs` signs an EdDSA JWT, `assess` verifies it, and `Admission::decide` keys `grant.root`. One `Arc<Admission>` (cap 1) is passed to `spawn_shared_web_guard` and `IrohSessions::with_admission`. The WebTransport path grants `lease::Producer::new`, not `Consumer::fixed`, and drops the guard when `Producer::poll_closed` resolves. Iroh still admits through `TokenPolicy` then `billable_root` on the prefixed `t/<owner>/**` patterns. Real loopback WebTransport and real Iroh sockets.

`with_limits` still allocates its own map. `main` still calls `spawn_web_decider`. This seam is not installed as the process default.

## Observer book

Not in this row. At pin `4a6f522`, `moq_net::stats::Meter` is crate-private and `Bill::default().deliver` does not count. The scratch ledger (`hook_spike` `Reserve`) is `pub(crate)` behind feature `hook-spike`, which `native/mjolnir_relay/Cargo.toml` does not enable. `mjolnir_relay::Admission` cannot name that book without a new public type. Smallest later adapter: one scratch-only `pub` test accessor on the patched `moq-net`, plus a scratch path dependency that does not change this pin. No stand-in book in this fixture. Writer/Terminal after setup-guard release stays a later slice.

## Run

Framework slot claimed `2026-11-29T22:29:14Z`. Scratch tree `/tmp/relay-mixed` only. The laptop checkout was not checked out or edited. One job, offline, `CARGO_TARGET_DIR=/tmp/moq-hook-target`, `CARGO_BUILD_JOBS=1`, rustc 1.98.1 from `/tmp/rust-1.98.1-root/bin`, `RUSTUP_TOOLCHAIN` unset.

First dial through the public N0 relay left owner B at not-connected after 8s. That did not prove a cap refusal: owner A's earlier 3s deny had the same shape. The fixture then binds both Iroh endpoints on `127.0.0.1` with `RelayMode::Disabled` and a `MemoryLookup` of the relay's `EndpointAddr`. The sockets are still real Iroh connections.

`CARGO_STATUS=0`. `one_admission_blocks_the_same_owner_across_webtransport_and_iroh` 1 passed, 0 failed, 3.30s. Binary `/tmp/moq-hook-target/debug/deps/mixed_admission-88e6045f58aa5082`. Compile of that retry 3.79s. Earlier attempts on the same slot: vendor path `CARGO_STATUS=101` before the tree was laid out, then the N0 dial failure, then `Endpoint::empty` missing a rustls provider (`CARGO_STATUS=101`, 0.01s). No token text in the log.

The passing order: owner A WebTransport takes the only session; same-owner Iroh stays not connected and the row stays 1; owner B Iroh connects; closing WebTransport returns owner A to 0 while B stays 1; owner A Iroh connects; same-owner WebTransport is refused and the row stays 1; closing that Iroh returns owner A to 0; owner A WebTransport connects again.

Not a full gate. Production `main` still uses `spawn_web_decider` and `with_limits`. Writer/Terminal after this release is not in this row. Slot released after the note.
