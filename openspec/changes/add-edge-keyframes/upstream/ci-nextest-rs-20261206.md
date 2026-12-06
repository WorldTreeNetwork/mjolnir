# Nextest ci module and `just rs test`

Slot released `2026-12-06T00:12:29Z` status 0. Container `moq-ci-nextest` used the original seccomp profile (privileged false, CapAdd null, memory 8G). Log `/tmp/moq-nix-store/ci-nextest-entrypoint.log` SHA-256 `0f104c3cff1ceffe67532feb0703870de749423aaae0c2fc78f29d9f0800b4ed`. This is not `just ci` and not acceptance of the full-CI baseline.

`nixfmt` 1.5.0 still reports `flake.nix: not formatted` (`NIXFMT_CHECK 1`). Staged tree after the 0006 pin: `51b30581484e4bb393fe142c3830e36238930ce0` on HEAD `7bdae500f1eb97c392d0e56d9cc895c59fc0b6c5`. Full CI stays blocked on that format check.

The archive preflight rebuilt moq-mux. The full-CI binary `moq_mux-dd2303be898df43e` (`10880f6cd9d863578a30ffc8e96aa28cc9b2d0d6de9808da57d0a9823f30b93b`, 258153608 bytes) was not the one executed.

- Module archive binary: `moq_mux-b4714f0e908daa65`, SHA-256 `f9b762a5dfc1e95f43fc636df7972a0af273c9ba1065ad20755f002c4333dd4b`, 258168040 bytes.
- `just rs test` rebuild: `moq_mux-c7a72b1130d714da`, SHA-256 `7bb92f53505a2d59e8afee5ccbcd544556f248b82c10260f5069f9897377396c`, 258155216 bytes.
- Archive SHA-256 `39c196d3637661d7a88a958cbcc4deb0f65c4637ecec8489e91d50b6ace20a32`. Binaries metadata SHA-256 `4012d74ba4f7382a6541b95911f9e5c05b96ddf3ac3d0bb88275b14523a6ef92`.

Module, profile `ci`, run `28c12d0a-938e-4cff-af96-5bb47de21ee1`: 61 tests across 2 binaries, 61 passed, 2225 skipped, 0.335s. `laced_opus_frames` passed in 0.065s. Bound 180s. `MODULE_STATUS 0`.

`just rs test` with `NEXTEST_PROFILE=ci`, `KIO_DENY_HOST_TIMERS=1`, `CARGO_BUILD_WARNINGS=deny`, clippy-driver wrapper, run `ed8a1286-faba-4bbb-ab7b-d879dac06be0`: 13014 tests across 66 binaries, 13014 passed, 135 skipped, 276.815s. `laced_opus_frames` passed in 0.053s at index 3445. `TEST_RS_STATUS 0` at `2026-12-06T00:12:19Z`. Bound 1200s. No fail-fast panic.

The r2 full-CI failure was 14143 tests across 82 binaries, run `0b43b3d2-53f2-4cb4-81b1-a3be54c7bfad`, on binary `10880f6c…`. This pass does not replace that run. `just ci --all` was not started.
