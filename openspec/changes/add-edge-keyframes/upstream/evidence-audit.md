# Acceptance audit (2026-11-28)

Scope is the current task list against accepted notes and logs. Historical reviews and `notes/withdrawn-viewer-path-design.md` were not rewritten. Current proposal, design, tasks, and spec already forbid a requester; no leftover requester requirement was found there to delete.

## Open because the proof was not run

- H0. `harness/rust/src/bin/harness.rs` `probe_selftest` sets `joins_from_probe = 0` and never increments it. `harness/logs/selftest-common.log` prints that zero. The rendition-change line is a print of the hold flag, not an observed cause on a live gate. The log ends with `patch-only gate logs: unavailable`. Reviews `2026-11-27-code-review-ba1e99f8.md` and `2026-11-26-code-review-b33ddf24.md` reopened this. Harness source is outside this lane's write set, so the counter was not changed. Box stays open. Filed on `mjolnir-rurh.12.2`.
- H2. `harness/logs/selftest-patch.log` is absent. No gate PLI line was observed this lane for startup, step, period, loss, or join, and no viewer-PLI negative line. Box stays open. Filed on `mjolnir-rurh.12.2`.
- D3. `after-D3.log` not produced this lane. Box stays open.
- R5, R6, R7, K2 hardening. Still listed open by the ba1e99f8 re-review. Not re-implemented. Boxes stay open. Filed on `mjolnir-rurh.12.2`.
- U1. Patch series exists. Prescribed `just ci` does not. Box stays open (`ci-log.md`).
- U2. `pr-draft.md` is written and states missing quality and the missing `just ci` run. The task says not to check it before U1 is checked, so the box stays open.
- `.12.3`. PSNR/SSIM still missing. No Framework quality run. `cost.md` already says quality difference missing.

## Artifact present, checkbox never flipped, not re-proven here

These boxes stay unchecked. Acceptance lives on the parent notes (ingest `1491c33c`, review `b6482b37`, adoption `8651c848`), not on a new run.

- K3, K4. `native/vendor/moq-webrtc/` and the harness `[patch]` exist. K2 was not re-run.
- P1–P9. The vendor patch and its tests were accepted at `1491c33c`. This lane did not re-run them and did not edit vendor Rust.
- D1, D2 are already checked. Adoption cost figures in `cost.md` stand. Not re-measured.

## Checked this lane

- U3. Tracking bead `mjolnir-rurh.17`, linked from `VENDOR.md`.
- U4. NOTICE vendored section and the CLAUDE.md / Agents.md pointer.

## Not this lane

Physical phone, three networks, eight PCs, production deploy, upstream push, human EYES, `.13` task edits. `.13.3` record reconciliation waits on coordinate.
