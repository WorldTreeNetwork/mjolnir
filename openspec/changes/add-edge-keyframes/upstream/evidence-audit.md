# Acceptance audit (2026-11-28)

Scope is the current task list against accepted notes and logs. Historical reviews and `notes/withdrawn-viewer-path-design.md` were not rewritten. Current proposal, design, tasks, and spec already forbid a requester; no leftover requester requirement was found there to delete.

## Open because the proof was not run

- H0 stays open. Live run `harness/logs/live-h0h2-edge.log` (trial, pinned `/tmp/kf-after/debug`, LAN `10.42.166.103`): WHIP `alice/cam` accepted, `harness raw` opened 4 seconds later, 21 Session gate lines, `join_lines=0`. Catalog had one video rendition (`0.vp8`, 320x180), so the later `frames` reader is that same track. A rendition change is still unmet. The earlier helper observation remains: `selftest-common.log` is in-process `JoinWatch` (probe joins 0, over-ratio control 1), not that route. Already on disk, and not to be re-run to tick the umbrella: moving 720p in `before-720.log` / `after-720.log`; Chromium RTCP `pliCount` / `nackCount` in `trace/e-e1.out` and `trace/e-e4-*.out`; `harness raw` timing on the adoption rows; `lossy.py --burst` in `after-D2.log` and `trace/d2-edge.log`; a str0m viewer PLI in `trace/e-edge-requests.log` (`Event::KeyframeRequest`, log-and-drop, no ingest line for those PLIs). Filed on `mjolnir-rurh.12.2`.
- H2 stays open for startup only. The same live edge log has Session `causes=["step"]` (15) and `causes=["period"]` (6), and no `startup` line. The first gate line is step, about 2.4 s after WHIP accept. Period, loss, and join were already Session lines in `trace/f-trial-gate.log` and `trace/d2-edge.log`. No requester string. Filed on `mjolnir-rurh.12.2`.
- D3. `after-D3.log` not produced this lane. Box stays open.
- K2 hardening. The b33ddf24 review still records checker weaknesses (override/cached HEAD, extra dependency acceptance, reverse order of a multi-patch series). Those are not a claim that the pinned R5–R7 repairs were never made. Box stays open. Filed on `mjolnir-rurh.12.2`.
- H0 and H2 stay open on the residuals above. No PSNR/SSIM. Idle `chrome-devtools-mcp` watchdogs were 0% CPU and were not killed. `quality-run.sh` now blocks only on a Chromium process above 10% CPU or load average above 8. Quality did not start: after the Nix fetch the 1-minute load was 14.38 (btrfs cleaner, kcryptd, Brave), then SSH to Framework timed out on Tailscale and both LAN addresses.
- U1. Corrected patch series exists. Prescribed `just ci` outcome is in `ci-log.md`. Box stays open until that command is a landing-worker pass.
- U2. `pr-draft.md` is written. It includes the unique-index quality caveat and the earlier bitrate table as a separate run, and it records `just ci --all` exit 1. The task says not to check it before U1 is checked, so the box stays open.
- `.12.3`. The saved IVFs were rescored on the Mac with unique source indexes (`harness/logs/quality-2026-11-28.md`, mappings under `harness/logs/align-2026-11-28/`). ffmpeg status 0, 1280x720, source denominator 240. Unique coverage 228/240, 235/240, 235/240. Saturated decode is 240 frames with remainder 0. The box stays unchecked. `cost.md` bitrate is the earlier raw-frame run.

## Artifact present, checkbox never flipped, not re-proven here

These boxes stay unchecked. Acceptance lives on the parent notes (ingest `1491c33c`, review `b6482b37`, adoption `8651c848`), not on a new run.

- K3, K4. `native/vendor/moq-webrtc/` and the harness `[patch]` exist. K2 was not re-run.
- P1–P9. The vendor patch and its tests were accepted at `1491c33c`. This lane did not re-run them. The only vendor edit since that acceptance in this session is feature `kf-selftest`: `flush_gate` calls `log_gate`, and the peer event calls `log_viewer_pli`. The feature is off in production builds.
- Pinned R5, R6, and R7. Accepted with ingest `1491c33c` by review `b6482b37` (`reviews/2026-11-27-code-review-1491c33.md`): the committed suite was 125 passed, the companion scratch regressions 9 passed, and the prior exact baseline reproduction 6 passed. That acceptance is not a fresh run of this lane, and it is not evidence the pin repairs were unproved. The task boxes stay unchecked. The ba1e99f8 re-review that listed them open is the superseded finding. The upstream refresh-watch regressions in the corrected port are a separate port of those guarantees onto `Demand::refresh`, not a replay of the pin's `Demand::wanted` baseline.
- D1, D2 are already checked. Adoption cost figures in `cost.md` stand. Not re-measured.

## Checked this lane

- U3. Tracking bead `mjolnir-rurh.17`, linked from `VENDOR.md`.
- U4. NOTICE vendored section and the CLAUDE.md / Agents.md pointer.

## Proposed narrow readings (parent review, 2026-11-29)

These are not checked boxes and not live proof. H0 and H2 stay `[ ]`. Nothing below renames the live log.

### H2 startup: held, not sent

Source facts in `harness/startup-rendition.md`. `Session` notes `Cause::Startup` only from `Admit::Request`. `IngestOrder::admit` returns `Request` only while the video line is `Keyless`, the frame is not a keyframe, and the request interval is due. The first keyframe is `Admit::Forward` and moves the line to `Video`. A publisher whose first video frame is a keyframe never notes startup. The live WHIP accept is that case: first gate line is `step` about 2.4 s after accept, no `startup`. Chromium fake capture starts on a keyframe, so repeating that publish will not create a startup line.

The pin test `a_delta_before_the_first_keyframe_requests_startup_then_the_keyframe_cancels_it` (Mjolnir `c7dfa7e5`, vendor `native/vendor/moq-webrtc/src/session.rs`, not in export `8365537e` or `7bdae500`) builds str0m `MediaData` with `is_keyframe() == false`, passes it to `Session::handle_event`, and does not call `Gate::note`. The cause list contains `startup` and `held` is 1. `open_line` replaces the agent after negotiate, so `pli_accepted` finds no writer. The send is held. It is not an RTCP packet on the wire. The next sample is a keyframe: the cause list is empty, `held` stays 1, and the trial period is re-armed. A later delta does not note startup.

Already shown on Session or trace logs, and not the unmet clause: period, loss, join, step, and a viewer PLI with no gate send (`Event::KeyframeRequest`, log-and-drop).

Proposed for the parent, one of:

- Narrow H2's remaining clause to the fixture result: a startup request is held (`held` 1) because there is no writer, and it is not an on-wire send. That fixture is pin-only and is not in the upstream export.
- Or refile "startup PLI bytes on the wire" as unmet. This lane cannot close it. A live WHIP republish will not emit startup.

Do not check H2. Do not call the fixture a live startup PLI.

### H0 rendition: unsupported on the route that ran

Source facts in `harness/startup-rendition.md`. `hang::catalog::VideoConfig::same_identity` is codec, description, container, display aspect, and interlaced. `coded_width` and `coded_height` are not identity. `moq_mux::codec::video::Catalog::publish` updates in place when identity matches and mints a new name when it does not. H.264 avc3 reads SPS from the keyframe; a resolution change can update config without a new init segment, and the catalog name still changes when the new SPS changes description or display aspect. Spike S4 recorded that churn for H.264, VP9, and AV1 (`0.avc3/1`, `0.vp9/2`). VP8 kept one track. A width/height-only edit that leaves description, aspect, codec, container, and interlaced unchanged is metadata on the same track.

The live catalog was one `0.vp8` at 320×180. `publishSimulcast` on that route did not put the half or full layer in the catalog. The later `frames` reader is that same track, which is a late reader, not S4. The smallest unexecuted condition for a second track is an H.264 keyframe whose SPS changes decoder identity. It was not run. Simulcast rids are not extra catalog renditions on the VP8 route already run. This is not a browser rendition pass.

Already on disk, and not the unmet clause: moving 720p, Chromium RTCP counters, `harness raw` timing, `lossy.py --burst`, viewer PLI log-and-drop, and `join_lines=0`. `selftest-common.log` stays in-process `JoinWatch`, not that route.

Proposed for the parent, one of:

- Narrow H0's remaining clause: drop "a second rendition was observed" for the VP8 route that ran.
- Or refile it as an unexecuted H.264 SPS identity change. This lane does not run that capture.

Do not check H0.

## Not this lane

Physical phone, three networks, eight PCs, production deploy, upstream push, human EYES, `.13` task edits. `.13.3` record reconciliation waits on coordinate. U1's upstream baseline (worklet on `d49d055e`, shared `linux-6.18.64-modules` derivation) is the dedicated child. The flake comparison is a dry-run of the same derivation, not a completed base build. Full-run-only `laced_opus_frames` and `ts_passthrough` were not reproduced in isolation and are not port-only source edits. `.12.3` stays open. This lane does not close `.12.2`; the parent does, if this audit is accepted.
