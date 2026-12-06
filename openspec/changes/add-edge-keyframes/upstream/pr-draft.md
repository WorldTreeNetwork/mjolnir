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

The prescribed strict local Linux CI gate is accepted by [review-bb1f009a.md](review-bb1f009a.md) (review commit `f63d333d`, run record `bb1f009a`). The tested artifact is **the assembled series**, not runtime patch 0001 alone: start from `7bdae500f1eb97c392d0e56d9cc895c59fc0b6c5` (0001 plus 0002), then apply **0003, 0005, 0006, 0007, 0008, 0009, 0010, 0011, 0012, 0013** in that order. Diagnostic-only 0004 is not part of that tree. The resulting tree is `ca18549c80582889badf07088c727ff33d353f30`; flake.lock remains `e70a738891cf3e5c3ddd4a44cee5abba8552ec14391aab8dc5dd826b14e012a9`. Exact patch hashes, intermediate trees and consumed-file hashes are in [the reconstruction receipt](evidence/2026-12-06-r8-review/reconstruction.txt).

The supporting changes are distinct from the ingest policy: 0003 fixes kernel-module certificate packaging; 0005 adapts the pinned local VM launcher to descriptor-based inode access; 0006 fixes the worklet test's loopback bind; 0007 preserves JSON-tail test coverage with instance-scoped test budgets; 0008 verifies SRT payload delivery and retransmission-aware counters; 0009 makes the clock-guard fixture deterministic; 0010/0011 add gated lifecycle probes and passthrough diagnostics; 0012/0013 format and lint those diagnostic additions. These changes are retained separately for submission review. Removing or rearranging them does not inherit the assembled tree's CI acceptance.

Actual invocation: `nix develop --accept-flake-config --command bash /opt/ci-allshare-full-r8-preflight.sh`, whose final command is `exec env CHECK_JOBS=1 CI_STRICT=1 just ci --all`. Result: exit 0, all 38 registered check categories completed; nextest profile `ci` passed all 14,157 selected tests across 82 binaries, with 171 existing skips. Independent inventory comparison retained all 14,147 prior names and added exactly ten gated tests. The raw log SHA-256 is `81b9217b4f003dbf2026827a67c0cb8a0e6d103100047995a768ef390819f30c`. Sanitized durable evidence is [here](evidence/2026-12-06-r8-review/).

Environment: Nix 2.31.2, rustc 1.98.1, Bun 1.4.4, pinned Ubuntu container, two CPUs and 8 GiB, no added capabilities, KVM, and the reviewed disposable seccomp profile `4b871d98dae1297d008141b2fd07e777e29122bd9e3fc022be587dbf5e89df93`. CHECK_JOBS=1 limits CI lane concurrency; test assertions and timeouts were not waived. The profile includes the reviewed exact-argument user-namespace allowance. This is a local Linux gate, not cross-platform certification: existing Swift no-toolchain, absent Go cross-platform libraries, and other upstream recipe skips are enumerated in the review.

Earlier failed runs remain preserved. The Rust passthrough failure was not causally explained or proven fixed; the current pass establishes neither a flake rate nor universal timing reliability. The unpatched kernel base derivation was not executed. U1 is satisfied at this exact artifact; publication remains unauthorized.

## Alternatives

Keep the behaviour only in the Mjolnir vendor fork at the pin. That is what ships today. This draft is the port onto current `Refresh`, which the pin does not have.

## Follow-ups

- U1's local CI gate is accepted, and U2's local draft is reconciled here. Duke or his named submitter must separately approve upstream publication and decide how to submit the distinct supporting repairs. No fork push or PR has been made.
- Retain the historical intermittent Rust failures and environment limitations above. A changed series, pin or submission tree needs appropriate requalification; it cannot cite r8 as a test of different bytes.
- Quality numbers are one capture each, not a ranking; bitrate is the earlier raw-frame table. The accepted local quality evidence is separate from this upstream revision.
- Viewer-driven refresh remains a separate change. It is not part of the ingest policy or vendor drop. Vendor retirement remains tracked by `mjolnir-rurh.17`, including ingest retesting at any future pin move.
