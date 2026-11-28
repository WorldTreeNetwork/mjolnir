# Acceptance audit (2026-11-28)

Scope is the current task list against accepted notes and logs. Historical reviews and `notes/withdrawn-viewer-path-design.md` were not rewritten. Current proposal, design, tasks, and spec already forbid a requester; no leftover requester requirement was found there to delete.

## Open because the proof was not run

- H0. `kf-selftest` (feature `kf-selftest`, not a default build) drove pinned `JoinWatch` on real tracks. `harness/logs/selftest-common.log` shows announcement hold, then subscribe only after a group, including a second rendition. Probe joins stayed 0 (`wanted=Some(0)`, `largest=Some(1)`). A separate over-ratio control fired once (`wanted=Some(2)`). The old harness command no longer prints a constant zero. Browser RTCP, the moving fixture, and `lossy.py` were not re-run. Box stays open. Filed on `mjolnir-rurh.12.2`.
- H2. `harness/logs/selftest-patch.log` is the tracing from `log_gate`, the same function `flush_gate` calls. One accepted send each for startup, step, loss, join, and period. The viewer line is `log_viewer_pli`, the peer-event function, and that slice contains no ingest gate send. This is not a live browser PLI. Box stays open because the task order still has earlier boxes unchecked. Filed on `mjolnir-rurh.12.2`.
- D3. `after-D3.log` not produced this lane. Box stays open.
- K2 hardening. The b33ddf24 review still records checker weaknesses (override/cached HEAD, extra dependency acceptance, reverse order of a multi-patch series). Those are not a claim that the pinned R5–R7 repairs were never made. Box stays open. Filed on `mjolnir-rurh.12.2`.
- H0 and H2, above, now have a local gate log. The boxes stay open: H0 still includes the browser and lossy observations, and H2 stays behind that order. No PSNR/SSIM.
- U1. Corrected patch series exists. Prescribed `just ci` outcome is in `ci-log.md`. Box stays open until that command is a landing-worker pass.
- U2. `pr-draft.md` is written and states missing quality and the missing `just ci` run. The task says not to check it before U1 is checked, so the box stays open.
- `.12.3`. PSNR/SSIM still missing. No Framework quality run. `cost.md` already says quality difference missing.

## Artifact present, checkbox never flipped, not re-proven here

These boxes stay unchecked. Acceptance lives on the parent notes (ingest `1491c33c`, review `b6482b37`, adoption `8651c848`), not on a new run.

- K3, K4. `native/vendor/moq-webrtc/` and the harness `[patch]` exist. K2 was not re-run.
- P1–P9. The vendor patch and its tests were accepted at `1491c33c`. This lane did not re-run them. The only vendor edit since that acceptance in this session is feature `kf-selftest`: `flush_gate` calls `log_gate`, and the peer event calls `log_viewer_pli`. The feature is off in production builds.
- Pinned R5, R6, and R7. Accepted with ingest `1491c33c` by review `b6482b37` (`reviews/2026-11-27-code-review-1491c33.md`): the committed suite was 125 passed, the companion scratch regressions 9 passed, and the prior exact baseline reproduction 6 passed. That acceptance is not a fresh run of this lane, and it is not evidence the pin repairs were unproved. The task boxes stay unchecked. The ba1e99f8 re-review that listed them open is the superseded finding. The upstream refresh-watch regressions in the corrected port are a separate port of those guarantees onto `Demand::refresh`, not a replay of the pin's `Demand::wanted` baseline.
- D1, D2 are already checked. Adoption cost figures in `cost.md` stand. Not re-measured.

## Checked this lane

- U3. Tracking bead `mjolnir-rurh.17`, linked from `VENDOR.md`.
- U4. NOTICE vendored section and the CLAUDE.md / Agents.md pointer.

## Not this lane

Physical phone, three networks, eight PCs, production deploy, upstream push, human EYES, `.13` task edits. `.13.3` record reconciliation waits on coordinate.
