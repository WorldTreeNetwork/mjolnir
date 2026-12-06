# r6 passthrough diagnostic on the real relay (2026-12-06)

Rust lane only. No product change. No `just ci --all`. Parent clock 0009 stays frozen at the 7e9a11e9 acceptance. Preserved r6 binary stayed `a70d2bc8d912d83d86446a685a53dbca4037ca14518302f99e426157046293c5`. The r6 tree's `publish.rs` was restored to `23a85a573cbc6ec91147fe6e0519c4a54a8ef9ad78ed8bdc59a08e52b7b601da` after the runs. The instrumented copy's SHA-256 is `c566dddd16a2dd2ea744a9aecea21cc6661d26f3c2b0391c9ee974a0481bfcc9`.

## What 0011 changes in the passthrough test

Only the failure record. `tokio::spawn(fixture.relay.run())` is kept in `relay_task` so a failure can print `is_finished()`. Four `kio::clock::wall()` reads are taken. On failure the message adds input length, lead length, second length, `RECORDING_MAX_AGE`, those wall times, and each returned group's start, frame presence, frame count, payload byte sum, and hash. `WAIT` stays 10 seconds. The live range stays `RECORDING_MAX_AGE` on both min and max. `_publisher`, `_subscriber`, and `_decoder` stay held. The assert conditions are unchanged: output longer than `KYRION`, `input.ends_with(output)`, a jump over 10 seconds, increasing starts, and one empty marker immediately before the jump. No new barrier. The `moq-net` half of patch 0011 was not applied to this tree.

## Inventory

`just rs test` alone is `cargo nextest run --locked --tests` on default members. That is the earlier 13014 tests across 66 binaries. `sh/dispatch.sh` `test rs` with `--all` is `just rs test-changed --all`, which is `sh/rs/select.sh test --all`. That adds `--workspace`, excludes the eight `*-fuzz` crates, and passes one `--features` argument:

`moq-video/capture moq-video/openh264 moq-audio/capture moq-audio/playback moq-cli/play moq-cli/openh264 moq-relay/test-support moq-boy/openh264 moq-uring/_probe`

`cargo nextest list` with those flags wrote 14147 lines to `/tmp/moq-nix-store/ci-r6-0011-nextest-list.txt`. The run then printed `Starting 14147 tests across 82 binaries (171 tests skipped)`, the same shape as r5 and r6.

## Runs

Same image, seccomp, 2 CPU, 8G. `NEXTEST_PROFILE=ci`. `CI_STRICT=1`. `CHECK_JOBS` unset. Nextest threads were not set. Logs append in `/tmp/moq-nix-store/ci-r6-0011-diag.log` and `ci-r6-0011-full.log`.

Targeted build in `/nix/probe-target`, `BUILD_EXIT 0` at the end of a 1200s budget. Binaries:

- `dda2aa8e06de7ee958f1e2d6a6dc0ffbee93046522426745c1b4c6aa2e3cce4b` `moq-433b3f7e0469d53c`
- `b201c659abd861a9bd513e68cdd90902cd6b9c50b00fbcf410f24506ff378147` `moq-9f9fef8658decc6a`
- `f638fee26745b3802ef7192c6f34cdb5415bd679df8b56d08270512d91dd8fe0` `moq-89932dd6c889f203`

One test, profile `ci`, run `4aa914ff-10b1-4bea-9908-122e5771b0c8`: `PASS [0.502s] moq-cli::bin/moq publish::tests::ts_passthrough_crosses_a_relay_through_a_flagged_jump`. `Starting 1 test across 82 binaries (14317 tests skipped)`. A pass does not explain the r6 failure. The fixture is `moq_relay::test_relay()`.

Full `test rs` on the warm r6 target `/nix/allshare-full-r2-src/target`. Run `3fa83065-a343-44b6-ad96-ec012bf104c8`. `START 2026-12-06T04:36:55Z`, `END 2026-12-06T04:41:53Z exit=0`. Summary `[287.392s] 14147 tests run: 14147 passed, 171 skipped`. The passthrough test passed at index 1855 in 1.110s. No assert failed, so the diagnostic string was not printed. No second run.

## Boundary now observed

The publisher, `moq-relay`, and subscriber QUIC path in this test, both alone and inside the original 14147-test lane. It did not reproduce the r6 `both copies crossed` failure. The in-process proxy hop from the previous note is a different fixture and was not this run.
