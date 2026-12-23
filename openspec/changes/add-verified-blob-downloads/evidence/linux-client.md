# Linux qualification, 2026-12-23

Using Rust 1.95 on aarch64-unknown-linux-gnu, isolated container with
network disabled, four CPUs and 7 GiB memory. The tests used locked
dependencies with local Cargo caches, debug symbols disabled and no
production secrets. No B2 requests were issued.

| Component | Result |
|---|---|
| Transfer core | 15 tests passed |
| Sparse sink | 30 tests and the doc example passed. Real full-volume test excluded |
| HTTP source | 7 tests passed |
| CLI | 5 subprocess tests passed |
| Door | 87 default test results passed, including three B2 functions which return early without opt-in |
| Gateway | CLI full and range downloads passed over loopback. See gateway-rss.md for stalled sockets |
| Managed isolation | 11 tests passed, including unprivileged runs under the service umask. The fixture now sets private metadata modes explicitly for permissive test umasks |
| Ledger | 17 tests passed including startup refusal on missing or empty accounting state |
| Publication records | 39 tests and doc example passed in a separate 3 CPU, 4 GiB offline Linux container |

Reproduce each standalone suite with `cargo test --locked --offline
--target aarch64-unknown-linux-gnu` from its crate directory. Use the
gateway command in the CLI README for the additional socket test. The
publication wire vectors were also checked on macOS via
`uv run --offline interop/vectors.py`. All signing seeds are test values.

These runs do not cover live B2, production TLS, the deployed service
manager, or authorization by an actual IdentiKey issuer.

## Additional qualification on 2026-12-23

A second offline ARM64 Linux container with four CPUs, 5 GiB memory and
an isolated 24 MiB tmpfs mounted at `/small` ran the following suites.
Run each command from its respective crate under `native/`. The full-disk
test writes until the volume is full. Supply only an empty, disposable,
size-limited mount separate from the normal temporary directory.

```sh
export CARGO_BUILD_TARGET=aarch64-unknown-linux-gnu
# mjolnir_blob_replica
MJ_REPLICA_SMALL_FS=/small cargo test --offline --locked -- --include-ignored
# mjolnir_blob_ledger
cargo test --offline --locked
# mjolnir_blob_reclaim
cargo test --offline --locked
# mjolnir_blob_private
cargo test --offline --locked --features qualification --test regrant
```

All 31 replica tests passed, including ENOSPC after admission and process
death during repair and deletion. The schema 2 ledger passed 24 tests,
the reporting-only planner passed 13, and the signed regrant integration
test passed across a SQLite reopen and parent revocation. These tests use
temporary keys and local storage. Filesystem isolation does not establish
physical failure independence.

For a separate macOS measurement, from `native/mjolnir_blob_replica`:

```sh
cargo build --locked --offline --release --example measure
work=$(mktemp -d)
/usr/bin/time -l target/release/examples/measure "$work/run" 67108864 1048576
```

The two simulated copies of a 64 MiB object consumed 134,782,976 proof
body bytes. A one-byte mutation required 1,052,992 bytes to repair with
1 MiB windows. The process peaked at 9,256,960 resident bytes. This is one
local sample, including the source. The example leaves the files in `$work`.
