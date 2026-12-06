# Strict full CI r3

Container `7a002a7c8252`, name `moq-allshare-full-r3`. Started `2026-12-06T00:18:18Z`. Receipt `released 2026-12-06T00:39:36Z allshare-full-r3 status 1`. Slot is free. `docker wait` returned 1. Log `/tmp/moq-nix-store/ci-allshare-full-r3.log` SHA-256 `b9456bc2d0b95eb7792a5b87c6a5c24c1a323165cf16601d4266358dcafd54f4`. Not published.

Fresh tree, not the stale r2 flake. Base `7bdae500f1eb97c392d0e56d9cc895c59fc0b6c5`, commit tree `7e3712eca9000316576381f2141dfbd217f8007e`, index tree `5e06380effb3182959417edc1b65c032d0ae11e8`. Flake SHA-256 `780886d87d9a307e4d12624c2bccd0b5161bb456e4df99f18cba55adf18b154f`. Lock `e70a738891cf3e5c3ddd4a44cee5abba8552ec14391aab8dc5dd826b14e012a9`. Patches `0003` `b8d628b9…`, `0005` `c251e2bf…`, `0006` `84846d34…`. Host pin count 1. `nixfmt` 1.5.0 `--check` exited 0 before `just ci`. Seccomp `4b871d98dae1297d008141b2fd07e777e29122bd9e3fc022be587dbf5e89df93`. `CARGO_TARGET_DIR` was the existing r2 target directory. The r2 source tree was not copied. `CI_STRICT` comes from the `just ci` recipe. `ALLOW_HOST_TOOLCHAIN` was unset.

`just ci --all` exited 1 after 1258s wall. Two checks failed. The others in the module table, including `check flake` (235s), are not marked failed.

`test js` failed in 44s. `@moq/json` `(fail) a live stream passes several tails and refuses a truncated replay (compress=true)` timed out after 5000ms. 200 passed, 1 failed. `sh/js/workspace.py` exited 1. The worklet tests in that run passed, including `the dev server serves hosted worklets where builds emit them`.

`test rs` failed in 696s. Nextest profile `ci`, run `59ddbb86-82f0-449d-ae83-182729955bf3`. Summary `[690.703s] 12448/14143 tests run: 12447 passed, 1 failed, 171 skipped`. Fail-fast left 1695 tests unrun. The failure is `moq-srt server::tests::wire_covers_the_payload_a_connection_carried` at `rs/moq-srt/src/server.rs:896`, `left: 74` `right: 64`, 0.275s. `laced_opus_frames` is not the failing test in this run.

No second full CI was started.
