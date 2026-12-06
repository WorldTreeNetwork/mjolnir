# Strict full CI r8

Container `290c92510b4e7bbbd94de6a07f605b33c5b6c3e3a845288eab53c129eabf7750`, name `moq-allshare-full-r8`. Staged `2026-12-06T05:20:37Z`. `FULL_CONTAINER_STATUS 0` at `2026-12-06T05:54:57Z`. Log `/tmp/moq-nix-store/ci-allshare-full-r8.log` SHA-256 `81b9217b4f003dbf2026827a67c0cb8a0e6d103100047995a768ef390819f30c`, size 3152166. Whole-run wall 1571s. The 7200s guard was not reached. Not published. No second full CI.

r7 did not run nextest. Its stop was `clippy::never_loop` on the diagnostic hold in `test_transport.rs`. That lint is in the test harness, not a product regression. `0013` (`201f5a4c…`, parent `57c25a8d`) replaces that `while` with one `if`. A held write still returns `Pending`. A released ready arm is empty and the write continues. Applied `--fuzz=0` after `0012`. Pre-0013 `test_transport.rs` was `0124c21b…`. After 0013 it is `4e1a54bdb24f1edd6a65eda635169ec3ba5671eef3552e8fbfa4198125183283`. `publisher.rs` stayed `8358d0d6…`. The ten `lite06_gated_` functions are the same tests as the earlier receipts. They were not re-run as a separate short job. They passed inside this nextest run.

Fresh base `7bdae500f1eb97c392d0e56d9cc895c59fc0b6c5`, commit tree `7e3712eca9000316576381f2141dfbd217f8007e`, index `ca18549c80582889badf07088c727ff33d353f30`. Flake `780886d87d9a307e4d12624c2bccd0b5161bb456e4df99f18cba55adf18b154f`. Lock `e70a738891cf3e5c3ddd4a44cee5abba8552ec14391aab8dc5dd826b14e012a9`. Parent post-images matched, including clock `guard.test.ts` `c9466ce1…` and `publish.rs` `c566dddd…`. `GATED_TESTS 10`. Seccomp `4b871d98dae1297d008141b2fd07e777e29122bd9e3fc022be587dbf5e89df93`. `--cpus=2`, memory 8G. Cache was the r2 target dir. Source was a fresh r8 stage. `ALLOW_HOST_TOOLCHAIN` unset. r6 log `8ed307fe…` and r6 binary `a70d2bc8…` were left in place. r7 log `acfbffe5…` was left in place.

Format gates before clippy: `NIXFMT_CHECK 0` (nixfmt 1.5.0), `CARGO_FMT_CHECK 0`, rustc `1.98.1 (48a229cea 2026-09-01)`, rustfmt `1.9.0-stable (48a229ceae)`, bun `1.4.4`, `BIOME_CHECK 0`, `CHECK_JS 0`. Clippy gates were the dispatch recipes, not a direct cargo invocation:

- `just rs lint-changed --all` printed `CARGO_BUILD_WARNINGS=deny RUSTC_WORKSPACE_WRAPPER='…/clippy-driver' bash sh/local.sh cargo check --locked --benches --examples`. `CHECK_RS 0`.
- `just rs cross-lint-changed --all`. `CHECK_RS_CROSS 0`.

Then `PREFLIGHT_GATE_OK` and `CI_STRICT=1 NEXTEST_PROFILE=ci sh/dispatch.sh ci`. `CHECK_JOBS` was 1 (`limit=${CHECK_JOBS:-3}`). The test recipe printed:

`KIO_DENY_HOST_TIMERS=1 CARGO_BUILD_WARNINGS=deny RUSTC_WORKSPACE_WRAPPER='…/clippy-driver' bash sh/rs/nextest.sh cargo nextest run --locked --tests`

Nextest run ID `d38eb750-6c92-4a65-93df-dd3e79d1ceb6`, profile `ci`. Threads were not set. `Starting 14157 tests across 82 binaries (171 tests skipped)`. Summary `[ 291.630s] 14157 tests run: 14157 passed, 171 skipped`. The extra 10 against the historical 14147 are the `lite06_gated_` tests. All ten passed. `ts_passthrough_crosses_a_relay_through_a_flagged_jump` passed in 1.088s (index 1843). The failure diagnostic did not print.

This is a prescribed `just ci --all` exit 0 on this tree. It does not by itself close U1. An independent review is still required. No upstream publication.
