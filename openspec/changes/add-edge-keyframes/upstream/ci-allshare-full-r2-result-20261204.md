# Strict full CI r2 result

Container `010add9ca1243fddf7d12ec2d54dc02cd84732c80f013986e8b95aadb08187c4` (`moq-allshare-full-r2`). `FULL_START 2026-12-04T00:18:31Z`. Waiter PID `2420703`. UTC deadline `1796350710` (`2026-12-04T02:18:30Z`) and `CLOCK_BOOTTIME` deadline `154064`.

`FULL_CONTAINER_STATUS 1` written `2026-12-04T02:18:42Z`. Slot released: `released 2026-12-04T02:18:42Z allshare-full-r2 status 1`. Held marker absent. The status clock is the deadline, not the recipe clock: `docker inspect` stays true after exit, so the waiter slept until the deadline and then `docker wait` returned the already-finished exit code 1. The log's own line is `whole run` 3058s. Exit 1 is the recipe, not a kill (a kill is 137).

Log SHA-256 `b6c3bc081d0a970ddfa0725f5dd4ff6bd5540cfd52964606f04439c9c36b26d4`. The interrupted r1 log is unchanged: `f91fba64bc6ffb25a896d17f116c7d97c3ec63cdefc22741aa77ca58662fe156`, status still `FULL_CONTAINER_STATUS 137` at `2026-12-04T00:13:48Z`.

`systemd-inhibit --what=sleep --mode=block` returned `INHIBIT_UNAVAILABLE`: access denied, interactive authentication required. Not escalated. The UTC and boot-time checks were still installed.

Tree: HEAD `7bdae500f1eb97c392d0e56d9cc895c59fc0b6c5`, commit tree `7e3712eca9000316576381f2141dfbd217f8007e`, index tree `f6d98d415543c8bfd2a1669a61dbd4c4c3596434`. Nix 2.31.2, rustc 1.98.1, bun 1.4.4. `CI_STRICT=1`. No waiver.

## Failed checks

`just ci` exited 1. Four checks failed:

- `test js` in 69s. `js/common/worklet.test.ts`: `(fail) the dev server serves hosted worklets where builds emit them`. `error: connect ECONNREFUSED 127.0.0.1:40889`.
- `test rs` in 697s. `moq-mux container::mkv::import_test::laced_opus_frames` panicked at `rs/moq-mux/src/container/mkv/import_test.rs:1186` with `one frame per packet`. 4451 passed, 1 failed, then fail-fast cancelled the rest.
- `check flake` in 69s. `github-runner> unshare: unshare failed: Operation not permitted`, then `Cannot build '/nix/store/gbcawvgg3plnmnqsbwnkjhvwa28bagr8-github-runner.drv'`.
- `check nix` in 5s. `flake.nix: not formatted`.

No second full run. U1 and U2 stay open. Bead `mjolnir-rurh.12.1.1` stays open.
