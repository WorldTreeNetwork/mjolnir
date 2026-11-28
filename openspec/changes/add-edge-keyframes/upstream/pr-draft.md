# PR draft (not opened)

Base: `d49d055e53bebfd6a374ea6696f5e015d287c405`. Local commit `99adf8e9637792d7d875064aa86483970e7363bc`. Do not push. Only Duke or his named submitter opens this.

## Problem

WHIP ingest asks for a keyframe on startup and on a rendition step, then stays quiet. A subscriber that joins on a long delta group, or a loss that is not a step, waits for the publisher's own keyframe interval.

## Approach

Optional ingest policy, default off. When enabled, video tracks are opened with `Refresh { ratio: Some(policy.ratio), interval: Some(policy.floor) }`. `Demand::refresh().await` is the join cause. Startup, step, period (default 2 s), and loss (`MediaData.contiguous == false` on a non-keyframe) stay on a local gate with a 1 s floor. One send carries every cause that is due. A disabled policy uses `Bridge::new` and the existing startup and step PLIs. Egress `Event::KeyframeRequest` stays log-and-drop. There is no viewer cause, no `Response::keyframes`, and no WHEP requester.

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

Quality difference missing. PSNR and SSIM against the y4m were not measured (`.12.3`).

### CI

Prescribed `just ci` was not run (`ci-select` reports `rust=true` against `origin/main`). Local substitute: `moq-webrtc` lib tests 131 passed, 0 failed; `cargo clippy -p moq-webrtc --all-targets --no-deps -- -D warnings` clean. See `ci-log.md`.

## Alternatives

Keep the behaviour only in the Mjolnir vendor fork at the pin. That is what ships today. This draft is the port onto current `Refresh`, which the pin does not have.

## Follow-ups

- Run `just ci` on a Linux landing worker before anyone opens the PR.
- Measure quality (PSNR/SSIM). It is missing.
- Viewer-driven refresh is a separate change. It is not part of this patch and not part of the vendor drop.
