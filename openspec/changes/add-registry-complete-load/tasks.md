# Tasks

Second text, 2026-12-31, after advise round 1 and steer 8 to 12; lines amended carry "(second text, 2026-12-31)". `D1` to `D7` are in [`design.md`](design.md); "steer n" is [`steer.md`](steer.md); a task states no rule of its own. B1 is B0 of the second text of `add-serialised-vm-stop`, TL1 and TL2 are its TB10, RH1 to RH3 its RH10.

Every commit obeys the invariant of D5.

## Before the build

- [ ] P1 The contract is accepted by a review.
- [ ] P2 (Second text, 2026-12-31.) The builder reads `test/mjolnir/gateway/veto_test.exs` and reports which case of D3 holds: `deploy/registry.ex` in the byte list, or already compared with the permitted hunks of `add-domain-edit-on-current-row`.

## The build

- [ ] B1 `Deploy.Registry` records at its start whether its load was complete and how many files it skipped, logs the line of D1, and answers `generation/1` by it (D1); the start option `:ls` (D4).
- [ ] B2 (Second text, 2026-12-31.) The comparison of D3, in the same commit: when the file is in the byte list, the entry becomes the comparison with this change's hunks and the altered files that must not pass; when the other change's comparison is there, this change's hunks are added to it, the one on the last line of `init/1` after the other's.
- [ ] B3 The mutant rows of D4 in the builder's report: for each mutant of the rules L1 to L4, the test and the line of its failure.

## Tests

The builder chooses how each is observed; what binds is the mutants of D4.

- [ ] TL1 *The registry by itself.* (Second text, 2026-12-31: the listing cases, the two orders and the partial repair.) Started on a directory with: a file that cannot be read; a file that is not JSON; a file that is no valid record; two bad files; a bad file listed before a good one, and after it, through `:ls`; a listing that fails, once with "does not exist", through `:ls`; no directory, which the start creates and lists empty; an empty directory; good records only; a good record beside a file ending in `.json.tmp`. For each: complete or not, the number skipped, the journal line or its absence, and the answer of `generation/1` for a VM a row names and for one nothing names. On an incomplete load: rows are read, written, listed and deleted as on a complete one; after a `put` of the skipped app's name, a `put` of another, a `delete` and repeated reads, `generation/1` still answers the error. After one of two bad files is repaired and the registry started again, it still answers the error; after both, a count of zero and a new epoch.
- [ ] TL2 *Through a deploy* (D4, "The deploy test"; second text, 2026-12-31). The keep: J and H on A, J's file bad at the start, H redeployed to B and confirmed; no stop is sent to A, and the result is `route: "pending"` with the sentence of D7; with J loaded on the same fixture, A is kept by `named`. Then the repair, a restart of the registry alone and a publication: J is routed to A and A runs. The positive control, on its own fixture: A is stopped; with one unrelated bad file, no stop is sent. A restart of the registry alone between the write and the count read keeps A.

## Gates

- [ ] G1 Mac: gateway, deploy and API suites over at least four seeds at the commit; the warning set compared with `warnings-4acf8ce9.txt`.
- [ ] G2 Linux, OTP 27, in the campaign's test VM (`. /srv/rehearsal/bin/env.sh`; tree `/srv/mj`): the three suites at the commit, the full tree once, `MJOLNIR_API_PORT` set per run. Failures of the full tree that belong to the families failing on the base commit in that VM are listed apart, each with its family, and count neither for nor against the gate; a failure outside those families fails G2.
- [ ] G3 Code review before the rehearsal, with the mutant rows of B3 in hand.

## Rehearsal, in the test VM

Snapshot `gateway-restructure-test-vm-2026-12-30`, `--memory 8192`. No KVM: stand-ins, and deploys by `Runtime.start/4` in the release (D6). The certificate-store precondition of D6 is read before every controller restart of the rehearsal and its value recorded. After every restart of the controller the stand-ins are started and registered again; after RH3's restart of the registry alone they are not, and are checked to be the same processes (second text, 2026-12-31).

- [ ] RH0 Save what the later lines go back to: a controller release built from the commit that A3 of `remove-elixir-gateway-parser` records as live, or, when that is not yet known, from the commit live on production; a copy of the deploy registry directory; and the fact that there is no `cert-requests.json`.
- [ ] RH1 The base line, with the release of RH0. With the controller stopped, the spare fixture, a file that is no valid record under a name no app has, is put into the registry directory. Started: the journal has the `skipping` warning and no `load incomplete` line, and a routed redeploy of the test app stops its previous stand-in.
- [ ] RH2 (Second text, 2026-12-31.) The release of this change, the spare fixture still there: the expression of D6 finds the warning and the line of D1 with `1 skipped`; a routed redeploy sends no stop, its previous stand-in is the same process and its record in the state store is as before, and the result has `route: "pending"` and the sentence of D7. The procedure of D7 is followed as written, on the fixture, which its step 3 shows to be inactive, and it is moved into the copy. After the restart the expression finds nothing, and the next redeploy stops its previous stand-in.
- [ ] RH3 With every file good: the registry process alone is restarted by `rpc`. The next routed redeploy stops its previous stand-in.
- [ ] RH4 The way back: the release of RH0. It starts, reads the registry, confirms a publication, and a redeploy stops its previous stand-in. Then forward again. It is repeated against the release actually saved in R0 before the test VM is retired, when that is another.

## Rollout

Run by the owner, or by the orchestrator under the grant on `mjolnir-08hs`, after G1 to G3 and RH0 to RH4. Not before A3 of `remove-elixir-gateway-parser` is done and recorded. It may be one deploy with another accepted and rehearsed change (D6); the lines below are then read together with that change's. (Second text, 2026-12-31; steer 10, 11.) The rollout repairs no registry, and the hold of D6 is the operator's rule from R0 to the end.

- [ ] R0 (Second text, 2026-12-31.) **The hold begins: no app is deployed and no domain is edited.** Recorded before it: that the owner's test app has a running VM nothing else names, and that a routed redeploy of it stopped its previous VM on the live release. Then the two preconditions of D6, read and recorded: the certificate store's, and the registry's, by the expression of D6. If either does not hold or cannot be read, this change is not deployed: the finding goes to the owner, the hold ends, and the rollout stops here. Otherwise save a rollback set `/var/lib/mjolnir/rollback/registry-load-<date>/` (0700 root): the path of the live controller release, a copy of the deploy registry directory, the answer of `GET /api/apps`, what every public host serves, the status as read, and `SUMS`. If RH4 was not made against this release, repeat it now. Kill the campaign's test VM.
- [ ] R1 (Second text, 2026-12-31.) **The hold stands.** The command of D6. Early in its build the certificate-store precondition is read a second time and recorded with its time; when it fails or cannot be made in time, the driver is interrupted while the build runs (D6). Nobody changes the allow-list or the requests path.
- [ ] R2 (Second text, 2026-12-31.) Check, of the release that is active now, which after a failed activation is the previous one: the controller is active and every VM re-attached; the expression of D6 finds nothing for the new invocation; the call page answers 200; the next publication is confirmed as `unchanged` or `socket`; the rows of `GET /api/apps`, compared app by app, equal those saved in R0; the public hosts serve as saved. When the expression finds a line, the release of this change stays, the hold stays, there is no R3 and no rollback, and D7 is followed.
- [ ] R3 The one deploy of the hold: a routed redeploy of the owner's test app. Its result has no `route` field, and its previous VM is gone from `mj list`. The VM it left is recorded: from here the last completed state is R0 with that VM. The checks of R2 again against that state; then the hold ends.
- [ ] R4 **Way back.** (Second text, 2026-12-31.) **The hold stands, or begins again.** Not made while a registry fault is known and unresolved (D6). The certificate-store precondition of D6, read again; when any check of it fails, the way back stops there and the runbook is followed as D6 says. Activate the release recorded in R0 by the runbook's controller rollback (`docs/runbooks/application-releases.md`). Check as R2, without the `load incomplete` line, against the last completed state: R0 when R3 was not reached, else R0 with the VM R3 left. No file needs restoring (D6); the registry copy of R0 is evidence, not a step. The hold ends when the checks pass.

## Afterwards

- [ ] O1 `docs/runbooks/application-releases.md` and `CLAUDE.md`: the line `Deploy.Registry: load incomplete`, what it does to routed redeploys, the expression of D6 and the procedure of D7.
- [ ] O2 (Second text, 2026-12-31.) Beads: close on `mjolnir-08hs.31`; on `mjolnir-08hs.9` that the rule it relies on is live; on `mjolnir-08hs.28` which change built the comparison of `registry.ex` and which added to it; on `mjolnir-migo` that an incomplete load is one more reason for a kept VM; on `mjolnir-08hs.32` that this change does not reach the immediate stop.
