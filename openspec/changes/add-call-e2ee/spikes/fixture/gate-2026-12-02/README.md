# Compiler gates on the Framework — 2026-12-02 (mjolnir-rurh.9.9, parent slot grant)

Bounded compiler gates only. No harness or native-media binary was built and
nothing ran in a browser.

**Slot.** Claimed at 11:44:07Z after a live check (no cargo or rustc
running; the CI lane released at 11:36Z). Released at 11:48:15Z, with no
processes of this lane left.

**Source.** A `git archive` of accepted `90f046d0` covering
`native/mjolnir_relay`, `native/vendor`, the harness root, and spikes
`rust`, `complete` and `fixture`. All 238 files match `manifest.sha256`
(sha256 `ff99f43c5445cc36548c45de96f81ce108e9b5655124744652f3460354465ed6`) on
the Framework.

**Carry.** `native/mjolnir_relay/moq-carry.sh`, unchanged, run with `MOQ_GIT`
set to the local moq checkout. Output: `GRAPH_MATCH names=19 iroh=1.5.0
iroh-live=747b1bd`, accepted tree `414417c3`, `MOQ_CARRY_TREE=205fc771…`,
consumed-file verification passed (`carry.log`).

**Toolchain.** `/tmp/rust-1.98.1-root`: rustc 1.98.1 (`48a229ce`, binary
sha256 `859254978c0a…`), cargo 1.98.1. These are the same toolchain and
shared target as the prior 205fc771 run, with
`CARGO_TARGET_DIR=/tmp/moq-hook-target` preserved and not cleaned. One cargo
process at a time. Each check had a declared 1200 s wall-time limit.

**Metadata.** `inspect-closure.py`, `--locked --offline`:
- **harness:** PASS. 631 selected, lock `93754fa0…`.
- **spike (`native-media`):** PASS. 771 selected, lock `5670baa5…`. The
  Framework cache needed a bounded `cargo fetch --locked` of exactly 13 crates
  (12 macOS-only `objc2-*` 0.3.2 plus `yuv 0.8.21`), with the lock unchanged
  (`spike-fetch.log`).
- **Both:** every shared MoQ crate once from carry `205fc771`, `moq-webrtc`
  vendored, no git-source moq, iroh-live `747b1bd`, carry API 6/6.

**Gate:** `cargo check --locked --offline -p mjolnir-relay --lib`.

| Graph | Result |
|---|---|
| harness | **PASS**: exit 0 at 11:45:55Z (started 11:45:22Z), 33.1 s; warnings only (5 in mjolnir-relay; moq-net 18, moq-relay 8, moq-webrtc 1) |
| spike, attempt 1 | **cargo panic**, exit 101 at 11:46:32Z: `did not find features for (mjolnir-relay, NormalOrDev)`. The spike package reached mjolnir-relay only through `[dev-dependencies]`, which `-p X --lib` does not activate. Preserved in `check-spike.attempt1-cargo-panic.log`. |
| spike, after repair | **PASS**: exit 0 at 11:47:37Z, 33.1 s, same warnings |

**Fixture repair** (fixture only): the spike `Cargo.toml` declares
`mjolnir-relay` as a normal dependency, same path, moved out of
`[dev-dependencies]`. The lock is byte-identical (`5670baa5…` before and
after) and the metadata gate re-passed. No product pin, feature or contract
changed.

The spike check selects `mjolnir-relay` alone. The root crate's
`native-media` feature does not apply to that package, so it is exercised by
the metadata gate rather than by this check.
