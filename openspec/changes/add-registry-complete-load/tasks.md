# Tasks

First text, 2026-12-31. `D1` to `D7` are in [`design.md`](design.md); a task states no rule of its own. B1 is B0 of the second text of `add-serialised-vm-stop`, TL1 and TL2 are its TB10, RH1 to RH3 its RH10.

Every commit obeys the invariant of D5.

## Before the build

- [ ] P1 The contract is accepted by a review.
- [ ] P2 The builder reads `test/mjolnir/gateway/veto_test.exs` and reports which case of D3 holds: `deploy/registry.ex` in the byte list, or already lifted by `add-domain-edit-on-current-row`.

## The build

- [ ] B1 `Deploy.Registry` records at its start whether its load was complete and how many files it skipped, logs the line of D1, and answers `generation/1` by it (D1). The start option `:ls` only if the builder's test of a failed listing needs it (D4).
- [ ] B2 The comparison of D3, in the same commit: when the file is in the byte list, it leaves the list and is compared with `87eec25f` outside this change's hunks, with the altered files that must not pass. When it is already lifted, nothing is built here.
- [ ] B3 The mutant rows of D4 in the builder's report: for each mutant of the rules L1 to L4, the test and the line of its failure.

## Tests

The builder chooses how each is observed; what binds is the mutants of D4.

- [ ] TL1 *The registry by itself.* Started on a directory with: a file that cannot be read; a file that is not JSON; a file that is no valid record; two bad files; a listing that fails; no directory; an empty directory; good records only; a good record beside a file ending in `.json.tmp`. For each: complete or not, the number skipped, the journal line or its absence, and the answer of `generation/1` for a VM a row names and for one nothing names. On an incomplete load: rows are read, written, listed and deleted as on a complete one; after a `put` of the skipped app's name, a `put` of another, a `delete` and repeated reads, `generation/1` still answers the error. After the file is repaired and the registry started again, it answers a count of zero and a new epoch.
- [ ] TL2 *The schedule of D2, through a deploy.* As D4 has it: J and H on A, J's file bad at the start, H redeployed to B and confirmed. A is kept, nothing is sent to it, and the deploy's result is `route: "pending"` with the sentence of D7. Then the repair, a restart of the registry alone and a publication: J is routed to A and A runs. On a directory whose records all load, the same redeploy stops A. A restart of the registry alone between the write and the count read keeps A.

## Gates

- [ ] G1 Mac: gateway, deploy and API suites over at least four seeds at the commit; the warning set compared with `warnings-4acf8ce9.txt`.
- [ ] G2 Linux, OTP 27, in the campaign's test VM (`. /srv/rehearsal/bin/env.sh`; tree `/srv/mj`): the three suites at the commit, the full tree once, `MJOLNIR_API_PORT` set per run. Failures of the full tree that belong to the families failing on the base commit in that VM are listed apart, each with its family, and count neither for nor against the gate; a failure outside those families fails G2.
- [ ] G3 Code review before the rehearsal, with the mutant rows of B3 in hand.

## Rehearsal, in the test VM

Snapshot `gateway-restructure-test-vm-2026-12-30`, `--memory 8192`. No KVM: stand-ins, and deploys by `Runtime.start/4` in the release (D6). The certificate-store precondition of D6 is read before every controller restart of the rehearsal and its value recorded. After every restart the stand-ins are started and registered again.

- [ ] RH0 Save what the later lines go back to: a controller release built from the commit that A3 of `remove-elixir-gateway-parser` records as live, or, when that is not yet known, from the commit live on production; a copy of the deploy registry directory; and the fact that there is no `cert-requests.json`.
- [ ] RH1 The base line, with the release of RH0. With the controller stopped, a file that is no valid record is put into the registry directory under a spare name. Started: the journal has the `skipping` warning and no `load incomplete` line, and a routed redeploy of the test app stops its previous stand-in.
- [ ] RH2 The release of this change, the bad file still there: the journal has the warning and the line of D1 with `1 skipped`; a routed redeploy keeps its previous stand-in, which runs on, and the result has `route: "pending"` and the sentence of D7. The way out of D7 is followed as written, with the file moved out; after the restart the journal has no `load incomplete` line and the next redeploy stops its previous stand-in.
- [ ] RH3 With every file good: the registry process alone is restarted by `rpc`. The next routed redeploy stops its previous stand-in.
- [ ] RH4 The way back: the release of RH0. It starts, reads the registry, confirms a publication, and a redeploy stops its previous stand-in. Then forward again.

## Rollout

Run by the owner, or by the orchestrator under the grant on `mjolnir-08hs`, after G1 to G3 and RH0 to RH4. Not before A3 of `remove-elixir-gateway-parser` is done and recorded. It may be one deploy with another accepted and rehearsed change (D6); the lines below are then read together with that change's.

- [ ] R0 The two preconditions of D6, read and recorded: the certificate store's (the status, the allow-list, the absence of the requests file), and the journal since the controller's last start, which has no `Deploy.Registry skipping` and no `Deploy.Registry could not list` line. If the first does not hold or the status cannot be read, the rollout stops here. If the second does not hold, the rollout stops until each file named was read and repaired or moved out, as D6 says, and that is reported. Then save a rollback set `/var/lib/mjolnir/rollback/registry-load-<date>/` (0700 root): the path of the live controller release, a copy of the deploy registry directory, the answer of `GET /api/apps`, what every public host serves, the status as read, and `SUMS`. If RH4 was not made against this release, repeat it now. Kill the campaign's test VM.
- [ ] R1 The command of D6. While its build runs, the certificate-store precondition is read a second time, as late as the build allows, and recorded with its time. From R0 to the end of R2 nobody changes the allow-list or the requests path.
- [ ] R2 Check: the controller is active and every VM re-attached; the journal since the start has no `load incomplete`, no `skipping` and no `could not list` line of the registry; the call page answers 200; the next publication is confirmed as `unchanged` or `socket`; the apps of `GET /api/apps`, compared by name, equal those saved in R0; the public hosts serve as saved.
- [ ] R3 A routed redeploy of the owner's test app: its result has no `route` field, and its previous VM is gone from `mj list`. The change of that app's service VM is recorded.
- [ ] R4 **Way back.** The certificate-store precondition of D6, read again; when any check of it fails, the way back stops there and the runbook is followed as D6 says. Activate the release recorded in R0 by the runbook's controller rollback (`docs/runbooks/application-releases.md`), check as R2 without the `load incomplete` line, with the test app's VM as R3 left it. No file needs restoring (D6); the registry copy of R0 is evidence, not a step.

## Afterwards

- [ ] O1 `docs/runbooks/application-releases.md` and `CLAUDE.md`: the line `Deploy.Registry: load incomplete`, what it does to routed redeploys, and the way out of D7.
- [ ] O2 Beads: close on `mjolnir-08hs.31`; on `mjolnir-08hs.9` that the rule it relies on is live; on `mjolnir-08hs.28` which case of D3 held; on `mjolnir-migo` that an incomplete load is one more reason for a kept VM.
