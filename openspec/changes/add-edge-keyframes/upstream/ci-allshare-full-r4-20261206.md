# Strict full CI r4

Container `601b2c61d880`, name `moq-allshare-full-r4`. Started `2026-12-06T01:54:45Z`. Receipt `released 2026-12-06T02:04:47Z allshare-full-r4 status 1`. Slot is free. `docker wait` returned 1. Log `/tmp/moq-nix-store/ci-allshare-full-r4.log` SHA-256 `f27c93f1d3bb05474205e77ad1d5cb4094f002f14ff76e9400c81e6b6d8a1748`, size 140875. Not published. No second full CI.

Fresh tree, not the r2 or r3 source. Base `7bdae500f1eb97c392d0e56d9cc895c59fc0b6c5`, commit tree `7e3712eca9000316576381f2141dfbd217f8007e`, index tree `e8c2bdd41c96e2fa55c5b8d4a04fbf54c1010eee`. Flake SHA-256 `780886d87d9a307e4d12624c2bccd0b5161bb456e4df99f18cba55adf18b154f`. Lock `e70a738891cf3e5c3ddd4a44cee5abba8552ec14391aab8dc5dd826b14e012a9`. Patch order and SHA-256: `0003` `b8d628b9b7f3ad987b02e61f449ea83fcfbf0e9ab1ceeef3d0ce1571a93b3bde`, `0005` `c251e2bf59a0b445ec61c327d6c5ab287787beeee09145116cbadfaeba3f1e9c`, `0006` `84846d34b8d7f1e539da09a52aea5edf628482a09119c038f0802b6c5c871fbf`, `0007` `882cb8dfca17c93339847438bb8154540e192f20ffd83fce837fe5241dfa5bc6`, `0008` `2fcd716f3c47013bb75fdd56eace7326c7607ad1b6d270f49043244b7dd9a91c`. Host pin count 1. Post-images were hashed before the container started and checked again inside preflight. `nixfmt` 1.5.0 `--check` exited 0 (`NIXFMT_CHECK 0`) before `just ci --all`. Seccomp `4b871d98dae1297d008141b2fd07e777e29122bd9e3fc022be587dbf5e89df93`. `CARGO_TARGET_DIR` was the existing r2 target directory. `CI_STRICT` comes from the `just ci` recipe. `ALLOW_HOST_TOOLCHAIN` was unset. r1, r2, and r3 logs were left in place. The r3 log remains `b9456bc2d0b95eb7792a5b87c6a5c24c1a323165cf16601d4266358dcafd54f4`. controls7's 5002.58 ms and 18501.60 ms passes under `--timeout 20000` stay passes, not failures.

`just ci --all` exited 1. Whole run 577s. `check flake` passed in 44s. Nextest did not run, so this log has no new Rust test inventory and is not a count to set beside r3's `12448/14143`.

Three checks failed, all in the accepted test patches' formatting and types:

- `check rs` (40s): `cargo fmt --all --check` in `rs/moq-srt/src/server.rs`. It wants the two `srt_bytes` asserts wrapped, the `assert!(extra.is_none(), ...)` on one line, and the blank line before the payload doc comment removed.
- `check biome` (14s): import order in `js/json/src/stream/stream.test.ts`, `js/net/src/group.ts`, and `js/net/src/track.ts`, plus one extra blank line in `stream.test.ts` before the finished-log comment. 4 errors, no fixes applied.
- `check js` (16s): `@moq/json` `stream.test.ts` lines 377 and 390, `TS2532` Object is possibly undefined on the takeover `readFrame()` results.

No unchanged full retry was started. U1 stays open. 0007 and 0008 stay frozen pending an independent review of a format-only follow-up.
