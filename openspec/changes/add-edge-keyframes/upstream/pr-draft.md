# PR draft (not opened)

Base: `d49d055e53bebfd6a374ea6696f5e015d287c405` (tree `cb40f4dcfb637a59b6ac724769f4425d29949e82`). Runtime patch `0001-feat-webrtc-ingest-keyframe-policy-on-current-moq-ne.patch`, SHA-256 `8475ccfab38f9e728e33c8e7ab19f24a23d8146ac8bba829204abb4416ee0fc3`, review commit `8365537e9a97ba6e7ed92d24d047e83980cc242c` (tree `2033974d06b1e6f91beb650c1b6fe8284ea31e93`, linear `63466e51011caf7ec66b133be700e072b4579454`). Generation patch `0002-regen-cargo-nix.patch`, SHA-256 `1241e66c3eed3f4b8ff14e2d3ac7c512c725471a65ae76799aeabbc217905268`, scratch `7bdae500f1eb97c392d0e56d9cc895c59fc0b6c5` (tree `7e3712eca9000316576381f2141dfbd217f8007e`). That second patch is one `nix/Cargo.nix` line, `features = [ "async" ]` on `moq-net`. It applies on `63466e51` and reverses to tree `2033974d`. Runtime sources are unchanged by it. The startup fixture is Mjolnir `c7dfa7e5` and is not in either export commit. Prior exports `99adf8e`, `7da85d0`, and `e80370a9` are evidence only. Do not push. Only Duke or his named submitter opens this. Series detail is `handoff.md`.

## Problem

WHIP ingest asks for a keyframe on startup and on a rendition step, then stays quiet. A subscriber that joins on a long delta group, or a loss that is not a step, waits for the publisher's own keyframe interval.

## Approach

Optional ingest policy, default off. When enabled, video tracks are opened with `Refresh { ratio: Some(policy.ratio), interval: Some(policy.floor) }`. A level-ready `Demand::refresh` notifies the session once and waits until the answering group is written. That wait is armed before the answered set is read. Dropping the session cancels that task. Startup, step, period (default 2 s), and loss (`MediaData.contiguous == false` on a non-keyframe) stay on a local gate with a 1 s floor. Queued joins are noted before a simultaneous period, then one flush. A disabled policy uses `Bridge::new` and the existing startup and step PLIs. Egress `Event::KeyframeRequest` stays log-and-drop. There is no viewer cause, no `Response::keyframes`, and no WHEP requester.

An enabled zero floor or zero period is `InvalidKeyframes` (HTTP 400).

## Impact

Licence of the patched crate stays `MIT OR Apache-2.0`. Copyright (c) 2023 Luke Curley and the moq authors.

### Cost

Included from `cost.md`. Measured on the pin-shaped vendor build (Framework, Chromium 156, pin `4a6f52248`, ingest `1491c33c`), not on this upstream revision.

Method. One Chromium publisher (156.0.8078.79) sends a looping fake capture into the patched WHIP ingest, through the in-process relay, and a MoQ subscriber counts video payload bytes. The three runs differ only by `KEYFRAME_POLICY`: off (the pin), trial (floor 1 s, period 2 s, loss and join on), and saturated (`keyframes.saturate`, floor 1 s). The subscriber is not a viewer PLI source.

| run | groups | keyframe byte share | bitrate |
| --- | ---: | ---: | ---: |
| off | 1 | 0.006127 | 1536.652 kbps |
| trial (period 2 s) | 4 | 0.041080 | 1578.314 kbps |
| saturated (floor 1 s) | 8 | 0.109786 | 1638.140 kbps |

Against off, trial costs +41.662 kbps and +0.034953 share. Saturated costs +101.488 kbps and +0.103659 share.

PSNR and SSIM for one capture of each policy, after dropping duplicate source indexes, are in `harness/logs/quality-2026-11-28.md`. Unique-index coverage over 240 decoded source frames: off 228/240 (PSNR average 37.956573), trial 235/240 (38.249578), saturated 235/240 (38.201497). `f.live` did not corroborate bitrate. The three averages are not a ranking. The byte-share table above is an earlier run.

### CI

Prescribed `just ci --all` on the regenerated tree `7bdae500` / `7e3712ec` exited 1 (`ci-log.md`, `/tmp/moq-nix-store/ci-r4.log`, 3899 s). `check cargo_nix` passed. The worklet failure also fails on unpatched `d49d055e` with the same bun and the same lock. `laced_opus_frames` passed in isolation on both trees and failed only inside the full nextest run. The flake `modules.cer` failure is the same dry-run derivation on both trees (`qy7jbf61…-linux-6.18.64-modules`); that dry-run is not a completed base build. U1 stays open because the command is not a pass. The earlier lib-test counts remain in `ci-log.md`. This package is not full-CI ready. Do not push.

## Alternatives

Keep the behaviour only in the Mjolnir vendor fork at the pin. That is what ships today. This draft is the port onto current `Refresh`, which the pin does not have.

## Follow-ups

- U1 is blocked on upstream baseline failures (worklet on `d49d055e`, and the shared nixpkgs modules derivation). A dedicated child owns that resolution. Do not rerun unchanged `just ci` for this package.
- Quality numbers are one capture each and are not a ranking. Bitrate is the earlier raw-frame table, not this capture. `.12.3` stays open. The draft is not an upstream publication.
- Viewer-driven refresh is a separate change. It is not part of this patch and not part of the vendor drop.
