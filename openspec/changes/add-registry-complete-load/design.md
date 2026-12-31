# Design

Second text of this change, 2026-12-31, after advise round 1 (`reviews/2026-12-31-advise-1.md`, send-back, seven points and four should-change items) and steer 8 to 12. Places amended carry "(second text, 2026-12-31)"; the last section answers the review. The first text is commit `41aa736e`. `lib/`, `test/` and `scripts/` are those of `0bf37fbb`, and the line numbers are theirs.

Third text, 2026-12-31, after advise round 2 (`reviews/2026-12-31-advise-2.md`, send-back, five points, four of them repeats, all in the rollout and the recovery) and steer 14 to 20. The review confirmed the rule, and D1 to D5 are as they were, but for one boundary in D1 that the review asked to be carried into the journal line and the spec. D6's rollout is rewritten and shorter; the operator's repair procedure left D7 for bead `mjolnir-08hs.33` (steer 14). Places amended carry "(third text, 2026-12-31)"; the last section answers the review.

The change was split out of `add-serialised-vm-stop` (node `mjolnir-08hs.9`) by point 15 of that change's `steer.md`, and is node `mjolnir-08hs.31`. There it was: the rule in D1, condition R13 of D8, commit 0 of D10, tasks B0, TB10 and RH10, and a precondition in D12, all of its second text (commit `9cf0042f`).

**Steer n** is point n of [`steer.md`](steer.md) of this directory (second text, 2026-12-31: the first text was written before it existed and cited other changes' steers). Every rule is stated here once (steer 4); [`proposal.md`](proposal.md), [`tasks.md`](tasks.md) and the [spec delta](specs/registry-complete-load/spec.md) cite decisions by number.

Words. **A** is the previous VM of a deploy, **B** the new one. **The registry** is the process `Mjolnir.Deploy.Registry`, which holds one row per app in a table and one JSON file per app in a directory. **An epoch** is the life of one registry process. **Routed** means: the row a deploy wrote has a domain and routes are enabled (`deploy/runtime.ex:507`). **A routed decision** is the part of a routed deploy that decides, under A's lock, whether to stop A (`runtime.ex:609–626`). **Fact n** is a numbered fact of the proposal. `DE` is `add-domain-edit-on-current-row`, `ST` is `add-serialised-vm-stop`, `RP` is `remove-elixir-gateway-parser`. **The store's design** is `openspec/changes/add-one-certificate-store/design.md`. Paths without a root are under `lib/mjolnir/`.

## D1. An incomplete load inhibits routed stops for its epoch

*Decided* (steer 1, 7, 9). A registry whose load was incomplete answers no write count for that epoch. A routed decision that cannot read the count keeps its previous VM, on `main` already (Fact 3), so this one answer is the whole mechanism.

- *How it is known* (second text, 2026-12-31; steer 9). The start creates the directory when it is absent and then lists it (`deploy/registry.ex:140–141`, `307–309`); a directory that cannot be created fails the start, as today. A load is **complete** when the listing succeeded and every file whose name ends in `.json` gave a row. It is **incomplete** when the listing failed, whatever the error, "does not exist" included, or when at least one such file was skipped: it could not be read, is not JSON, or is no valid record (`registry.ex:402–411`). The start records which, with the number of files skipped. A file whose name does not end in `.json` is not looked at, as today (`registry.ex:387`); the temporary file of a write ends in `.json.tmp` (`registry.ex:318`). A file that stays unreadable counts as much as one that fails once.
- *What it does.* While the load of this epoch was incomplete, `generation/1` answers `{:error, :incomplete_load}`, for every VM id, in place of a count and an epoch (`registry.ex:121–125`, `184–186`). Its type gains that answer. Nothing else changes: rows are read, written, listed and deleted as before, and the count is still kept.
- *What follows in a deploy.* The only reader is the routed decision, which reads the count last and treats every answer but a matching count and epoch as a reason to keep A (`runtime.ex:619`, `732–746`). So it sends no stop. What it does not reach is D2.
- *What the journal says.* At the start, one error line beside the lines of today: `Deploy.Registry: load incomplete (<n> skipped); a routed deploy that has not yet read its write count keeps its previous VM, until the registry starts with a complete load` (third text, 2026-12-31; round 2, should-change 1: the line said that previous VMs "are kept", which is not so for a decision whose read had already succeeded). After a failed listing `<n>` is 0 and today's `Deploy.Registry could not list …` stands beside it. A complete load logs no such line.
- *How it ends.* Only with a start of the registry whose load is complete. Nothing during an epoch clears it: not a later write of the skipped app's name, not a delete, not a read.
- *What a restart of `Deploy.Registry` alone does* (second text, 2026-12-31; steer 8). The registry has a supervisor of its own (`deploy/supervisor.ex:24–29`). A new process builds its table from the files, with every count zero and a new epoch (`registry.ex:138–143`), and judges its own load. A routed decision whose count read has not yet succeeded then reads another epoch, or the error, and keeps. A decision whose read has already succeeded is not recalled by a restart; that includes one whose answer the old process had sent and which still waits in the caller's mailbox (third text, 2026-12-31). A clean start of the registry alone is enough for the decisions that follow it; a VM kept earlier is not looked at again.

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
4. A kept VM is not stopped later, and no earlier keep is retried (bead `mjolnir-migo`). Looking at such a VM is the operator's, under bead `mjolnir-08hs.33` (third text, 2026-12-31; steer 14: this pointed at D7's procedure).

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
- It is read at entry, and a second time before the controller restarts (below). From the first read to the end of the rollout nobody changes the allow-list or the requests path.
- **The second read** (third text, 2026-12-31; steer 18; round 2 point 1). `scripts/deploy.sh` goes from its build straight to the activation (`deploy.sh:107–114`), and it is the local driver that issues the activation. As soon as the remote build unit `mjolnir-build-<release>` runs, the local driver is stopped with `SIGSTOP`. The remote build goes on, and no activation can be issued. The status is then read under a time limit of thirty seconds, because `CertRequests.status/0` has none of its own (`gateway/cert_requests.ex:521`). On a pass within the limit the driver is continued. On anything else, a failed check, a status that cannot be read or the limit, the driver is killed while it is still stopped, and no activation was issued. An operator who cannot stop the driver while the build runs does not start the deploy.
- **A retained release has no build** (steer 18): for the way back, and for any plain restart, the read is made under the same limit immediately before the command that restarts.
- When a name is on the allow-list, or the file exists, this change is not deployed until `mjolnir-08hs.24` has landed. When the status cannot be read, zero claims are not inferred and the deploy does not start.

In that state neither sticky reason of the certificate store can arise during the deploy: `unreadable` needs a damaged file at the requests path, and `lost` needs a published real claim (the store's design, lines 409–412 and 458), and a `dormant` controller writes no file and admits no request (line 266). A precondition that fails is not one of those two states diagnosed: any failed check stops the step, and a status that cannot be read diagnoses no damage by itself. The runbook's branch for a status that finds no process says what to read next (`docs/runbooks/application-releases.md:846–865`). Under `unreadable` or `lost` there is no restart, no deploy and no rollback, and "Withdraw by hand" of the runbook comes first (its lines 17–31 and 864–882).

**The registry precondition** (third text, 2026-12-31; steer 10, 15, 17; round 2 point 4 and should-change 2). Four things are recorded of the running controller, each apart, because the last step of a search that finds nothing looks the same as a search that did not run:

1. the invocation id, `systemctl show mjolnir -p InvocationID --value`, which is not empty;
2. that the journal of that invocation was read without error, and that its earliest line is from the invocation's start (against `ExecMainStartTimestamp` of the unit);
3. the number of its lines that match `Deploy[.]Registry (skipping|could not list)|Deploy[.]Registry: load incomplete`, which is zero. A restart of the registry alone shares the invocation, so a line from before such a restart counts;
4. **files against rows.** Each file of the registry directory whose name ends in `.json` has exactly one live row, of the app the file names, and each live row has its file. A clean journal does not show this on a controller without this change, which takes a listing's "does not exist" for an empty directory and says nothing (`deploy/registry.ex:390–391`).

The selection is `journalctl -u mjolnir -o cat _SYSTEMD_INVOCATION_ID=<id>`. The four together are **the base line check**.

**A finding** (steer 15) is: a matching line; an empty id, a failed read, or a journal that does not reach the invocation's start; or a mismatch of files and rows. With a finding at R0 this change is not deployed and the rollout ends with production as it was. Before the hold ends there, the finding is reported to the owner with the files concerned and the VMs their records name. That report is the hand-over: the controller then running behaves as `main` does today. **The rollout repairs no registry**, and no step of it moves, deletes, restores or edits a registry file. Repair is bead `mjolnir-08hs.33`, on an occasion of its own, and the rollout begins again at R0 after it.

**The hold** (third text, 2026-12-31; steer 11, 13, 16; round 2 point 3). While it stands nobody makes a registry write: no deploy, no domain edit, no adoption, no deletion of an app. The one exception is the test redeploy of R3. Nothing enforces it: it is the operator's rule. It stands from R0 until one of the ends the table below names, through the activation and through the automatic return that a failed activation makes (`release_control.py:294–309`), and again from the decision to roll back until that rollback's checks pass.

**The base line** (steer 20; round 2 point 5) is the rows of the registry, as the running controller lists them, and what every public host serves. It is recorded at R0. Under one continuous hold it changes only by what R3 actually wrote: the test app's row as it then is, with its VM, its URL and its backend. When the hold has ended and is taken again for a rollback, the base line check is made and a new base line recorded first, and the rollback is compared with that one.

**After the deploy** (third text, 2026-12-31; steer 19; round 2 point 2). Two things are read before anything else: what the activation unit `mjolnir-release-<release>` reported, and which release is active. Then one row applies.

| Case | How it is known | What follows |
|---|---|---|
| Verified candidate | the activation reports its verification passed, and the active release is the candidate | R2. When R2 passes: R3, its checks, and the hold ends. When R2 finds a registry finding: the candidate stays, because it keeps where the earlier release would stop; no R3 and no rollback; the hold stays and the finding goes to the owner. This holds also when something else fails beside it. When R2 fails without a registry finding: R4. |
| Automatic return, clean | the activation reports a failed verification and its return, the active release is the one of R0, and under the hold the base line check passes and rows and routes equal the base line | No R3: a stop there would be the earlier code's. The rollout has failed, and the hold ends. |
| Automatic return, registry finding | as above, and the base line check has a finding | No R3. The hold stays, and the finding goes to the owner with the files and the VMs. |
| Uncertain | the report is missing or contradicts the active release; the active release is neither of the two; or a check cannot be read | No R3 and no further restart. The hold stays, and the matter goes to the owner. |

(The second text's "No return to the old controller with a known registry fault" is the first row; its exception "or for a fault that is not the registry's" is gone.)

**Deploy command.** `MJOLNIR_CALL_ARTIFACT=/var/lib/mjolnir/call-artifacts/<build_id> MJOLNIR_CALL_ARTIFACT_SHA256=<sha256> MJOLNIR_REQUIRE_CALL_PAGE=1 ./scripts/deploy.sh root@45.76.77.97 --app-only`, with build and digest from `clients/call-crypto/logs/artifacts/`. The call page is enabled on production, and a controller release without the page artifact refuses to start. The gateway is not deployed by this change. The campaign's test VM is killed before the deploy (`mjolnir-08hs.20`).

**The rehearsal** runs in the campaign's test VM, which has no KVM. A previous VM there is a stand-in process, and a deploy is `Mjolnir.Deploy.Runtime.start/4` called in the running release with `spawn`, `get_ticket` and `exec` replaced, as `../remove-elixir-gateway-parser/rehearsal.md:56` records. A stand-in is a process of the node: a restart of the controller ends it, and it is started and registered again before the next line that needs it. A restart of the registry process alone ends no stand-in (second text, 2026-12-31). The lines are in the tasks.

## D7. What a deployer and the journal show when a file stays unreadable

On production, with this change live and one registry file that no start can load, no routed decision sends a stop.

- **The deployer, with this change alone** (steer 6; second text, 2026-12-31). The deploy says what `main` says for every kept VM (`runtime.ex:782–809`, `861–863`): `route: "pending"`, and the sentence "the route is not confirmed; previous VM <id> may still be running. Check that no route or app still uses it before mj kill <id>. Until then both versions can run, including scheduled jobs against a shared database." No stop was issued, and both versions may run; after several redeploys more than two may. The sentence names no reason, and the same result comes from every other keep, a previous VM that is already dead among them. Only when the keep came from the count is it known that the earlier route checks had passed, and the deploy does not say which keep it was.
- **The deployer, once `ST` is live.** The word `registry`, and `ST`'s sentence for a VM kept after a confirmed route (its D7). Not defined here.
- **The journal.** At each start of the registry: the warning or the listing error of today, and the error line of D1. Per kept VM: `Deploy.Runtime: <app> the route is not confirmed; previous VM <id> may still be running. …` (`runtime.ex:789`).

(Third text, 2026-12-31; steer 14.) Repairing such a registry is a separate occasion, under bead `mjolnir-08hs.33`. The eight steps the second text had here are no part of this contract.

## Unverified

Read from the code and the reviews, not run. No suite, build or host was used for this text.

- Whether production has a registry file that is skipped at a start. The rollout reads the journal (R0); this text did not.
- That the hunks can each be placed by their surrounding lines in `87eec25f`'s file is the review's finding (its note on D3), not tried here. That the shared line of `init/1` takes both changes' hunks one after the other was not tried.
- That a directory named `x.json` gives a read error under root on the Linux gate is the expected behaviour of `File.read/1`, not run.
- That each mutant of D4 can be caught is the review's finding for the first text's lists; the mutants the second text adds were not tried. A mutant that no observation catches is reported, not dropped.
- (Second text, 2026-12-31.) That `_SYSTEMD_INVOCATION_ID` with `systemctl show -p InvocationID` selects exactly the lines of the present run of `mjolnir.service` on that host is how journald is documented, not tried there.
- (Third text, 2026-12-31.) That a local driver stopped with `SIGSTOP` issues no activation while its running `ssh` child goes on carrying the build was read from `scripts/deploy.sh:107–114`, where the activation is a later command of the same script; it was not tried. Nor was what a driver killed in that state leaves on the host, or that `ExecMainStartTimestamp` and the earliest journal line of an invocation can be compared as D6 says.
- (Third text, 2026-12-31.) How the activation unit words a passed verification and a return was not read out of a run; D6 names what is read, and the tasks record the lines seen.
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

## Answers to advise round 2

(Third text, 2026-12-31.) `reviews/2026-12-31-advise-2.md`; steer 14 to 20. Read before the answers: `scripts/deploy.sh:100–116`; `deploy/registry.ex:105`, `386–392`.

**Must change**

1. *Taken (steer 18).* D6, "The second read" and "A retained release has no build"; tasks R1 and R4.
2. *Taken (steer 19).* D6, "After the deploy", the table of four cases; the "or" is removed. Tasks R2 and R3.
3. *Taken (steer 14, 15, 16).* The hold names every registry write, adoption and deletion among them (D6, "The hold"). The cleanup the review's schedule runs through is no longer in this contract (D7; bead `mjolnir-08hs.33`). A finding at R0 is handed to the owner before the hold ends (D6, "A finding").
4. *Taken (steer 17).* D6, "The registry precondition", item 4: files against rows. Task R0.
5. *Taken (steer 20).* D6, "The base line". Tasks R3 and R4.

**Should change**

- *The successful-read boundary: taken.* D1's journal line and its sentence on a restart; the spec's requirement.
- *The id, the read and the coverage apart from the count: taken.* D6, "The registry precondition", items 1 to 3; a registry-only restart shares the invocation.
- *The test app's resulting row: taken.* D6, "The base line"; task R3. No step of the rollout touches a registry file (D6, "A finding").

**What left with the procedure** (steer 14): D7's steps; the last part of rehearsal line RH2, which followed them; the runbook entry of O1; the proposal's pointers.
