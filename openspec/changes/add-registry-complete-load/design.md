# Design

Second text of this change, 2026-12-31, after advise round 1 (`reviews/2026-12-31-advise-1.md`, send-back, seven points and four should-change items) and steer 8 to 12. Places amended carry "(second text, 2026-12-31)"; the last section answers the review. The first text is commit `41aa736e`. `lib/`, `test/` and `scripts/` are those of `0bf37fbb`, and the line numbers are theirs.

The change was split out of `add-serialised-vm-stop` (node `mjolnir-08hs.9`) by point 15 of that change's `steer.md`, and is node `mjolnir-08hs.31`. There it was: the rule in D1, condition R13 of D8, commit 0 of D10, tasks B0, TB10 and RH10, and a precondition in D12, all of its second text (commit `9cf0042f`).

**Steer n** is point n of [`steer.md`](steer.md) of this directory (second text, 2026-12-31: the first text was written before it existed and cited other changes' steers). Every rule is stated here once (steer 4); [`proposal.md`](proposal.md), [`tasks.md`](tasks.md) and the [spec delta](specs/registry-complete-load/spec.md) cite decisions by number.

Words. **A** is the previous VM of a deploy, **B** the new one. **The registry** is the process `Mjolnir.Deploy.Registry`, which holds one row per app in a table and one JSON file per app in a directory. **An epoch** is the life of one registry process. **Routed** means: the row a deploy wrote has a domain and routes are enabled (`deploy/runtime.ex:507`). **A routed decision** is the part of a routed deploy that decides, under A's lock, whether to stop A (`runtime.ex:609–626`). **Fact n** is a numbered fact of the proposal. `DE` is `add-domain-edit-on-current-row`, `ST` is `add-serialised-vm-stop`, `RP` is `remove-elixir-gateway-parser`. **The store's design** is `openspec/changes/add-one-certificate-store/design.md`. Paths without a root are under `lib/mjolnir/`.

## D1. An incomplete load inhibits routed stops for its epoch

*Decided* (steer 1, 7, 9). A registry whose load was incomplete answers no write count for that epoch. A routed decision that cannot read the count keeps its previous VM, on `main` already (Fact 3), so this one answer is the whole mechanism.

- *How it is known* (second text, 2026-12-31; steer 9). The start creates the directory when it is absent and then lists it (`deploy/registry.ex:140–141`, `307–309`); a directory that cannot be created fails the start, as today. A load is **complete** when the listing succeeded and every file whose name ends in `.json` gave a row. It is **incomplete** when the listing failed, whatever the error, "does not exist" included, or when at least one such file was skipped: it could not be read, is not JSON, or is no valid record (`registry.ex:402–411`). The start records which, with the number of files skipped. A file whose name does not end in `.json` is not looked at, as today (`registry.ex:387`); the temporary file of a write ends in `.json.tmp` (`registry.ex:318`). A file that stays unreadable counts as much as one that fails once.
- *What it does.* While the load of this epoch was incomplete, `generation/1` answers `{:error, :incomplete_load}`, for every VM id, in place of a count and an epoch (`registry.ex:121–125`, `184–186`). Its type gains that answer. Nothing else changes: rows are read, written, listed and deleted as before, and the count is still kept.
- *What follows in a deploy.* The only reader is the routed decision, which reads the count last and treats every answer but a matching count and epoch as a reason to keep A (`runtime.ex:619`, `732–746`). So it sends no stop. What it does not reach is D2.
- *What the journal says.* At the start, one error line beside the lines of today: `Deploy.Registry: load incomplete (<n> skipped); previous VMs of routed deploys are kept until the registry starts with a complete load`. After a failed listing `<n>` is 0 and today's `Deploy.Registry could not list …` stands beside it. A complete load logs no such line.
- *How it ends.* Only with a start of the registry whose load is complete. Nothing during an epoch clears it: not a later write of the skipped app's name, not a delete, not a read.
- *What a restart of `Deploy.Registry` alone does* (second text, 2026-12-31; steer 8). The registry has a supervisor of its own (`deploy/supervisor.ex:24–29`). A new process builds its table from the files, with every count zero and a new epoch (`registry.ex:138–143`), and judges its own load. A routed decision whose count read has not yet succeeded then reads another epoch, or the error, and keeps. A decision whose read has already succeeded is not recalled by a restart. A clean start of the registry alone is enough for the decisions that follow it; a VM kept earlier is not looked at again.

*Not chosen: a second read of the epoch just before the stop is sent.* It moves the gap to after that read.
*Not chosen: clear the state when a later write replaces the skipped file.* The displacement of an earlier deploy in the same epoch was computed without that row.
*Not chosen: refuse to start, or refuse writes, on an incomplete load.* One bad file would then stop every deploy.

## D2. What this closes, and what it does not

**The schedule** is must-change 1 of `../add-serialised-vm-stop/reviews/2026-12-31-advise-1.md` (second text, 2026-12-31: the restart is put where the review of this change puts it). Apps J and H share VM A, which an adoption into a second app allows. H has a routed domain.

1. The registry starts. A read error skips J's file, with a warning; the table has H alone.
2. H is redeployed to B. The write displaces A, and `named`, computed over the rows of the table and the configured extra domains, is false (`registry.ex:256–303`).
3. The publication has no route for J, which is in no table, and confirms H at B. The decision reads A's state, passes its route checks, and reads a count that matches (`runtime.ex:613–619`).
4. Between that answer and the decision's last look at A's process (`vm.ex:518`), the registry restarts alone and loads J's file, and a publication routes J to A, which still runs.
5. The last look finds the same process. A is stopped (`vm.ex:519`), with a published route to it.

When the restart comes only after the stop, J's row comes back but A and its record of intent are gone, and a publication gives J no route (`vm.ex:2598–2608`, `2670–2672`; `gateway/routes.ex:405–416`, `588–603`): J has lost its VM and its route. In both forms `main` stops a VM that a stored record names. With D1, step 3 reads no count and no stop is sent.

**Not closed**, and not this change's:

1. (Second text, 2026-12-31; steer 8.) **The immediate stop.** A deploy whose row has no stored domain, or any deploy with routes disabled, stops its previous VM at once (`runtime.ex:507–514`, `582–584`, `874–895`). It reads neither the count nor `named`, so it stops a VM another app's row names even when that row is loaded. On `main` and after this change. Bead `mjolnir-08hs.32`.
2. (Second text, 2026-12-31.) **What completeness does not detect.** It counts failures the start saw. It does not see a record that loads and is stale, a valid record without a VM id, two files that decode to one app name, a listing that succeeds and is short, or a file that arrives after the start. A registry file changed by something other than the registry is the same case.
3. A `delete` whose file could not be removed, which leaves a file the table no longer has (`registry.ex:197–208`). No caller in `lib`.
4. A kept VM is not stopped later, and no earlier keep is retried (bead `mjolnir-migo`). The operator's way is D7.

## D3. The comparison of `deploy/registry.ex` with `87eec25f`

*Decided* (steer 2). `test/mjolnir/gateway/veto_test.exs:21–30` holds `deploy/registry.ex` byte-equal to commit `87eec25f` (line 25). The byte entry becomes a comparison with permitted hunks: a test builds the permitted file from `87eec25f`, each hunk put at the one place its surrounding lines name, and compares the whole with the file, as the same test file does for the router (`veto_test.exs:66–106`). It also holds altered files that must not pass, among them: the `generation` clause answering a count on an incomplete load; a hunk in another place; a file that is longer. Everything this change does not add stays held to `87eec25f`.

This change's hunks, by function: the spec of `generation/1` (`registry.ex:121–122`); `init/1`, which keeps the result of the load in the state and reads the `:ls` option (`:138–143`); the `generation` clause (`:184–186`); `load_from_disk/2` and `load_one/2`, which report what they skipped (`:383–411`).

**Beside `DE`** (second text, 2026-12-31; `DE` steer 14 and 16. The first text said `DE` lifts this comparison and re-tests L1 to L4; it does neither). `DE` also keeps the file compared, with permitted hunks of its own, P1 to P5 of its D3. The two sets stand side by side in one comparison. They share one place, the last line of `init/1` (`:143`), where each puts a member into the state; there the hunk of whichever change lands second is applied after the first's and has the text the first leaves as its context. Each change owes tests for its own rules only.

- *This change first* (steer 1). It builds the comparison; `DE` adds its hunks to it.
- *`DE` first.* `DE` has built the comparison with its hunks; this change adds its own.

Which case holds is read from `veto_test.exs` when the build starts, and the builder's report says which.

## D4. Tests: a rule binds by the mutants it must catch

*Decided* (steer 3). For every rule the design names a list of mutants. Each must fail a test in the commit that introduces the rule. A mutant is one named edit of that commit's code, made in the working tree and never committed. The builder chooses how a test observes. The builder's report has one row per mutant: the mutant, the test, the line of its failure. The code review checks the rows. A weak observation is a should-change of a later review; a rule with no mutant named, or a named mutant that no allowed test can catch, is a must-change. No race is forced with a sleep.

The rules are those of D1. They guard a route: a wrong answer stops a VM that a stored record names.

| | Rule | Where |
|---|---|---|
| L1 | A file ending in `.json` that gave no row makes the load incomplete, whatever the cause and wherever it comes in the listing | `registry.ex:402–411` |
| L2 | A listing that failed makes it incomplete, whatever the error; a directory created at the start, an empty one and one whose records all load are complete; other file names are not looked at | `registry.ex:383–396` |
| L3 | On an incomplete load `generation/1` answers the error for every VM id, for the whole epoch; on a complete load it answers as before | `registry.ex:184–186` |
| L4 | The start logs the line of D1 with the number skipped when the load is incomplete, and no such line when it is complete | new |

Mutants that must be caught:

- L1: an unreadable file not counted; a file that is not JSON not counted; a file that is no valid record not counted; only the first skipped file counted, seen in the number; (second text, 2026-12-31; steer 12) completeness taken from the last file alone, so that a bad file followed by a good one is complete, tried in both orders of the two files; a restart with one of two bad files repaired taken as complete.
- L2 (second text, 2026-12-31; steer 9): a failed listing not counted; a listing that answers "does not exist" not counted; an absent directory, created at the start and listed empty, counted as incomplete; a file ending in `.json.tmp` counted.
- L3: `generation/1` answering as on `main` after an incomplete load; the error answered only for a VM id that some row names; the state cleared by a `put` of the skipped app's name; cleared by any `put`; cleared by a `delete`; cleared by the first read; the error answered after a complete load; a restarted registry keeping the state of the process before it.
- L4: the line missing; the line logged on a complete load; the number wrong.

**The deploy test** (TL2; second text, 2026-12-31; steer 12). Two fixtures.

- *The keep.* Rows J and H both name A; the registry is started with J's file giving no row; H is redeployed to B through `Deploy.Runtime` and confirmed. No stop is sent to A. A does receive the read of its state, which comes before the count (`vm.ex:512–519`), so "nothing is sent" would be wrong. The mutant "`generation/1` answering as on `main`" must fail here: under it A is stopped. On the same fixture with J loaded A is kept as well, by `named`, before the count is read (`runtime.ex:606–607`); that shows the fixture and stops nothing.
- *The positive control.* A separate fixture: J absent, or on a third VM C; nothing but H's old row names A; every other condition of a stop passes; the load is complete. H is redeployed and A is stopped. With one unrelated bad file beside it, no stop is sent.

**The seam.** The registry already takes its directory as a start option (`registry.ex:131–136`). It gains one more, `:ls`, a function of the directory, by default `File.ls/1` (steer 7), through which a test gives an error, "does not exist" among them, and the two orders of two files. The supervisor starts the registry with no options (`deploy/supervisor.ex:24–29`) and nothing reads the option from the configuration. No other seam is added to `lib/`. A file "that cannot be read" must be one the test's user cannot read even as root: a directory with a name that ends in `.json` is one way.

**Existing tests.** The fixtures give `Registry.generation/2` of their own registry to the deploy (`test/support/gateway_cutover.ex:197`; `test/mjolnir/gateway/veto_deploy_test.exs:91`, `104`, `216`, `389`). They start registries on directories without a bad file and are expected to pass unchanged.

## D5. Order of commits

*Decided* (steer 4). One invariant binds, not a list: **every commit compiles with no warning that is not in `openspec/changes/remove-elixir-gateway-parser/logs/warnings-4acf8ce9.txt`, and passes the gateway, deploy and API suites on its own. A test, a fixture or a caller is changed in the commit that breaks it.** A missing entry in the inventory below is a should-change of a review.

One commit is expected: the rule in `deploy/registry.ex`, the comparison of D3, and the tests of D4 with their mutants shown. *Breaks:* the entry `lib/mjolnir/deploy/registry.ex` of `veto_test.exs:22–27`, which D3 replaces. Nothing else is expected to break.

## D6. Rehearsal, rollout and the way back

**Nothing on disk changes shape.** Whether the load was complete lives in memory, and this change writes no row. So the way back is the controller release that was live before.

**Order** (steer 1). This change's controller deploy comes after A3 of `RP` is done and recorded (`../remove-elixir-gateway-parser/rollout.md`, A2; its `tasks.md`, A3), and never stands in for it. It may share one controller deploy with another accepted and tested change. `ST` comes after this change and `DE`.

**The certificate-store precondition** (steer 5). An activation restarts the controller, and when its verification fails it restarts it once more, with the previous release; nothing between the two looks at the certificate requests (`scripts/cutover-release.sh:6`; `scripts/release_control.py:294–309`). The guard for that is bead `mjolnir-08hs.24`, and this change does not build it. The rollout has a precondition in its place:

- `CertRequests.status/0` gives the value `dormant` and `claimed: []`; `MJOLNIR_CERT_STORE_NAMES` is unset or empty in `/etc/mjolnir/env`; and `/etc/mjolnir/cert-requests.json` does not exist.
- It is read at entry, and a second time from a second shell while the build of the deploy runs. From the first read to the end of the rollout nobody changes the allow-list or the requests path.
- (Second text, 2026-12-31.) `scripts/deploy.sh` goes from its build straight to the activation and has no pause (`deploy.sh:106–114`). So the second read is made early in the build, and when it fails, or is not made before the build ends, the operator interrupts the deploy driver while the build still runs; no activation is then issued. Once the build has ended nothing stops the activation. An operator who cannot be sure of making the read in time does not start the deploy.
- When a name is on the allow-list, or the file exists, this change is not deployed until `mjolnir-08hs.24` has landed. When the status cannot be read, zero claims are not inferred and the deploy does not start.
- The same precondition governs a rollback of the controller.

In that state neither sticky reason of the certificate store can arise during the deploy: `unreadable` needs a damaged file at the requests path, and `lost` needs a published real claim (the store's design, lines 409–412 and 458), and a `dormant` controller writes no file and admits no request (line 266). A precondition that fails is not one of those two states diagnosed: any failed check stops the step, and a status that cannot be read diagnoses no damage by itself. The runbook's branch for a status that finds no process says what to read next (`docs/runbooks/application-releases.md:846–865`). Under `unreadable` or `lost` there is no restart, no deploy and no rollback, and "Withdraw by hand" of the runbook comes first (its lines 17–31 and 864–882).

**The registry precondition** (second text, 2026-12-31; steer 10). The journal of the running controller, for its present service invocation and reaching back to that invocation's start, has none of the three lines:

`journalctl -u mjolnir -o cat _SYSTEMD_INVOCATION_ID="$(systemctl show mjolnir -p InvocationID --value)" | grep -E 'Deploy[.]Registry (skipping|could not list)|Deploy[.]Registry: load incomplete'`

When the journal no longer reaches back to the start of that invocation, the precondition cannot be read and counts as failed. When it has one of the lines, or cannot be read, this change is not deployed, the finding goes to the owner, and the rollout stops there. **The rollout repairs no registry.** Repair is the procedure of D7, on an occasion of its own, and the rollout begins again at R0 after it.

**The hold** (second text, 2026-12-31; steer 11). From R0 to the end of the rollout, and from the decision to roll back until its checks are done, no app is deployed and no domain is edited, except the one test redeploy of R3. Nothing enforces this: it is a rule for the operator of the rollout, written at R0, R1 and R4. It covers the activation and the automatic return to the previous release that a failed activation makes (`release_control.py:294–309`). Before the hold ends, three things are verified of the release that is then active: its start has none of the three lines; its rows, compared app by app, equal the last completed state; the routes serve as in that state. The last completed state is the one saved in R0 until R3 has written, and afterwards R0 with the test app on the VM R3 actually left. While a check fails, the hold stays.

**No return to the old controller with a known registry fault** (second text, 2026-12-31; steer 11). The old controller skips a bad file and stops as `main` does. When R2 fails because the new start has one of the three lines, the release of this change stays active, which keeps where the old one would stop, the hold stays, and D7 is followed. A rollback is made only when the registry's load is known to be complete, or for a fault that is not the registry's.

**Deploy command.** `MJOLNIR_CALL_ARTIFACT=/var/lib/mjolnir/call-artifacts/<build_id> MJOLNIR_CALL_ARTIFACT_SHA256=<sha256> MJOLNIR_REQUIRE_CALL_PAGE=1 ./scripts/deploy.sh root@45.76.77.97 --app-only`, with build and digest from `clients/call-crypto/logs/artifacts/`. The call page is enabled on production, and a controller release without the page artifact refuses to start. The gateway is not deployed by this change. The campaign's test VM is killed before the deploy (`mjolnir-08hs.20`).

**The rehearsal** runs in the campaign's test VM, which has no KVM. A previous VM there is a stand-in process, and a deploy is `Mjolnir.Deploy.Runtime.start/4` called in the running release with `spawn`, `get_ticket` and `exec` replaced, as `../remove-elixir-gateway-parser/rehearsal.md:56` records. A stand-in is a process of the node: a restart of the controller ends it, and it is started and registered again before the next line that needs it. A restart of the registry process alone ends no stand-in (second text, 2026-12-31). The lines are in the tasks.

## D7. What a deployer and an operator see when a file stays unreadable

On production, with this change live and one registry file that no start can load, no routed decision sends a stop.

- **The deployer, with this change alone** (steer 6; second text, 2026-12-31). The deploy says what `main` says for every kept VM (`runtime.ex:782–809`, `861–863`): `route: "pending"`, and the sentence "the route is not confirmed; previous VM <id> may still be running. Check that no route or app still uses it before mj kill <id>. Until then both versions can run, including scheduled jobs against a shared database." No stop was issued, and both versions may run; after several redeploys more than two may. The sentence names no reason, and the same result comes from every other keep, a previous VM that is already dead among them. Only when the keep came from the count is it known that the earlier route checks had passed, and the deploy does not say which keep it was.
- **The deployer, once `ST` is live.** The word `registry`, and `ST`'s sentence for a VM kept after a confirmed route (its D7). Not defined here.
- **The journal.** At each start of the registry: the warning or the listing error of today, and the error line of D1. Per kept VM: `Deploy.Runtime: <app> the route is not confirmed; previous VM <id> may still be running. …` (`runtime.ex:789`).
- **The operator's procedure** (second text, 2026-12-31; steer 10). It is its own occasion, not a step of a rollout.
  1. *Hold.* No app is deployed and no domain is edited until step 7 is done. Gets and puts go on working on an incomplete load, and a partial table can show an app as missing; that is why writers are kept quiet.
  2. *The protected copy first.* A directory `0700 root` with a copy of the whole registry directory and the lines the expression of D6 finds. Nothing is changed before it exists.
  3. *What is true now, for each path a warning names.* A warning is evidence of the start that wrote it. Since then a restart of the registry alone may have loaded the file, or a write may have replaced it. So the file is read as it is now; the row of its app is read from the running controller; and what depends on them is listed: the VM the record names, every other row and extra that names that VM, the routes to it. **A file is never moved on the evidence of an old warning alone.**
  4. *A listing error names no file.* The access to the directory is repaired, and the expected records are verified one by one against the files: none can pass unlooked at.
  5. *Repair.* The originals stay in the copy. A record that is active, one whose app or VM is in use, is repaired in place. Only a record verified to be inactive is moved, and it is moved into the protected copy's directory, not deleted.
  6. *While anything is unresolved,* a file that cannot be read or an owner or a use of a VM that is not known, the procedure stops there. The VMs it may concern are not stopped: no deploy of an app that may share one, no `mj kill`.
  7. *A clean start.* The controller is restarted under the certificate-store precondition of D6, and the expression of D6 finds nothing for the new invocation. Then the base line is taken again: the apps, the rows and what every public host serves.
  8. *Kept VMs.* Each VM the journal names as kept since the bad start is looked at again, with writers still quiet: its process, its record in the state store, the rows and routes that name it. Only one that nothing names is killed.

## Unverified

Read from the code and the reviews, not run. No suite, build or host was used for this text.

- Whether production has a registry file that is skipped at a start. The rollout reads the journal (R0); this text did not.
- That the hunks can each be placed by their surrounding lines in `87eec25f`'s file is the review's finding (its note on D3), not tried here. That the shared line of `init/1` takes both changes' hunks one after the other was not tried.
- That a directory named `x.json` gives a read error under root on the Linux gate is the expected behaviour of `File.read/1`, not run.
- That each mutant of D4 can be caught is the review's finding for the first text's lists; the mutants the second text adds were not tried. A mutant that no observation catches is reported, not dropped.
- (Second text, 2026-12-31.) That `_SYSTEMD_INVOCATION_ID` with `systemctl show -p InvocationID` selects exactly the lines of the present run of `mjolnir.service` on that host is how journald is documented, not tried there.
- (Second text, 2026-12-31.) That interrupting the local deploy driver during the remote build issues no activation was read from `scripts/deploy.sh:104–114`, where the activation is a later command of the same script; what the interrupted build unit leaves on the host was not looked at.
- The exact command of the runbook's controller rollback is cited, not restated.

## Answers to advise round 1

(Second text, 2026-12-31.) `reviews/2026-12-31-advise-1.md`; steer 8 to 12. The cited code was read before each answer.

**Must change**

1. *Taken (steer 8).* The proposal's "Why", "What" and Fact 4 speak of routed deploys; D1 limits the restart to a decision whose count read has not yet succeeded; D2, limit 1, names the immediate stop with bead `mjolnir-08hs.32`. Read: `deploy/runtime.ex:498–514`, `580–584`, `606–626`, `874–896`.
2. *Taken (steer 8).* D2's schedule has the restart and the publication between the matching count and the last look at A's process; the later restart is the second form, in which J loses its route. Read: `vm.ex:506–526`, `2596–2609`, `2668–2673`; `gateway/routes.ex:403–417`, `586–604`.
3. *Taken (steer 9).* D1, "How it is known"; L2 and its mutants; TL1. The exception for "does not exist" is gone. Read: `deploy/registry.ex:138–143`, `305–309`, `383–396`.
4. *Taken (steer 12).* D4, "The deploy test": "no stop is sent", the shared fixture as the keep, a separate positive control; the spec's two stop examples carry its conditions.
5. *Taken (steer 10).* The rollout repairs nothing (D6, "The registry precondition"; task R0). D7 has the procedure: the copy first, writers quiet, what is true now, originals kept, an active record repaired in place, only a verified inactive record moved, a stop while anything is unresolved. RH2 uses the known spare fixture.
6. *Taken (steer 10).* D6 scopes the journal to the service invocation and uses the review's expression; D7 steps 4 and 7: a listing error names no file, a clean controller start, the base line again.
7. *Taken (steer 11).* D6, "The hold" and "No return to the old controller with a known registry fault"; tasks R0, R1, R2 and R4. Read: `scripts/release_control.py:290–310`.

**Should change**

- *D7's accuracy: taken.* The steer is cited; no stop is issued and both versions may run; a dead previous VM reaches the same result; more than two may be left; only a keep from the count implies the route checks passed.
- *The L1 mutant: taken.* D4, with both orders and the restart with one of two files repaired; the `:ls` seam is therefore added, not optional.
- *The rehearsal lines: taken.* D6 and tasks RH2, RH3 and R3.
- *The second certificate read: taken.* D6: the driver is interrupted during the build, or the deploy is not started.

**Notes.** What completeness does not detect, and that a clean registry-only start is enough for later decisions with no retry of earlier keeps, are in D2 and D1. **Beside the review:** D3 says how this change's hunks and `DE`'s stand side by side (`DE` steer 14 and 16).
