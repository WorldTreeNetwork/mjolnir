# Tasks

Second text, 2026-12-31, after advise round 1 and steer 8 to 12; lines amended carry "(second text, 2026-12-31)". `D1` to `D7` are in [`design.md`](design.md); "steer n" is [`steer.md`](steer.md); a task states no rule of its own. Fourth text, 2026-12-31 (steer 21, 22): the rules of the rollout are [`rollout-plan.md`](rollout-plan.md), "the plan" below; the R-lines cite it (since the fourth text of the plan they state no test step: R3 is first use); RH5 is new. Third text, 2026-12-31, after advise round 2 and steer 14 to 20: RH2, the rollout and O1 are rewritten and carry "(third text, 2026-12-31)"; the rollout's rules are D6's and are not repeated here. B1 is B0 of the second text of `add-serialised-vm-stop`, TL1 and TL2 are its TB10, RH1 to RH3 its RH10.

Every commit obeys the invariant of D5.

## Before the build

- [x] P1 The contract is accepted by a review.
- [x] P2 (Second text, 2026-12-31.) The builder reads `test/mjolnir/gateway/veto_test.exs` and reports which case of D3 holds: `deploy/registry.ex` in the byte list, or already compared with the permitted hunks of `add-domain-edit-on-current-row`.

## The build

- [x] B1 `Deploy.Registry` records at its start whether its load was complete and how many files it skipped, logs the line of D1, and answers `generation/1` by it (D1); the start option `:ls` (D4). (Fifth text, 2026-12-31; steer 23.) The answer for an incomplete load is a clause inserted before `deploy/registry.ex:184–186`; those three lines are not edited (D3).
- [x] B2 (Second text, 2026-12-31.) The comparison of D3, in the same commit: when the file is in the byte list, the entry becomes the comparison with this change's hunks and the altered files that must not pass; when the other change's comparison is there, this change's hunks are added to it, the one on the last line of `init/1` after the other's.
- [x] B3 The mutant rows of D4 in the builder's report: for each mutant of the rules L1 to L4, the test and the line of its failure.

## Tests

The builder chooses how each is observed; what binds is the mutants of D4.

- [x] TL1 *The registry by itself.* (Second text, 2026-12-31: the listing cases, the two orders and the partial repair.) Started on a directory with: a file that cannot be read; a file that is not JSON; a file that is no valid record; two bad files; a bad file listed before a good one, and after it, through `:ls`; a listing that fails, once with "does not exist", through `:ls`; no directory, which the start creates and lists empty; an empty directory; good records only; a good record beside a file ending in `.json.tmp`. For each: complete or not, the number skipped, the journal line or its absence, and the answer of `generation/1` for a VM a row names and for one nothing names. On an incomplete load: rows are read, written, listed and deleted as on a complete one; after a `put` of the skipped app's name, a `put` of another, a `delete` and repeated reads, `generation/1` still answers the error. After one of two bad files is repaired and the registry started again, it still answers the error; after both, a count of zero and a new epoch. (Fifth text, 2026-12-31; steer 23.) The lookup of a complete load through `canonical/1` is not tested here: the comparison of D3 holds it.
- [x] TL2 *Through a deploy* (D4, "The deploy test"; second text, 2026-12-31). The keep: J and H on A, J's file bad at the start, H redeployed to B and confirmed; no stop is sent to A, and the result is `route: "pending"` with the sentence of D7; with J loaded on the same fixture, A is kept by `named`. Then the repair, a restart of the registry alone and a publication: J is routed to A and A runs. The positive control, on its own fixture: A is stopped; with one unrelated bad file, no stop is sent. A restart of the registry alone between the write and the count read keeps A.

## Gates

- [x] G1 Mac: gateway, deploy and API suites over at least four seeds at the commit; the warning set compared with `warnings-4acf8ce9.txt`.
- [x] G2 Linux, OTP 27, in the campaign's test VM (`. /srv/rehearsal/bin/env.sh`; tree `/srv/mj`): the three suites at the commit, the full tree once, `MJOLNIR_API_PORT` set per run. Failures of the full tree that belong to the families failing on the base commit in that VM are listed apart, each with its family, and count neither for nor against the gate; a failure outside those families fails G2.
- [x] G3 Code review before the rehearsal, with the mutant rows of B3 in hand. *Accepted: `reviews/2026-12-31-code-1.md`.*

## Rehearsal, in the test VM

Snapshot `gateway-restructure-test-vm-2026-12-30`, `--memory 8192`. No KVM: a previous VM is a stand-in process, and a deploy is `Mjolnir.Deploy.Runtime.start/4` called in the running release with `spawn`, `get_ticket` and `exec` replaced, as `../archive/2026-12-31-remove-elixir-gateway-parser/rehearsal.md:56` records (fourth text, 2026-12-31: moved here from D6). The certificate-store precondition of the plan is read before every controller restart of the rehearsal and its value recorded. After every restart of the controller the stand-ins are started and registered again; after RH3's restart of the registry alone they are not, and are checked to be the same processes (second text, 2026-12-31).

- [x] RH0 Save what the later lines go back to: a controller release built from the commit that A3 of `remove-elixir-gateway-parser` records as live, or, when that is not yet known, from the commit live on production; a copy of the deploy registry directory; and the fact that there is no `cert-requests.json`.
- [x] RH1 The base line, with the release of RH0. With the controller stopped, the spare fixture, a file that is no valid record under a name no app has, is put into the registry directory. Started: the journal has the `skipping` warning and no `load incomplete` line, and a routed redeploy of the test app stops its previous stand-in.
- [x] RH2 (Second text, 2026-12-31.) The release of this change, the spare fixture still there: the journal of the invocation has the warning and the line of D1 with `1 skipped`, and the base line check of the plan reports a finding; a routed redeploy sends no stop, its previous stand-in is the same process and its record in the state store is as before, and the result has `route: "pending"` and the sentence of D7. (Third text, 2026-12-31; steer 14.) With the controller stopped, the rehearsal takes its own fixture out again; this is no repair of a registry. After the start the base line check of the plan has no finding, and the next redeploy stops its previous stand-in.
- [x] RH3 With every file good: the registry process alone is restarted by `rpc`. The next routed redeploy stops its previous stand-in.
- [x] RH4 The way back: the release of RH0. It starts, reads the registry, confirms a publication, and a redeploy stops its previous stand-in. Then forward again. It is repeated against the release actually saved in R0 before the test VM is retired, when that is another.

- [x] RH5 (Fourth text, 2026-12-31; the plan, "After such an abort".) The abort of a deploy, once: the driver stopped during the build and seen stopped, then killed; the four records of the plan; the live release unchanged. (Fifth text, 2026-12-31.) Recorded before it: how the test VM meets what `scripts/deploy.sh` needs before its build unit starts, which is a host the driver reaches by `ssh` with `BatchMode` (`deploy.sh:8`), the versioned-release link (`:68`), `rsync` to a new release directory (`:78–82`) and `mise trust` of the staged tree (`:87`); and what was arranged where the VM did not have it, the mise shims among them (`../archive/2026-12-31-remove-elixir-gateway-parser/rehearsal.md`). The build need not succeed: the driver has only to reach the build unit. Beside the abort (second text of the plan): whether it is proved, by the plan's "How an abort ends"; and the plan's two readings that were never run, the journal selection of its registry precondition and a fresh activation record found from a saved list. (Third text of the plan.) Also there: that the stopped driver's `ssh` child names the build unit, and the comparison of two serving answers with the pid checked. (Fourth text of the plan; steer 29, 30.) The comparison is of the serving entries by name, kind and backend. The driver is run from a clean worktree at one commit: `git status --porcelain` is empty before and after, and the staged `.source-revision` is that commit. No line of this rehearsal rehearses a write on production; RH1 to RH4 test the rule and stay as they are.

## Rollout

(Fourth text, 2026-12-31; steer 21.) By the plan, steps R0 to R4, and not before the plan is accepted. In one deploy with `DE`, the only change this one may share a deploy with (the plan, "The permitted groupings"; third text of the plan), that change's lines are read beside these. This change adds:

- [x] R0 (Fourth text of the plan; steer 28.) Nothing of this change's own is recorded before the hold: no test app is chosen. If RH4 was not made against the live release, it is repeated now, before the guests of the base line are recorded. The rollback set is `/var/lib/mjolnir/rollback/registry-load-<date>/`.
- [x] R1 As the plan.
- [x] R2 As the plan.
- [x] R3 **First use** (not a step of the rollout; the plan, "First use"). The first routed redeploy seen after the hold: whether its result has a `route` field and whether its previous VM is gone from `mj list`, recorded in this change's `rollout.md`. *Seen 2026-12-31 15:54 and 16:03 UTC: the previous VM stopped and gone from `mj list`. The `route` field was not captured (`rollout.md`).*
- [x] R4 As the plan. *Not needed (2026-12-31).*

## Afterwards

- [x] O1 `docs/runbooks/application-releases.md` and `CLAUDE.md`: the line `Deploy.Registry: load incomplete`, what it does to routed redeploys, the plan's base line check, and that repair is bead `mjolnir-08hs.33` (third text, 2026-12-31; steer 14).
- [x] O2 (Second text, 2026-12-31.) Beads: close on `mjolnir-08hs.31`; on `mjolnir-08hs.9` that the rule it relies on is live; on `mjolnir-08hs.28` which change built the comparison of `registry.ex` and which added to it; on `mjolnir-migo` that an incomplete load is one more reason for a kept VM; on `mjolnir-08hs.32` that this change does not reach the immediate stop.
