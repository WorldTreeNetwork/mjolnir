# Tasks

Second text, 2026-12-31. `D1` to `D6` are in [`design.md`](design.md); a task states no rule of its own. "Steer point n" is `../add-serialised-vm-stop/steer.md`. The tasks keep the names they had as Part A of `add-serialised-vm-stop` (A1 to A3, TA1 to TA3, RH2, RH3); the other lines are new with the split.

Every commit obeys the invariant of D4. Its inventories are a start, not a limit.

## Before the build

- [ ] P1 The contract is accepted by a review.

## The build

- [ ] A1 `Registry.set_domain/4`, the five steps of D1. Commit 1 of D4.
- [ ] A2 `Domains.set_domain/3` and `Domains.remove_domain/2` take `:actor` and call A1; their `ops` seam offers `registry_set_domain` in place of `registry_put`; the router passes the actor it authorised (D1). Commit 2 of D4.
- [ ] A3 The comparison of D3. In commit 1, `deploy/registry.ex` leaves the list of `veto_test.exs`, and the same commit holds one test for each of R1 to R7 and the order test of D1's steps. In commit 2, `api/domains.ex` leaves the list with the test of N1, and the router comparison gains the two hunks of A2 and nothing else. The builder's report has one row per condition: the mutant, the test, the failing line. The mutants:
  - R1: `put` without the count; `set_domain/4` without the count (two rows).
  - R2: the count kept under the id as given.
  - R3: the displacement carrying the count of the new VM in place of the displaced one's.
  - R4: `named` ignoring other rows.
  - R5: `named` ignoring extras; then ignoring only an extra given by app name (two rows).
  - R6: a fixed epoch.
  - R7: the table changed before the rename, in `put` and in `set_domain/4` (two rows).
  - N1: the edit writing the VM id of the row it read first.
  - The order: the policy applied before the row is looked up, so that the operator creates or passes a missing row; the file written before the policy.

## Tests

- [ ] TA1 *The operation by itself.* For both actions:
  - the row read back after a set and then a remove has its VM id, owner, port, stateful flag, release, URL and four guest fields as before, a later time of update, and the count of the VM it names was raised once per edit;
  - no row: `not_found`, also for the operator, and no file is created;
  - the operator succeeds on a row of any owner and on a row without an owner; a user is refused on a row without an owner; a Sites token is refused; an owner whose stored id is in the other of its two spellings succeeds;
  - an action outside the two, `:set_domain` with `nil` or an empty string, and `:remove_domain` with a domain are refused;
  - a write that fails (the registry's directory replaced by a plain file, which fails for root as well) leaves the table and the count as they were. *Wrong implementation that must fail:* the table changed before the rename.
- [ ] TA2 *The race, forced.* The real `Domains` code with a gate in its `registry_get` seam: the edit is held after its first read of a row that names A; a deploy replaces A with B and runs to its end; the edit is released. The row names B with the edited domain, A's count is unchanged, A is stopped, and the next render has a route to B and none to A. Once for a set and once for a remove (after which the render has no route for the name and the row names B). *Wrong implementation that must fail:* the read and write of `main`.
- [ ] TA3 *The owner changed.* The router's authorisation passes; a gate holds the edit; an operator's forced adoption gives the app another owner; the edit is released: the answer is the 404 of an app that is not found and the row is unchanged. *Wrong implementation that must fail:* the edit applied to the current row without the actor. The living scenarios "Previous VM adopted while waiting" and "Another app starts using the previous VM" pass as they do today.

## Gates

- [ ] G1 Mac: gateway, deploy and API suites over at least four seeds at both commits; the warning set compared with `warnings-4acf8ce9.txt`.
- [ ] G2 Linux, OTP 27, in the campaign's test VM (`. /srv/rehearsal/bin/env.sh`; tree `/srv/mj`): the three suites at the head, the full tree once, `MJOLNIR_API_PORT` set per run. Failures are compared with the families that fail on the base commit in that VM.
- [ ] G3 Code review before the rehearsal.

## Rehearsal, in the test VM

Snapshot `gateway-restructure-test-vm-2026-12-30`, `--memory 8192`. No KVM there: a previous VM is a stand-in process, as in the `RP` rehearsal. The preflight of D6 is read before every controller restart and its value recorded.

- [ ] RH0 Save what the later lines go back to: the controller release that is live on production (its commit recorded), a copy of the deploy registry directory, `cert-requests.json` or the fact that there is none.
- [ ] RH1 The release of RH0: set and remove the test app's domain. Record the row before and after; this is the base line; if the row has guest fields it shows them erased.
- [ ] RH2 The release of this change: set and remove the test app's domain through the API. The row keeps its VM id and guest fields; a redeploy between two edits is confirmed and stops its previous stand-in; the row then names the new stand-in under the edited domain.
- [ ] RH3 The same edit by a user after an operator's forced adoption to another owner: 404, row unchanged. The operator's own edit succeeds.
- [ ] RH4 The way back: the release of RH0 over the rows this change wrote. It starts, reads the registry, confirms a publication, and a domain edit works as in RH1. Then forward again.

## Rollout

Run by the owner, or by the orchestrator under the grant on `mjolnir-08hs`, after G1 to G3 and RH0 to RH4. Not before A3 of `remove-elixir-gateway-parser` is done and recorded (D6).

- [ ] R0 Save a rollback set `/var/lib/mjolnir/rollback/domain-edit-<date>/` (0700 root): the path of the live controller release, a copy of the deploy registry directory, the answer of `GET /api/apps`, what every public host serves, `CertRequests.status/0`, and `SUMS`. Kill the campaign's test VM.
- [ ] R1 Immediately before the deploy, the preflight of D6. Then the command of D6.
- [ ] R2 Check: the controller is active and every VM re-attached; the call page answers 200; the next publication is confirmed as `unchanged` or `socket`; `GET /api/apps` equals the answer saved in R0; the public hosts serve as saved.
- [ ] R3 On the owner's test app, set the domain to its present value and read the row file: only the time of update differs from the copy of R0. The publication that follows is confirmed.
- [ ] R4 **Way back.** The preflight of D6 and zero claims. Activate the release recorded in R0 by the runbook's controller rollback (`docs/runbooks/application-releases.md`), check as R2. No file needs restoring (D6); the registry copy of R0 is evidence, not a step.

## Afterwards

- [ ] O1 `docs/runbooks/application-releases.md`: a domain edit changes the row as it is; a 404 on an edit can mean the app changed owner.
- [ ] O2 Beads: close on `mjolnir-08hs.28`; on `mjolnir-08hs.9` that D1 here is live; file the guest fields an adoption erases (D2, point 2) if the owner wants it tracked.
