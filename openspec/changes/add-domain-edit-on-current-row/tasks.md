# Tasks

Second text of this change, 2026-12-31, after advise round 1. `D1` to `D6` are in [`design.md`](design.md); a task states no rule of its own. "Steer n" is [`steer.md`](steer.md) of this directory. The tasks A1 to A3, TA1 to TA3, RH2 and RH3 keep the names they had as Part A of `add-serialised-vm-stop`. Lines amended now carry "(second text, 2026-12-31)". Third text, 2026-12-31, after advise round 2 and steer 10 to 13: a small amendment, whose lines carry "(third text, 2026-12-31)". Fourth text, 2026-12-31, after advise round 3: seven edits, marked "(fourth text, 2026-12-31)".

Every commit obeys the invariant of D4. Its inventories are a start, not a limit.

## Before the build

- [ ] P1 The contract is accepted by a review.

## The build

- [ ] A1 `Registry.set_domain/4`, the six steps of D1, and the start option `:rename` of D5. Commit 1 of D4. (Second text, 2026-12-31: step 4 and the option.)
- [ ] A2 `Domains.set_domain/3` and `Domains.remove_domain/2` take `:actor` and call A1; their `ops` seam offers `registry_set_domain` in place of `registry_put` and merges the process-local key of D5; the router passes the actor it authorised (D1). Commit 2 of D4.
- [ ] A3 The comparison of D3. In commit 1, `deploy/registry.ex` leaves the list of `veto_test.exs` (fourth text, 2026-12-31: with `add-registry-complete-load` landed first, what it leaves is that change's comparison with permitted hunks, and the builder's report shows each mutant of that change's rules L1 to L4 still failing its test; D3), and the same commit holds one test for each of R1 to R14 (third text, 2026-12-31: R13 and R14) and the order test. In commit 2, `api/domains.ex` leaves the list with the tests of N1 to N10, and the router comparison gains the two hunks of A2 in the order D3 gives, with the four altered routers that must not pass. The builder's report has one row per mutant: the mutant, the test (an existing one by file and line, or the new one), the failing line. The builder chooses how each is observed (D3, steer 12; third text, 2026-12-31). The mutants (second text, 2026-12-31: R5 replaced; R8 to R12, N2 to N10 and three order mutants added):
  - R1: `put` without the count; `set_domain/4` without the count.
  - R2: the count kept under the id as given.
  - R3: the displacement carrying the count of the new VM in place of the displaced one's.
  - R4: `named` ignoring other rows.
  - R5: `named` ignoring extras; ignoring the key `"vm_id"`; ignoring the key `:vm_id`. Each on a case with no row left that names the VM. No mutant for an extra given by app name (D3).
  - R6: a fixed epoch.
  - R7: the table changed before the rename, in `put` and in `set_domain/4`.
  - R8: `put` never inheriting the domain; `put` inheriting it over an explicit `nil`.
  - R9: the displacement without the stored domain; with an epoch that is not the registry's.
  - R10: `named` comparing ids as given, for a row and for an extra.
  - R11: each of the owner, the domain and the port left out of the file; each left out of the load; the stateful flag left out of the load (third text, 2026-12-31); and the three of D3, "R11, what a start admits": a `.json.tmp` file accepted, a record missing a required field accepted, a user given to a missing owner key (fourth text, 2026-12-31).
  - R12: step 4 removed; step 4 comparing the file's name without regard to case.
  - R13, R14: the lists of D3 (third text, 2026-12-31).
  - (Third text, 2026-12-31.) R1 to R3, R5 and R10 are shown by assertions on the registry itself, with unequal counts and mixed spellings of an id, as D3's table says.
  - N1: the edit writing the VM id of the row it read first.
  - N2: the operator in place of the actor, in the removal only and in the set only; the removal sent as `:set_domain`; a default actor when none is given.
  - N3: the canonical check removed.
  - N4: the reserved hosts and the apexes read in two calls.
  - N5: an unreadable configuration read as an empty one.
  - N6: the reserved check removed.
  - N7: the apex check removed.
  - N8: no reconciliation after a write; a reconciliation after a refusal.
  - N9: the list of D3, on its case of two owners (third text, 2026-12-31).
  - N10: the apex checked before the app is looked for.
  - The order: the list of D3, "The order test" (third text, 2026-12-31: the list is stated there now, and gained the swapped checks, the omitted sync and the early count).

## Tests

D5 suggests how each thing is observed; what binds is the mutants (D3, steer 12; third text, 2026-12-31). The registry of TA1 and TA4 is one started for the test with the `:rename` option.

- [ ] TA1 *The operation by itself.* (Second text, 2026-12-31: the observations of D5, "What is observed at the write", apply to every line. Third text, 2026-12-31: that part of D5 is now "A suggested way to observe the write", and it suggests.) For both actions, on a row seeded with the time of update `1`:
  - the row read back after a set and then a remove has its VM id, owner, port, stateful flag, release, URL and four guest fields as before, a later time of update, and the count of the VM it names was raised once per edit; the file decodes to that row after each;
  - one call reaches the registry per edit;
  - no row: `not_found`, also for the operator; no file is created and the rename is not called;
  - the operator succeeds on a row of any owner and on a row without an owner; a user is refused on a row without an owner; on a second app, whose stored owner is exactly the Sites principal (`sites_token:` and an id), that Sites actor is refused with `:not_found` (fourth text, 2026-12-31: a second app, because one stored id cannot be both that principal and a spelling of an owner's key; third text, 2026-12-31: this is the direct call of the registry; through HTTP a Sites token is refused before, by its scope, with 403, and that stays); an actor of `nil` and an actor without a user id are refused; an owner whose stored id is in the other of its two spellings succeeds, on the app on which the operator succeeds (fourth text, 2026-12-31). After each refusal: no rename, the bytes of before;
  - (fourth text, 2026-12-31) the action `:list` with a nonempty domain, from a user with a binary id who does not own the app, on an existing app whose file matches, is refused, and nothing is written: this is the outside action, and its mutant is in D3's order list; `:set_domain` with `nil` or an empty string, and `:remove_domain` with a domain are refused;
  - a rename that fails after the temporary file was written leaves the row read back, the count and the bytes as they were, and no temporary file; at the moment of the rename the table held the old row. *Wrong implementations that must fail:* the table changed before the rename; the write made in a second call; the file written before the refusal; the file written from an older row.
- [ ] TA2 *The race with a deploy, through the router.* (Second text, 2026-12-31: through the router, with the gate of D5.) Once for `PUT` and once for `DELETE`: the request passes the router's authorisation and is held after its first read of a row that names A; a deploy replaces A with B and runs to its end; the request is released. The answer is 200; the row names B with the edited domain (after the removal, B without a domain); A's count is unchanged, A is stopped, and the next render has a route to B and none to A (after the removal, none for the name). *Wrong implementation that must fail:* the read and write of `main`.
- [ ] TA3 *The row changed under the request, through the router.* (Second text, 2026-12-31.) For `PUT` and for `DELETE`, the request is held as in TA2, and then, as three separate cases: an operator's forced adoption gives the app another owner; the row is deleted; the row is deleted and created again by another owner. The request is released. In each of the six:
  - the complete answer, status, content type and body, equals the answer to the same request made when no app of that name exists;
  - the file's bytes (or its absence), the table and the count of every VM named are those of the moment before the release; no row was created; the reconciliation was not called.

  (Third text, 2026-12-31.) And the combined denial and conflict of D3, for `PUT` and for `DELETE`: the complete answer is that of a missing app, not a 500, and the bytes, both rows and the counts are those of before the release.

  Further: a call of `Domains` without `:actor` raises and reads nothing; the operator's own edit after the adoption succeeds. *Wrong implementations that must fail:* the edit applied to the current row without the actor; the operator passed in place of the actor in one of the two calls; a refusal that writes before it answers. The living scenarios "Previous VM adopted while waiting" and "Another app starts using the previous VM" pass as they do today.
- [ ] TA4 *Two names, one file.* (Second text, 2026-12-31; steer 8.) `Shop` of one owner on A, then `shop` of another owner on B, both written by `put`, so that the file holds `shop`. A set and a remove of `Shop`, by its owner and by the operator, are refused with `:row_identity`: the bytes, both rows and both counts are unchanged, and the rename is not called. (Third text, 2026-12-31.) A registry started on the same directory right after these refused attempts, before any edit of `shop`, holds `shop` alone, on B, as its `put` left it: a successful edit of the winner would hide an earlier overwrite, or fail the identity check itself. The byte checks right after each refusal stay. A set and a remove of `shop` then succeed, there or in a separate directory. An edit is refused in the same way when the file is absent and when it is no valid record. Through the router, the refused edit is the 500 of a failed write with its unchanged body, and the reconciliation is not called. *Wrong implementation that must fail:* step 4 removed (the start then finds `Shop` alone).
- [ ] TA5 *The refusals before the write.* (Second text, 2026-12-31.) N3 to N7 and N10, each with a registry write that fails the test when it is called. (Third text, 2026-12-31.) For a former owner who sets a name under no apex: the request passes the router's authorisation and is held by the gate of D5 before the real read of `Domains`; then the app is transferred, and the answer is 400, or it is deleted, and the answer is 404. Nothing is written in either.
- [ ] TA6 *The key of D5 is a test's alone.* (Second text, 2026-12-31.) No file under `lib/` writes `:mjolnir_domain_ops`; the test reads the sources.

## Gates

- [ ] G1 Mac: gateway, deploy and API suites over at least four seeds at both commits; the warning set compared with `warnings-4acf8ce9.txt`.
- [ ] G2 Linux, OTP 27, in the campaign's test VM (`. /srv/rehearsal/bin/env.sh`; tree `/srv/mj`): the three suites at each commit, the full tree once at the head, `MJOLNIR_API_PORT` set per run. (Second text, 2026-12-31.) The gate of D4 is that the three suites pass at each commit. Failures of the full tree that belong to the families failing on the base commit in that VM are listed apart, each with its family, and count neither for nor against the gate; a failure outside those families fails G2.
- [ ] G3 Code review before the rehearsal.

## Rehearsal, in the test VM

Snapshot `gateway-restructure-test-vm-2026-12-30`, `--memory 8192`. No KVM there: a previous VM is a stand-in process, as in the `RP` rehearsal. (Second text, 2026-12-31.) The precondition of D6 is read before every controller restart of the rehearsal and its value recorded.

- [ ] RH0 Save what the later lines go back to: a controller release built from the commit that A3 of `RP` records as live (the rollback target of D6), a copy of the deploy registry directory, and the fact that there is no `cert-requests.json`. (Second text, 2026-12-31.) When that commit is not yet known, the release live on production is used and RH4 is repeated before R1.
- [ ] RH1 The release of RH0: set and remove the domain of a test app whose row has the four guest fields. Record the row before and after; this is the base line, and it shows them erased.
- [ ] RH2 (Third text, 2026-12-31; D6.) Seed the four guest fields again. The release of this change, in this order, the row recorded just before and after each step and the publication after it:
  - set the domain by HTTP: the row differs from the row of just before in the domain and the time of update, and in nothing else;
  - a routed redeploy by `Runtime.start/4` in the running release, on the microkernel path, with a stand-in spawn and guest metadata equal to the seeded; it is confirmed and stops its previous stand-in: the row names the new stand-in B under the domain, and its VM, release and guest fields are those the deploy was given; its URL is `https://` and the stored domain, and equals the URL the deploy returned (fourth text, 2026-12-31: the URL is derived from the inherited domain, not given to the start);
  - remove the domain by HTTP: the row differs from the row of just before in the domain, now absent, and the time of update, and in nothing else; it names B.
- [ ] RH3 With the guest fields still as seeded: a set and a remove by a user after an operator's forced adoption to another owner give 404 and leave the row unchanged. The operator's own edit succeeds. (The adoption itself erases the guest fields, bead `mjolnir-08hs.29`; they are read before it.)
- [ ] RH4 The way back: the release of RH0 over the rows this change wrote, with no domain edit between the switch and its checks. It starts, reads the registry, confirms a publication, and a domain edit works as in RH1. Then forward again.

## Rollout

Run by the owner, or by the orchestrator under the grant on `mjolnir-08hs`, after G1 to G3 and RH0 to RH4. Not before A3 of `remove-elixir-gateway-parser` is done and recorded (D6).

- [ ] R0 (Second text, 2026-12-31.) The precondition of D6, read and recorded: the status, the allow-list, the absence of the requests file. If it does not hold, or the status cannot be read, the rollout stops here (steer 7). Then save a rollback set `/var/lib/mjolnir/rollback/domain-edit-<date>/` (0700 root): the path of the live controller release, a copy of the deploy registry directory, the answer of `GET /api/apps`, what every public host serves, the status as read, and `SUMS`. If RH4 was not made against this release, repeat it now. Kill the campaign's test VM.
- [ ] R1 (Second text, 2026-12-31.) The command of D6. While its build runs, the precondition of D6 is read a second time, as late as the build allows, and recorded with its time. From R0 to the end of R2 nobody changes the allow-list or the requests path.
- [ ] R2 Check: the controller is active and every VM re-attached; the call page answers 200; the next publication is confirmed as `unchanged` or `socket`; the apps of `GET /api/apps`, compared by name, equal those saved in R0; the public hosts serve as saved.
- [ ] R3 On the owner's test app, set the domain to its present value and read the row file: only the time of update differs from the copy of R0. The publication that follows is confirmed.
- [ ] R4 **Way back.** (Second text, 2026-12-31.) The precondition of D6, read again; when any check of it fails, the way back stops there. (Third text, 2026-12-31.) A failed check is no diagnosed sticky state, and a status that cannot be read diagnoses no damage: the runbook's branch for a status that finds no process is followed, and "Withdraw by hand" comes first where that reading prescribes it (D6). No domain is edited from here to the end of the checks. Activate the release recorded in R0 by the runbook's controller rollback (`docs/runbooks/application-releases.md`), check as R2. No file needs restoring (D6); the registry copy of R0 is evidence, not a step. Afterwards a domain edit of a microkernel app is followed by a redeploy of that app (D6).

## Afterwards

- [ ] O1 `docs/runbooks/application-releases.md`: a domain edit changes the row as it is; a 404 on an edit can mean the app changed owner; (third text, 2026-12-31) a 500 on every edit of one app, with `row_identity` in the log, means the app's stored record failed step 4 of D1, and has three causes to tell apart: the file is absent, it cannot be read or decoded, or it decodes to another name. Only the last means another app name is at that path (bead `mjolnir-08hs.30`); an absent file is repaired by a redeploy of the app (steer 11).
- [ ] O2 (Second text, 2026-12-31.) Beads: close on `mjolnir-08hs.28`; on `mjolnir-08hs.9` that D1 here is live; link `mjolnir-08hs.29` (an adoption erases the four guest fields) and `mjolnir-08hs.30` (two names, one file) from the closing note, with what this change did and did not do for each.
