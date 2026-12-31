# Design

First text of this change, 2026-12-31. It was split out of `add-serialised-vm-stop` (node `mjolnir-08hs.9`) by point 15 of that change's `steer.md`, and is node `mjolnir-08hs.31`. There it was: the rule in D1 ("The rule: an incomplete load inhibits routed stops"), condition R13 of D8, commit 0 of D10, tasks B0, TB10 and RH10, and a precondition in D12, all of the second text (commit `9cf0042f`). The decisions are numbered from D1 here. Written against `main` at `7b65502a`; `lib/`, `test/` and `scripts/` are those of `0bf37fbb`, and the line numbers are theirs.

This directory has no `steer.md`. The decisions that govern it are written out where they apply, each marked *Decided*, with the place it was decided. Every rule is stated here once; [`proposal.md`](proposal.md), [`tasks.md`](tasks.md) and the [spec delta](specs/registry-complete-load/spec.md) cite decisions by number.

Words. **A** is the previous VM of a deploy, **B** the new one. **The registry** is the process `Mjolnir.Deploy.Registry`, which holds one row per app in a table and one JSON file per app in a directory. **An epoch** is the life of one registry process. **Routed** means: the row a deploy wrote has a domain and routes are enabled (`deploy/runtime.ex:507`). **Fact n** is a numbered fact of the proposal. `DE` is `add-domain-edit-on-current-row`, `ST` is `add-serialised-vm-stop`, `RP` is `remove-elixir-gateway-parser`. **The store's design** is `openspec/changes/add-one-certificate-store/design.md`. Paths without a root are under `lib/mjolnir/`.

## D1. An incomplete load inhibits routed stops for its epoch

*Decided* (`ST` steer 9 and 16; shipped as its own change by `ST` steer 15). A registry whose load was incomplete answers no write count for that epoch. A deploy that cannot read the count keeps its previous VM, on `main` already (Fact 3), so this one answer is the whole mechanism.

- *How it is known.* A load is **complete** when the directory could be listed, or does not exist, and every file whose name ends in `.json` gave a row. It is **incomplete** when the listing failed with anything but "does not exist" (`deploy/registry.ex:393–394`), or when at least one such file was skipped: it could not be read, is not JSON, or is no valid record (`registry.ex:402–411`). The start records which, with the number of files skipped. A file whose name does not end in `.json` is not looked at, as today (`registry.ex:387`); the temporary file of a write ends in `.json.tmp` (`registry.ex:318`). A file that stays unreadable counts as much as one that fails once: the registry cannot tell them apart (*decided*, `ST` steer 16).
- *What it does.* While the load of this epoch was incomplete, `generation/1` answers `{:error, :incomplete_load}`, for every VM id, in place of a count and an epoch (`registry.ex:121–125`, `184–186`). Its type gains that answer. Nothing else changes: rows are read, written, listed and deleted as before, and the count is still kept.
- *What follows in a deploy.* The only reader is the routed cutover, which reads the count last, under A's lock, and treats every answer but a matching count and epoch as a reason to keep A (`deploy/runtime.ex:619`, `732–746`). So every routed deploy that displaced a distinct VM, and would have stopped it, keeps it. A deploy without a routed domain stops its previous VM at once and reads no count (`runtime.ex:507–513`); the rule does not reach it (D2).
- *What the journal says.* At the start, one error line beside the warning per file that exists today: `Deploy.Registry: load incomplete (<n> skipped); previous VMs of routed deploys are kept until the registry starts with a complete load`. When the listing failed, `<n>` is 0 and today's line `Deploy.Registry could not list …` stands beside it. A complete load logs no such line. What the deployer reads is D7.
- *How it ends.* Only with a start of the registry whose load is complete (*decided*, `ST` steer 16). Nothing during an epoch clears it: not a later write of the skipped app's name, not a delete, not a read.
- *What a restart of `Deploy.Registry` alone does, in every case.* The registry has a supervisor of its own (`deploy/supervisor.ex:24–29`). A new process builds its table from the files, with every count zero and a new epoch (`registry.ex:138–143`), and judges its own load. A deploy that holds a displacement of the earlier epoch then reads another epoch, or the error, and keeps.

*Not chosen: a second read of the epoch just before the stop is sent.* It moves the gap to after that read (`ST` steer 9).
*Not chosen: clear the state when a later write replaces the skipped file.* The displacement of an earlier deploy in the same epoch was computed without that row.
*Not chosen: refuse to start, or refuse writes, on an incomplete load.* One bad file would then stop every deploy, where the rule costs only the stop of a previous VM.
*Not chosen: tell a transient failure from a permanent one.* The registry has one read to go by.

## D2. What this closes, and what it does not

**The schedule** is must-change 1 of `../add-serialised-vm-stop/reviews/2026-12-31-advise-1.md`. Apps J and H share VM A, which an adoption into a second app allows.

1. The registry starts. A read error skips J's file, with a warning; the table has H alone (`registry.ex:402–411`).
2. H is redeployed to B. The write displaces A, and `named`, which is computed over the rows of the table, is false (`registry.ex:256–277`).
3. The publication has no route for J, because J is in no table. It confirms H at B. The count of A matches. A is stopped (`runtime.ex:609–626`).
4. Later the registry restarts, alone or with the controller, and reads J's file. The next publication routes J to A.

On `main` step 3 stops a VM that a stored record names. The review's version holds the decision before its last look at A's process and makes step 4 happen there, so that J is routed to A while A is being stopped; that needs no write and no edit by hand. With D1, step 3 reads no count and keeps A.

**Why the count is the right place.** `named` and the count are true of the table. They are true of the stored records only when every record is in the table. D1 makes the count unreadable exactly when that is not known.

**Not closed**, and not this change's:

1. An app without a routed domain, whose previous VM is stopped at once without the count (`runtime.ex:511`). If that VM is shared with a skipped row, it is stopped.
2. A registry file changed by something other than the registry, after a complete load.
3. A `delete` whose file could not be removed, which leaves a file the table no longer has (`registry.ex:197–208`). No caller in `lib`.
4. A kept VM is not stopped later (bead `mjolnir-migo`). The operator's way out is D7.

## D3. The comparison of `deploy/registry.ex` with `87eec25f`

`test/mjolnir/gateway/veto_test.exs:21–30` holds four files byte-equal to commit `87eec25f`, `deploy/registry.ex` among them (line 25). This change edits that file, so the entry cannot stay as it is.

**This change replaces the byte entry by a comparison with permitted hunks.** `deploy/registry.ex` leaves the list of line 22–27. In its place a test builds the permitted file from `87eec25f`, each hunk of this change put at the one place that its surrounding lines name, and compares the whole with the file, as the same test file does for the router (`veto_test.exs:66–106`). The test also holds altered files that must not pass, among them: the `generation` clause answering a count on an incomplete load; a hunk in another place; a file that is longer. So every line of the file that this change does not add stays held to `87eec25f`, and what the hunks add is held by the mutants of D4.

*Not chosen: lift the comparison of the whole file here.* The condition under which a comparison may be lifted (`DE` steer 2, `ST` steer 5) asks, in the lifting commit, for a test and a caught mutant for every condition the file guards. For this file those are the twelve of `DE` D3 and more. That is `DE`'s work, and doing it here would make this change as large as `DE`.

**Order with `DE`,** which lifts the comparison of the same file. Neither change needs the other's code, and nothing in the code gives a reason for an order. This text assumes that this change lands first.

- *This change first (assumed).* `DE` finds no byte entry for `deploy/registry.ex` and the hunk comparison instead. It lifts that comparison in the commit of its own D4 that lifted the entry, under its own condition. The tests of D4 here are then among the tests that file has, and the conditions L1 to L4 are among those the file guards. `DE`'s line numbers for `registry.ex` are those of `0bf37fbb` and move by this change's hunks. `DE`'s text does not say this yet.
- *`DE` first.* This change finds `deploy/registry.ex` compared with nothing. It builds no hunk comparison, and adds its rule under the condition `DE` used: the tests and the caught mutants of D4, in the commit that adds the rule.

Which case holds is read from `veto_test.exs` when the build starts, and the builder's report says which.

## D4. Tests: a rule binds by the mutants it must catch

*Decided* (`DE` steer 12, written out here). For every rule that guards a write, a route or an authorisation, the design names the rule and a list of mutants. Each mutant of a list must fail a test in the commit that introduces the rule. A mutant is one named edit of that commit's code, made in the working tree and never committed. The builder chooses how a test observes: by the answers of the registry, by the journal captured in the test, by a trace, or by a seam named below. The builder's report has one row per mutant: the mutant, the test, the line of its failure. The code review checks the rows. A later review may call an observation weak, as a should-change; it is a must-change only when a rule has no mutant named, or a named mutant cannot be caught by any test the rule allows. No race is forced with a sleep.

The rules are those of D1. They guard a route: a wrong answer stops a VM that a stored record names.

| | Rule | Where |
|---|---|---|
| L1 | A file ending in `.json` that gave no row makes the load incomplete, whatever the cause | `registry.ex:402–411` |
| L2 | A listing that failed makes it incomplete; a directory that does not exist, an empty one and one whose records all load are complete; other file names are not looked at | `registry.ex:383–396` |
| L3 | On an incomplete load `generation/1` answers the error for every VM id, for the whole epoch; on a complete load it answers as before | `registry.ex:184–186` |
| L4 | The start logs the line of D1 with the number skipped when the load is incomplete, and no such line when it is complete | new |

(`ST`'s second text called these together R13. The name is not kept: `DE`'s third text uses R13 and R14 for two other conditions of the same file.)

Mutants that must be caught:

- L1: an unreadable file not counted; a file that is not JSON not counted; a file that is no valid record not counted; only the first skipped file counted, seen in the number.
- L2: a failed listing not counted; a directory that does not exist counted as incomplete; a file ending in `.json.tmp` counted.
- L3: `generation/1` answering as on `main` after an incomplete load; the error answered only for a VM id that some row names; the state cleared by a `put` of the skipped app's name; cleared by any `put`; cleared by a `delete`; cleared by the first read; the error answered after a complete load; a restarted registry keeping the state of the process before it.
- L4: the line missing; the line logged on a complete load; the number wrong.

**The schedule as one test** (TL2 of the tasks). Rows J and H both name A; the registry is started on a directory in which J's file gives no row. H is redeployed to B through `Deploy.Runtime` and confirmed. With the rule the deploy keeps A and nothing is sent to it. The test then repairs J's file, restarts the registry alone and asks for a publication: J is routed to A, and A runs. The mutant "`generation/1` answering as on `main`" must fail this test: under it A is stopped. A second case, on a directory whose records all load, stops A: the rule keeps nothing it need not.

**Seams.** The registry already takes its directory as a start option (`registry.ex:131–136`), which is what a test needs for L1, L3 and L4. For the failed listing of L2 the builder may add one start option, `:ls`, a function of the directory, by default `File.ls/1`. The supervisor starts the registry with no options (`deploy/supervisor.ex:24–29`) and nothing reads the option from the configuration, so production cannot reach it. No other seam is added to `lib/`. A file "that cannot be read" must be one the test's user cannot read even as root, under which the Linux gate may run: a directory with a name that ends in `.json` is one way.

**Existing tests.** The fixtures give `Registry.generation/2` of their own registry to the deploy (`test/support/gateway_cutover.ex:197`; `test/mjolnir/gateway/veto_deploy_test.exs:91`, `104`, `216`, `389`). They start registries on directories without a bad file and are expected to pass unchanged.

## D5. Order of commits

*Decided* (`DE` steer 5, `ST` steer 8, written out here). One invariant binds, not a list: **every commit compiles with no warning that is not in `openspec/changes/remove-elixir-gateway-parser/logs/warnings-4acf8ce9.txt`, and passes the gateway, deploy and API suites on its own. A test, a fixture or a caller is changed in the commit that breaks it.** A missing entry in the inventory below is a should-change of a review.

One commit is expected: the rule in `deploy/registry.ex`, the comparison of D3, and the tests of D4 with their mutants shown. *Breaks:* the entry `lib/mjolnir/deploy/registry.ex` of `veto_test.exs:22–27`, which D3 replaces. Nothing else is expected to break; a test that starts a registry on a directory with a bad file and then expects a routed stop would, and none was found.

## D6. Rehearsal, rollout and the way back

**Nothing on disk changes shape.** Whether the load was complete lives in memory, and this change writes no row. So the way back is the controller release that was live before, and it reads every file as it does today.

**Order.** This change's controller deploy comes after A3 of `RP` is done and recorded (`../remove-elixir-gateway-parser/rollout.md`, A2; its `tasks.md`, A3): the controller half of `RP` is on `main` and waits for its soak, and any controller deploy carries it. This deploy never stands in for A3. *Decided* (`ST` steer 15): changes may share one controller deploy when each is accepted and tested; the split is a split of review, not of restarts. So this change may be deployed together with `DE`, or before it, or after it. `ST` comes after both.

**The certificate-store precondition of the rollout.** *Decided* (`DE` steer 7 and 10; written out here as `DE` D6 has it). An activation restarts the controller, and when its verification fails it restarts it once more, with the previous release; nothing between the two looks at the certificate requests (`scripts/cutover-release.sh:6`; `scripts/release_control.py:294–309`). The guard for that is bead `mjolnir-08hs.24`, and this change does not build it. The rollout has a precondition in its place:

- `CertRequests.status/0` gives the value `dormant` and `claimed: []`; `MJOLNIR_CERT_STORE_NAMES` is unset or empty in `/etc/mjolnir/env`; and `/etc/mjolnir/cert-requests.json` does not exist.
- It is read at entry, and a second time from a second shell while the build of the deploy runs, as late as the build allows: `scripts/deploy.sh` builds and activates in one run and leaves no pause between (`deploy.sh:106–114`). From the first read to the end of the checks after the deploy nobody changes the allow-list or the requests path.
- When a name is on the allow-list, or the file exists, this change is not deployed until `mjolnir-08hs.24` has landed.
- When the status cannot be read, zero claims are not inferred and the deploy does not start.
- The same precondition governs a rollback of the controller.

In that state neither sticky reason of the certificate store can arise during the deploy: `unreadable` needs a damaged file at the requests path, and `lost` needs a published real claim (the store's design, lines 409–412 and 458), and a `dormant` controller writes no file and admits no request (line 266), so only a hand can end the state. A precondition that fails is not one of those two states diagnosed: any failed check stops the step, and a status that cannot be read diagnoses no damage by itself. The runbook's branch for a status that finds no process says what to read next (`docs/runbooks/application-releases.md:846–865`). Under `unreadable` or `lost` there is no restart, no deploy and no rollback, and "Withdraw by hand" of the runbook comes first (its lines 17–31 and 864–882).

**A precondition of this change's own.** *Decided* (`ST` steer 16). Since the last start of the controller, the journal of `mjolnir.service` has no line `Deploy.Registry skipping` and no line `Deploy.Registry could not list`. With such a file on the host this change would keep the previous VM of every routed redeploy from its first minute (D7). When there is such a line, the rollout stops at R0. Each file named is read, and then repaired, or moved out of the registry's directory into the rollback set; it is not deleted. The running controller has no row for a skipped file, so moving it changes nothing the controller serves; what the app of that file was, and whether a VM still runs for it, is found out before the move and reported. The deploy's own restart is then the complete start.

**Deploy command.** `MJOLNIR_CALL_ARTIFACT=/var/lib/mjolnir/call-artifacts/<build_id> MJOLNIR_CALL_ARTIFACT_SHA256=<sha256> MJOLNIR_REQUIRE_CALL_PAGE=1 ./scripts/deploy.sh root@45.76.77.97 --app-only`, with build and digest from `clients/call-crypto/logs/artifacts/`. The call page is enabled on production, and a controller release without the page artifact refuses to start. The gateway is not deployed by this change. The campaign's test VM is killed before the deploy (`mjolnir-08hs.20`).

**The rehearsal** runs in the campaign's test VM, which has no KVM. A previous VM there is a stand-in process, and a deploy is `Mjolnir.Deploy.Runtime.start/4` called in the running release with `spawn`, `get_ticket` and `exec` replaced, as `../remove-elixir-gateway-parser/rehearsal.md:56` records. A stand-in is a process of the node: each restart of the controller ends it, and it is started and registered again before the next line that needs it. The lines are in the tasks.

## D7. What a deployer and an operator see when a file stays unreadable

On production, with this change live and one registry file that no start can load, every routed redeploy that displaced a distinct VM keeps that VM. Until the operator acts, each such deploy leaves two VMs of the app running.

- **The deployer, with this change alone.** This change edits `deploy/registry.ex` only, so the deploy says what `main` says for every kept VM (`runtime.ex:782–809`, `861–863`): `route: "pending"`, and the sentence "the route is not confirmed; previous VM <id> may still be running. Check that no route or app still uses it before mj kill <id>. Until then both versions can run, including scheduled jobs against a shared database." There is no word for the reason. The sentence is wrong about the route, which is confirmed; it is the known finding F1 of the `RP` rehearsal, and this change adds one more way to meet it.
- **The deployer, once `ST` is live.** The word `registry`, and `ST`'s sentence for a VM kept after a confirmed route. The word, the sentence and the three result fields are `ST`'s (its D7) and are not defined here.
- **The journal.** At each start of the registry: one `Deploy.Registry skipping <path>: <problem>` warning per file, and the error line of D1. Per kept VM: `Deploy.Runtime: <app> the route is not confirmed; previous VM <id> may still be running. …` (`runtime.ex:789`), and with `ST` its own line with `registry`.
- **The operator's way out.**
  1. Find the files: `journalctl -u mjolnir -o cat | grep -E "Deploy.Registry (skipping|could not list|: load incomplete)"`.
  2. Read each file named. Repair it, or move it out of the directory to a place that is kept. Do not delete it: it may be the only record that an app names a VM.
  3. Restart the controller, under the certificate-store precondition of D6. The journal then has no `load incomplete` line.
  4. Look at each VM the journal names as kept since the bad start: its process, its guest, the rows and the routes that name it. Kill by `mj kill` only one that nothing names. Nothing stops a kept VM later by itself (D2, limit 4).

## Unverified

Read from the code and the reviews, not run. No suite, build or host was used for this text.

- Whether production has a registry file that is skipped at a start. The rollout reads the journal (R0); this text did not.
- That no existing test starts a registry on a directory with a bad file and expects a routed stop comes from a search of `test/` for the two log lines and for `generation`, not from a run.
- That the hunks of this change can each be placed by their surrounding lines in `87eec25f`'s file, as the router's are, was not tried. `87eec25f:lib/mjolnir/deploy/registry.ex` equals the file on `main`, which the passing byte comparison implies; it was not compared here.
- That a directory named `x.json` gives a read error under root on the Linux gate is the expected behaviour of `File.read/1`, not run.
- That each mutant of D4 can be caught was not tried; the observation is the builder's. A mutant that no observation catches is reported, not dropped.
- The exact command of the runbook's controller rollback is cited, not restated.
- `DE`'s text does not yet say what it finds when this change has landed first (D3). That is an amendment of `DE`, not made here.
