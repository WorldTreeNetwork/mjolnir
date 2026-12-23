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
