# Strict full CI r6, CHECK_JOBS=1

Container `a917ab867cb6`, name `moq-allshare-full-r6`. Staged `2026-12-06T02:43:52Z`. Receipt `released 2026-12-06T03:00:09Z allshare-full-r6 status 100`. Slot is free. Log `/tmp/moq-nix-store/ci-allshare-full-r6.log` SHA-256 `8ed307fe8ad4dd8768c777aa08138a1050cb60c32b5850d899c5e654997e019a`, size 369113. r5 log remains `174d869befe1d06301cdcb00e0dba9a1d8a0963d850581e201192c71259e5510`. Not published. No second full CI. The 7200s guard was not reached (whole run 960s).

Same tree as r5. Base `7bdae500f1eb97c392d0e56d9cc895c59fc0b6c5`, commit tree `7e3712eca9000316576381f2141dfbd217f8007e`, index `c4e417db436028e73db2cdde57d797aa1ef54d95`. Flake `780886d87d9a307e4d12624c2bccd0b5161bb456e4df99f18cba55adf18b154f`. Lock `e70a738891cf3e5c3ddd4a44cee5abba8552ec14391aab8dc5dd826b14e012a9`. Patches `0003` `b8d628b9…`, `0005` `c251e2bf…`, `0006` `84846d34…`, `0007` `12b782e1…`, `0008` `fde7f78e…`. Parent post-images matched, including `server.rs` `d3a2ec4a…`. Seccomp `4b871d98…`. `cpu.max` unchanged (`--cpus=2`). Memory 8G. `ALLOW_HOST_TOOLCHAIN` unset.

`sh/dispatch.sh:555` is `limit=${CHECK_JOBS:-3}`. `just ci` does not assign `CHECK_JOBS`. The devshell exported `CHECK_JOBS=1` (`EFFECTIVE_CHECK_JOBS 1`, `CI_STRICT_OUTER 1`) and `just ci --all` ran as `CI_STRICT=1 NEXTEST_PROFILE=ci sh/dispatch.sh ci --all`. Nextest flags were not changed. Format and type preflight was not repeated: those bytes are the r5 tree, whose log records `NIXFMT_CHECK 0`, `CARGO_FMT_CHECK 0`, `BIOME_CHECK 0`, `CHECK_JS 0`. `just ci` still ran the checks. Whole-run wall 960s against module walls that sum to about that figure, which is one lane at a time.

`check go` printed `go check: ok` (66s). Nextest run `0490b443-e33e-466e-92e6-adb0cb4442f3`, profile `ci`, started 14147 tests across 82 binaries. Fail-fast summary `[36.952s] 1800/14147 tests run: 1799 passed, 1 failed, 171 skipped`. Cancel line: `3 tests still running`. Not a finished inventory.

Two modules failed. No automatic rerun.

- `test rs` (73s): `publish::tests::ts_passthrough_crosses_a_relay_through_a_flagged_jump` panicked at `rs/moq-cli/src/publish.rs:2094:13` after 0.629s, `moq-lite-06: both copies crossed`. Same assert as r5. Lane serialization did not remove it.
- `test js` (5s): `@moq/clock` `src/guard.test.ts:54` expected `"races sleep to prove nothing happened": "fail"` and received `"pass"`. The failing test is `the preload fails exactly the tests whose own timer fires on the host clock` (119.66ms). `"waits 50ms on the real clock": "fail"` matched.

This run is the requested accounting experiment. It does not establish that lane contention caused the r5 Rust failure: the assert failed again with `CHECK_JOBS=1`.
