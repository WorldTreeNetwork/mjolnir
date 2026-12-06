> Current local handoff (2026-12-06 UTC): U1 accepted by `f63d333d`; U2 draft
> reconciled in [pr-draft.md](pr-draft.md). The tested assembled r8 tree is
> `ca18549c80582889badf07088c727ff33d353f30`; see the independent review and
> reconstruction receipt for all supporting patches. The original export notes
> below remain history and must not be read as testing 0001/0002 alone to r8.
> Publication still belongs to Duke or his named submitter.

# Package handoff (2026-11-29)

Local export only. Not pushed. Not a PR. Framework has no job from this lane.

## Series

Base `d49d055e53bebfd6a374ea6696f5e015d287c405`, tree `cb40f4dcfb637a59b6ac724769f4425d29949e82`.

Runtime patch `0001-feat-webrtc-ingest-keyframe-policy-on-current-moq-ne.patch`. Review commit `8365537e9a97ba6e7ed92d24d047e83980cc242c`. Tree `2033974d06b1e6f91beb650c1b6fe8284ea31e93`. Linear scratch `63466e51011caf7ec66b133be700e072b4579454`. Patch SHA-256 `8475ccfab38f9e728e33c8e7ab19f24a23d8146ac8bba829204abb4416ee0fc3`. Accepted runtime. The startup fixture `a_delta_before_the_first_keyframe_requests_startup_then_the_keyframe_cancels_it` is Mjolnir `c7dfa7e5` and is not in this export.

Generation patch `0002-regen-cargo-nix.patch`. Scratch commit `7bdae500f1eb97c392d0e56d9cc895c59fc0b6c5`. Tree `7e3712eca9000316576381f2141dfbd217f8007e`. Parent `63466e51`. Patch SHA-256 `1241e66c3eed3f4b8ff14e2d3ac7c512c725471a65ae76799aeabbc217905268`. Applied on `63466e51` and reversed; the tree returned to `2033974d`. The only line is `nix/Cargo.nix` `features = [ "async" ]` on `moq-net`. `check cargo_nix` passed on `7bdae500`.

Older exports `99adf8e`, `7da85d0`, and `e80370a9` stay evidence in `ci-log.md`.

## `just ci --all` exit 1

Tree under test `7e3712ec`. Log `/tmp/moq-nix-store/ci-r4.log`. 3899 s. Exit 1. U1 is not a pass. Stop further unchanged reruns.

- Worklet `js/common/worklet.test.ts` fails on the port and on base `d49d055e`. bun `1.4.4 (38afee6c8)`. Same lock `89dd8ff5177a200e2165f16ee45814c0d03e2bdfeb2648e65f8255b5d4f82061`. Install status 0. Vite inside each tree. Port `ECONNREFUSED 127.0.0.1:33723` (54.84 ms). Base `ECONNREFUSED 127.0.0.1:36963` (53.48 ms). Preexisting.
- `laced_opus_frames` passed alone on both trees (port 0.019 s, base 0.014 s, rustc `1.98.1`). The full-run panic was not reproduced in isolation and is not erased.
- Flake dry-run of `.#checks.x86_64-linux.github-runner-vm` is status 0 on both trees and names the same derivation `qy7jbf61jm4758zldy1297zn3lsvv7hf-linux-6.18.64-modules` and the same test drv `6xq9dkmy5mgh5gfzc0i2lw1y0d8d8gws`. `flake.lock` `e70a738891cf3e5c3ddd4a44cee5abba8552ec14391aab8dc5dd826b14e012a9` on both. This is not a completed build of that derivation on the base. The kernel was not patched.

## Quality, separate from bitrate

Unique-index rescore of the saved IVFs (`harness/logs/quality-2026-11-28.md`, commit `e74a98f5`). Denominator 240 decoded source frames. `ffmpeg_status=0`. Ambiguous 0. Duplicates dropped: off 3, trial 3, saturated 5. Unique coverage 228/240, 235/240, 235/240. PSNR averages 37.956573, 38.249578, 38.201497. One capture each. Not a ranking.

Bitrate is the earlier raw-frame run in `cost.md`: off 1536.652 kbps share 0.006127, trial 1578.314 share 0.041080, saturated 1638.140 share 0.109786. The PSNR capture's `f.live` has no `raw-frame` lines and does not replace that table.

## License and provenance checked

`NOTICE` names `native/vendor/moq-webrtc` as MIT OR Apache-2.0, copyright (c) 2023 Luke Curley and the moq authors, and points at `VENDOR.md`. That is the vendored pin, not this upstream export. The export patches stay under `upstream/` and were not pushed.

## Still outside this package

Parent's dedicated child for the upstream baseline (worklet and the shared modules derivation). H0 and H2 boxes stay unchecked; the proposed narrow readings are in `evidence-audit.md`. `.12.3` stays open. No deploy.
