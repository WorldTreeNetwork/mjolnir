# Locked blob dependency review

Reviewed December 23, 2026 (America/Chicago), at Mjolnir `2f4e4737` with local
work in progress. **Keep private routes disabled pending profile and transport
adoption.** The private lockfile now resolves `h2` 0.4.16 in place of 0.4.13.
The separate 0.3.27 instance remains affected. The auth graph has no compatible
lockfile-only fix for its vulnerability findings.

## Evidence and scope

Used cargo-deny 0.20.2, `native/deny.toml` (all unmaintained advisories and yanks
enabled), and [RustSec snapshot 16b8ab8e](https://github.com/RustSec/advisory-db/tree/16b8ab8efae40c926b5a94e9412c0475ac6dbd00),
verified against the upstream HEAD during the run. Checked all 18
`native/mjolnir_blob_*/Cargo.lock` graphs, blob conformance, and the door graph
resolved from the shared native lockfile. The scan includes workspace dev
dependencies and all features with no platform filter. A match establishes
dependency presence under that scope. Runtime applicability depends on the
selected build, entry point and input. The runbook's deployed binary and build
flags were outside this local review.

```sh
export CARGO_TARGET_DIR="$PWD/native/target/blob-checks"
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0
for lock in native/mjolnir_blob_*/Cargo.lock native/blob_conformance/Cargo.lock; do
  cargo deny --locked --all-features --manifest-path "${lock%/*}/Cargo.toml" \
    --config native/deny.toml check advisories
done
cargo deny --locked --all-features --manifest-path native/mjolnir_blob_door/Cargo.toml \
  --config native/deny.toml check advisories
```

## Auth and private graph decisions

| Locked dependency and evidence | Action |
| --- | --- |
| `fips204 0.4.6` is required by `identikey-auth =0.1.0`, which declares nonoptional `fips204 = "0.4"`. The [crates.io index](https://index.crates.io/id/en/identikey-auth) listed only non-yanked `identikey-auth 0.1.0`. RustSec covers verification and private-key operations in [0682](https://rustsec.org/advisories/RUSTSEC-2026-0682) and [0707](https://rustsec.org/advisories/RUSTSEC-2026-0707). | Require an upstream IdentiKey release using `fips204 >=0.5.2` or a maintained replacement. Coordinate the exact auth and capability pins. Preserve the current [whole-response PQ rejection](../../../native/mjolnir_blob_auth/src/challenge.rs) before upstream verification and keep affected PQ signing/key operations out of qualification workflows. The guard applies to this holder proof path. Review other callers independently. |
| `crypto-bigint 0.5.5` enters via `elliptic-curve 0.13.8` (requires `0.5`), under the P-256 stack used by both IdentiKey auth and Biscuit. [0387](https://rustsec.org/advisories/RUSTSEC-2026-0387) recommends non-yanked `0.7.9+`. | Coordinate patched upstream P-256 stacks for both parents. Preserve the Ed25519 issuer and holder restrictions in [verifier.rs](../../../native/mjolnir_blob_auth/src/verifier.rs). Scope any residual findings to actual operations before adoption. |
| `curve25519-dalek 4.1.3` enters via `ed25519-dalek 2.2.0` (requires `4`), under both pinned auth and Biscuit. [0620](https://rustsec.org/advisories/RUSTSEC-2026-0620) lists stable Rust as a workaround for this version and `5.1.0+` as fixed. | Verify stable Rust in release build provenance or use the advisory's serial-backend workaround for affected builds. Coordinate upstream releases that select the fixed Dalek line. |
| `h2 0.4.13` and `0.3.27` enter via the AWS HTTP client, with the legacy branch also used by Hyper 0.14. Reverse normal/build dependency inspection confirmed the 0.4 branch is in the private graph beyond test dependencies. The private Axum route enables HTTP/1. [0258](https://rustsec.org/advisories/RUSTSEC-2026-0258) is fixed in `0.4.16`. | Updated only the private graph's 0.4 package and its lock references. The AWS client separately requires `h2 0.3`; plan a migration off that transport and verify which outbound connector is active. |
| `aws-smithy-json 0.61.9` is pulled by AWS config, S3 and STS. AWS config 1.8.12 requires `0.61.8`; [0661](https://rustsec.org/advisories/RUSTSEC-2026-0661) is fixed in `0.62.7+`. | Update the AWS SDK family together and validate S3/STS compatibility. The advisory describes a generated server path. Here the dependency enters through AWS clients. Review deserialization of responses from configured endpoints when qualifying the transport. |
| `rustls 0.21.12` and `rustls-webpki 0.101.7` enter via the legacy Hyper/Rustls connector in the AWS stack. [0346](https://rustsec.org/advisories/RUSTSEC-2026-0346), [0349](https://rustsec.org/advisories/RUSTSEC-2026-0349), [0098](https://rustsec.org/advisories/RUSTSEC-2026-0098), [0099](https://rustsec.org/advisories/RUSTSEC-2026-0099), [0104](https://rustsec.org/advisories/RUSTSEC-2026-0104), [0382](https://rustsec.org/advisories/RUSTSEC-2026-0382). | Migrate off the legacy connector and verify the resulting graph uses patched versions, including Rustls `0.23.46+` and WebPKI `0.103.16+` on the 0.103 line. Keep TLS session debug data out of logs. |
| `libsqlite3-sys 0.35.0` is required by `rusqlite 0.37` in the ledger and bundled in the private graph. [0459](https://rustsec.org/advisories/RUSTSEC-2026-0459) applies when opening a database and sibling WAL writable by a less trusted party. | Keep database and WAL paths and restore inputs under trusted ownership. Coordinate a manifest update to `rusqlite 0.41` / `libsqlite3-sys 0.39+` and run ledger and restore tests. |
| Maintenance advisories for `chrono 0.4.46` and `paste 1.0.15` via dCBOR, `proc-macro-error2 2.0.1` via Biscuit macros, and `pin-utils 0.1.0` in the private graph. [0543](https://rustsec.org/advisories/RUSTSEC-2026-0543), [0436](https://rustsec.org/advisories/RUSTSEC-2024-0436), [0173](https://rustsec.org/advisories/RUSTSEC-2026-0173), [0441](https://rustsec.org/advisories/RUSTSEC-2026-0441). | Track parent migrations to maintained dependencies. These are maintenance findings with no fixed version in the affected package. |

## Other runbook graphs

The remaining lockfiles need separate updates. Graph names below omit
`mjolnir_blob_`. Counts are advisory and yank diagnostics, with duplicate locked
versions counted separately.

| Graphs | Findings and next action |
| --- | --- |
| managed (19), public_read (16), share (11), door (16 including two yanks) | Prioritize the AWS transport migration above. Qualify a narrow `h2` 0.4.16 update in each graph where the affected 0.4 branch is present. Managed also needs the SQLite and auth follow-ups and a `rustix >=1.1.6` update ([0486](https://rustsec.org/advisories/RUSTSEC-2026-0486)). Door's shared lock additionally flags Bytes [0007](https://rustsec.org/advisories/RUSTSEC-2026-0007), `time >=0.3.47` for [0009](https://rustsec.org/advisories/RUSTSEC-2026-0009), Tokio `1.51.6` on the 1.51 line or `1.53.3+` for [0386](https://rustsec.org/advisories/RUSTSEC-2026-0386), URL `2.5.9+` for [0592](https://rustsec.org/advisories/RUSTSEC-2026-0592), and yanked `pin-project-lite 0.2.16` and `spin 0.10.0`. Review these in the shared workspace. |
| cli (12), mesh (7), sink (1) | Review the `h2` patch in CLI and mesh and the `rustix` patch in CLI and sink. Address inherited auth/Dalek findings and maintenance advisories through their parent crates. |
| catalog (7), reclaim (7), ledger (1), replica (1) | Plan the SQLite upgrade above. Catalog and reclaim also inherit the IdentiKey auth findings. |
| erasure (9), publication (6), publish (6), resolver (6) | Address inherited IdentiKey auth findings. Erasure additionally needs `serde_json >=1.0.157` for [0649](https://rustsec.org/advisories/RUSTSEC-2026-0649), [0650](https://rustsec.org/advisories/RUSTSEC-2026-0650) and [0659](https://rustsec.org/advisories/RUSTSEC-2026-0659). |
| http, transfer, blob_conformance | No advisory diagnostics in this snapshot and scan configuration. |

## Verification and release gate

`cargo update -p h2@0.4.13 --precise 0.4.16` resolved against existing
constraints. The final diff retains the original unrelated Windows resolution
edges. `h2 0.4.16` declares Rust 1.63, below the private crate's Rust 1.89 floor.
The locked all-features rescan accepted the final resolution, with private
findings reduced from 18 to 17. Auth had seven findings (four vulnerabilities
and three maintenance advisories).

`cargo test --locked --all-features --manifest-path native/mjolnir_blob_private/Cargo.toml`
passed 20 tests with Rust 1.96.0 using the environment above and the current
worktree, which had concurrent local source changes. Before adoption, repeat
the graph checks and qualification on the intended clean release revision and
confirm the actual transport and compiler configuration.

## Follow-up after the initial scan

The host workspace, CLI, managed, public read, share and mesh locks also
moved h2 0.4.13 to 0.4.16. The workspace, CLI, managed and sink moved
rustix to 1.1.7. The counts above describe the initial scan. The locked,
offline all-feature rescan passed licenses on every affected graph and
advisories for the sink. Remaining diagnoses include the separate h2 0.3
branch and the upstream constraints above. No advisories were suppressed.
Keep public promotion gated on review of the remaining runtime exposure.
