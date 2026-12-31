# Rollout plan

First text of this file, 2026-12-31 (steer 21). It is D6 of [`design.md`](design.md) and the rules of tasks R0 to R4 as the third text of this change had them (commit `77646df8`), moved here unchanged in substance, and then amended by advise round 3 (`reviews/2026-12-31-advise-3.md`) as steer 22 takes it. Places amended by round 3 carry "(round 3)"; the last section answers it. **Steer n** is point n of [`steer.md`](steer.md) of this directory.

Second text, 2026-12-31, after advise round 1 of the plan (`reviews/2026-12-31-advise-plan-1.md`, send-back, four points and three should-change items) and steer 24, which takes all as the review states them. Places amended carry "(plan round 1)"; the last section answers it.

Third text, 2026-12-31, after advise round 2 of the plan (`reviews/2026-12-31-advise-plan-2.md`, send-back, four points and two should-change items; round 1 answered in full) and steer 26 and 27. Places amended carry "(plan round 2)"; the last section answers it.

Fourth text, 2026-12-31, after advise round 3 of the plan (`reviews/2026-12-31-advise-plan-3.md`, send-back, five points and two should-change items; the suspended driver found sound) and steer 28 to 30, which supersede steer 13 and 25 and the parts of steer 22, 24 and 27 about a test step. **The rollout makes no write on production**, and everything that served a test write is gone. Places amended carry "(plan round 3)"; the last section answers it, and the answers to the earlier rounds are in the third text, commit `592d461a`.

## What this plan covers

A controller deploy that carries one of three changes, or the first two together: `add-registry-complete-load` (`RL`), `add-domain-edit-on-current-row` (`DE`) and `add-serialised-vm-stop` (`ST`). The rules are the same for each and are stated here once.

A change adds, in its own `tasks.md`, only what it records before the hold, any item it adds to the base line, and what it adds to the way back. Nothing else of a rollout is stated in a change. Where a change's tasks name a test step R3, that is "First use" below and no step of the rollout (plan round 3; steer 28).

This plan is advised by itself and needs its own accept. A change may be built when its contract is accepted. **Nothing is deployed before this plan is accepted too** (steer 21).

Words. **The candidate** is the release being deployed. **The retained release** is the one that was live at R0. **The owner** is the owner of the host. `RP` is `remove-elixir-gateway-parser`. **The store's design** is `openspec/changes/add-one-certificate-store/design.md`. Paths without a root are under `lib/mjolnir/`.

## Order

After A3 of `RP` is done and recorded (`../archive/2026-12-31-remove-elixir-gateway-parser/rollout.md`, A2; its `tasks.md`, A3), never in its place. **The permitted groupings** (plan round 2 point 2; steer 26) are three, and no other deploy is made under this plan:

- `RL` alone;
- `RL` and `DE` in one deploy, or `DE` alone after `RL` is live and recorded. `DE` is never live before `RL`;
- `ST` alone, after `RL` and `DE` are both live and recorded. `ST` never shares an activation with either.

`RL` and `DE` in one deploy share one hold and one activation. The reason for the third line: `ST` rewrites the path the other two changes rely on, and a failure should point at one change.

## The certificate-store precondition

*(Steer 5.)* An activation restarts the controller, and when its verification fails it restarts it once more, with the previous release; nothing between the two looks at the certificate requests (`scripts/cutover-release.sh:6`; `scripts/release_control.py:294–309`). The guard for that is bead `mjolnir-08hs.24`, which none of the three changes builds. The rollout has a precondition in its place:

- `CertRequests.status/0` gives the value `dormant` and `claimed: []`; `MJOLNIR_CERT_STORE_NAMES` is unset or empty in `/etc/mjolnir/env`; and `/etc/mjolnir/cert-requests.json` does not exist.
- It is read at entry, and a second time before the controller restarts. From the first read to the end of the rollout nobody changes the allow-list or the requests path.
- When a name is on the allow-list, or the file exists, nothing is deployed until `mjolnir-08hs.24` has landed. When the status cannot be read, zero claims are not inferred and the deploy does not start.

**The second read** (steer 18). `scripts/deploy.sh` goes from its build straight to the activation (`deploy.sh:107–114`), and it is the local driver that issues the activation. As soon as the remote build unit `mjolnir-build-<release>` runs, the local driver is stopped with `SIGSTOP`, and its state is read back as stopped before anything else is done (round 3). The remote build goes on, and no activation can be issued. The status is then read under a time limit of thirty seconds, because `CertRequests.status/0` has none of its own (`gateway/cert_requests.ex:521`). An operator who cannot stop the driver while the build runs does not start the deploy.

**Which `ssh` the driver waits on** (plan round 2 point 1; steer 27). The build can end between the operator's look at it and the arrival of the signal, and the driver then starts the `ssh` of the activation before it stops (`deploy.sh:107–114`: two separate calls). So, with the driver seen stopped and before the status is read, its `ssh` child is identified: the child of the driver's pid is one `ssh` process, and its command line names the unit `mjolnir-build-<release>` of this release. That is **the window proved**. It is read again after the status, and is the same child. Three outcomes:

- *The window proved, and the status passes within the limit:* the driver is continued.
- *The window proved, and the status fails, cannot be read or runs into the limit:* the driver is ended with `SIGKILL` while it is still stopped, and no activation was issued. "After such an abort".
- *The window not proved:* the child names the unit `mjolnir-release-<release>`, or there is no child, or more than one, or its command line cannot be read, or it changed between the two looks. A healthy status then proves nothing, because it may be the answer of a controller the activation has already restarted. The driver is neither continued nor killed by this rule; what is read is recorded, an activation already in flight among it (the unit `mjolnir-release-<release>`, a fresh activation record and its phase); and the rollout is in the uncertain case: row 1 of "After the deploy", the hold kept, the state as read to the owner.

**After such an abort** (round 3) four things are recorded: what became of the build (running, ended, failed); the path of the staged tree; that no activation record names that release; and that the live release is the one of before. The driver's `ssh` child and the remote build may go on; the build never switches the active release (`scripts/build-release.sh`; `cutover-release.sh:6`). The abort is rehearsed once in the test VM before R0.

**How an abort ends** (plan round 1). A stopped driver alone does not show which command it was waiting on. The abort is **proved** when three things are recorded: the window was proved, as "Which `ssh` the driver waits on" says (plan round 2: it said "or the driver had not yet reached it", which is no positive identification); no activation record names that release as its candidate and no unit `mjolnir-release-<release>` exists or has run; and the live release is the one of before. A proved abort is handed to the owner with its four records, and the hold ends with that report. When the driver was seen stopped only after the build had ended, or one of the three cannot be established, the abort is not proved: the hold stays, nothing is restarted, and the uncertainty goes to the owner as read.

**A retained release has no build**: for the way back, and for any plain restart, the read is made under the same limit immediately before the command that restarts.

In that state neither sticky reason of the certificate store can arise during the deploy: `unreadable` needs a damaged file at the requests path, and direct entry into `lost` needs a published real claim (the store's design, lines 409–412 and 458); `lost` is also reached from `unreadable`, with no claim at all (`gateway/cert_requests.ex:876–892`; plan round 1). The precondition excludes both ways: a `dormant` controller writes no file and admits no request (line 266), and there is no file to damage. A precondition that fails is not one of those two states diagnosed: any failed check stops the step, and a status that cannot be read diagnoses no damage by itself. The runbook's branch for a status that finds no process says what to read next (`docs/runbooks/application-releases.md:846–865`). Under `unreadable` or `lost` there is no restart, no deploy and no rollback, and "Withdraw by hand" of the runbook comes first (its lines 17–31 and 864–882).

## The registry precondition

*(Steer 10, 15, 17, 22.)* Four things are recorded of the running controller, each apart, because a search that finds nothing looks the same as a search that did not run. Together they are **the base line check**.

1. The invocation id, `systemctl show mjolnir -p InvocationID --value`, which is not empty. It is read again after item 3, and is the same (round 3).
2. That the journal of that invocation was read without error, and that its earliest line is from the invocation's start. This read is made with timestamps (`-o short-iso`), because message-only output shows no time (round 3), and is compared with `ExecMainStartTimestamp` of the unit.
3. The number of that invocation's lines that match `Deploy[.]Registry (skipping|could not list)|Deploy[.]Registry: load incomplete`, which is zero. A restart of the registry alone shares the invocation, so a line from before such a restart counts.
4. **Files against rows** (round 3: the binding to the write path is new). The files are the direct entries of the registry directory whose names end in `.json`, those that cannot be read included. The rows are all rows of the running controller, by `Registry.list/0`. Then:
   - every file decodes, to a record with an app name;
   - the decoded names are all different, and as a set they equal the names of the rows;
   - each file's name equals `safe_slug(app_name) <> ".json"` for the name it decodes to (`deploy/registry.ex:311–317`), which is the path a write of that app replaces. The stem is not compared with the name letter by letter: `My.App` is rightly in `my_app.json`;
   - no two names give the same path.

   A clean journal does not show this on a controller without `RL`, which takes a listing's "does not exist" for an empty directory and says nothing (`registry.ex:390–391`). And two records in each other's files load cleanly on every controller, until a write of one replaces the other's only record.

The journal is selected by `journalctl -u mjolnir _SYSTEMD_INVOCATION_ID=<id>`.

## A finding

*(Steer 15.)* A finding is: a matching line; an empty or changed id, a failed read, or a journal that does not reach the invocation's start; or any failure of item 4. It names the files concerned and the VMs their records name; where a file could not be listed or decoded, it says so, and says that its app and its VM are not known (round 3).

With a finding at R0 nothing is deployed and the rollout ends with production as it was. Before the hold ends there, the finding is reported to the owner. That report is the hand-over: the controller then running is the one that ran before R0, unchanged. (Plan round 1: it is not compared with `main`; at a later entry, for `DE` or `ST`, the running release may already hold the rule of `RL`.)

**The rollout repairs no registry.** No step of it moves, deletes, restores or edits a registry file by hand; and, with no write of its own, no file changes during it (plan round 3). Repair is bead `mjolnir-08hs.33`, on an occasion of its own, and the rollout begins again at R0 after it.

## The hold

*(Steer 11, 16, 28.)* While it stands nobody makes a registry write: no deploy, no domain edit, no adoption, no deletion of an app. There is no exception (plan round 3). Nothing enforces it: it is the operator's rule. It stands from R0 until one of the ends this plan names, through the activation and through the automatic return that a failed activation makes (`release_control.py:294–309`), and again from the decision to go back until the way back is credited. It ends when the verified candidate passes its checks (row 4 of "After the deploy"), or as another row, an abort or the way back says.

**Why no test write is made** (plan round 3; steer 28). Three reasons. Every way these changes can fail on first use is safe and visible: a kept VM that the deploy names, a domain edit that is refused or fails, a deploy that says `unknown`; none loses a row or stops a VM in use, and the rehearsal of each change is the evidence that its rule does not inhibit a clean stop. A test write needs an app, and the only one is the owner's, whose redeploy is the owner's to make. And with no write the base line does not move, so every comparison is with one record. The same holds before the hold: no reference redeploy is made to obtain evidence, and what a change records there comes from what already exists.

## The base line

*(Steer 20, 28, 30.)* Three things, recorded once at R0. They do not move: after the switch they are compared exactly as recorded, and so is a way back. Only when the hold was released and is taken again is the base line check made anew and a new base line recorded, for that way back.

- **The rows** of the registry, as the running controller lists them, with the items a change adds.
- **The routes** (plan round 3 point 2). The answer of `mjolnir-gateway serving`, taken as root, whose pid on the error stream equals `MainPID` of `mjolnir-gateway` (`docs/runbooks/application-releases.md:253–262`). From it, every entry of `.applied.hosts[]` with `serving == true`, by name, kind and backend: address and port for TCP, path for a Unix socket, node for an alias. Entries that do not serve are left out, so that two declarations of one name which exchange which of them serves are seen. The comparison is name by name, none more and none less. An answer that cannot be read at R0, or comes from another pid, stops the rollout there with a report to the owner, and nothing is deployed.
- **The guests** to be re-attached (plan round 3 point 3): the VMs present after the campaign's test VM is killed and after any repeat of a rehearsal line, because a guest that the rollout itself retired would fail a healthy switch. An inventory taken earlier is kept apart and is not what the switch is compared with.

The comparison of two serving answers is rehearsed in the test VM beside the abort.

## The deploy command

`MJOLNIR_CALL_ARTIFACT=/var/lib/mjolnir/call-artifacts/<build_id> MJOLNIR_CALL_ARTIFACT_SHA256=<sha256> MJOLNIR_REQUIRE_CALL_PAGE=1 ./scripts/deploy.sh root@45.76.77.97 --app-only`, with build and digest from `clients/call-crypto/logs/artifacts/`. The call page is enabled on production, and a controller release without the page artifact refuses to start. The gateway is not deployed. The campaign's test VM is killed before the deploy (`mjolnir-08hs.20`). The runbook's prerequisites for restarting a production controller hold as for any deploy: fresh protected backups, an off-host copy verified, the previous release retained (`docs/runbooks/application-releases.md:10–15`; plan round 3, should-change).

**Where it is run from** (plan round 3 point 4; steer 29). `deploy.sh` stamps `HEAD` and sends the working tree (`deploy.sh:71–83`), so an uncommitted file is deployed under a commit that does not hold it. The command is run from a git worktree created for it at **the gated commit**, the one that passed code review, the Linux run and the rehearsal. `git status --porcelain` there is empty before the command and again after it, and the staged tree's `.source-revision`, which is the first twelve characters of `HEAD` (`deploy.sh:71`, `83`), equals those of that commit. Any of the three failing before the activation is an abort; after it, row 1. The campaign's main checkout always has unrelated uncommitted files and is never deployed from.

## After the deploy

*(Steer 19, 22; round 3 point 1: the rows are exclusive and exhaustive, uncertainty first.)*

**What is read first.** The record of this deploy's activation, `/var/lib/mjolnir/releases/<activation>/activation.json`, with its `phase` (`release_control.py:287–308`, `332–336`). The list of the directories under `/var/lib/mjolnir/releases/` is saved before the command, and the record is **fresh**: its directory is not in that list, its `candidate` is the path of the release this command activates, and its `previous` is the path that was live before the command (plan round 1). A record that only names the right candidate is not enough: a retained release can have a `verified` record from the day it was first deployed. No fresh record with both paths is row 1. Beside the record, the live release is read, by the health answer of the API and by the link `/opt/mjolnir`. The activation unit runs with `--pipe --collect` and prints the path of its evidence only on success, so the record is looked up, not waited for. Then **the checks**: the controller is active and every guest of the base line re-attached; the base line check for the new invocation; the call page answers 200; the next publication is confirmed as `unchanged` or `socket`; the rows and the routes equal the base line's, exactly (plan round 3).

The rows are tried from the top, and the first that holds applies. The last three pairs divide their case completely, so one row always applies and never two.

| | Case | How it is known | What follows |
|---|---|---|---|
| 1 | Uncertain | no fresh record names the candidate and the previous release; or its phase is neither `verified` nor `rolled_back`, `rollback_requested` among them; or the phase and the live release disagree; or any of the checks cannot be read | No restart and no way back. The hold stays, and the state as read goes to the owner. |
| 2 | Verified candidate, registry finding | phase `verified`, the candidate is live, and the base line check has a finding, whatever else passes or fails | The candidate stays. No way back. The hold stays, and the finding goes to the owner. |
| 3 | Verified candidate, another check fails | phase `verified`, the candidate is live, no finding, and a check fails | The way back. |
| 4 | Verified candidate, clean | phase `verified`, the candidate is live, and every check passes | The hold ends, and the rollout is done. "First use" follows, outside it. |
| 5 | Confirmed return, clean | phase `rolled_back`, the retained release is live, and every check passes | The rollout has failed, and the hold ends. |
| 6 | Confirmed return, not clean | phase `rolled_back`, the retained release is live, and a check fails or has a finding | No restart. The hold stays, and the state goes to the owner. |

In row 2 the candidate stays. In a deploy that brings `RL` it keeps where the earlier release would stop. In a deploy of `DE` or `ST` alone the retained release holds `RL` as well, and the candidate stays because no restart is made on a registry that has a finding (plan round 3, should-change).

## First use

*(Plan round 3; steer 28.)* The first ordinary deploy and the first ordinary domain edit after the hold are not steps of the rollout. Whoever makes them reads the result: a deploy that names a kept VM, a deploy that says `unknown`, a domain edit that is refused or fails. Each is safe as it stands, and each is reported. The `rollout.md` of the change records the first of each that is seen, with its result. Where a change's own tasks name a test step R3, with its assertions, it is this first use: read when it happens, required by nothing, and the hold does not wait for it.

## The way back

Nothing on disk changes shape with any of the three changes, so the way back is the retained release, by the runbook's controller rollback (`docs/runbooks/application-releases.md:1174–1179`), which is the same activation as a deploy.

- It is not made while a registry finding is open (row 2), nor under `unreadable` or `lost`.
- The hold stands, and the base line is the one of R0; or the hold was released and is taken again, with the base line check made anew and a new base line recorded first.
- The certificate-store read is made immediately before the restart.
- **It is credited only on evidence** (round 3 point 4): the fresh record of that activation, found as in "After the deploy" from a list saved before the command, has the retained release as its candidate, the release left as its previous and the phase `verified`; the retained release is live; and the checks pass against the base line. A way back whose own activation returned to the candidate, failed, or cannot be read is not credited: the hold stays, no further restart is made, and the state as read goes to the owner.
- The registry copy of R0 is evidence, not a step. The hold ends when the way back is credited.
- **This rule controls for every change** (plan round 1 point 4; steer 24). Where the R4 of a change lists fewer checks, or says that the hold ends on its own checks, the way back is still credited and the hold still ended by this section alone: a retained release that fails its verification is replaced by the candidate again, which passes a shorter list (`release_control.py:300–310`). A change's own lines add to this rule and take nothing from it.

## The steps

Run by the owner, or by the orchestrator under the grant on `mjolnir-08hs`, after the gates and the rehearsal of every change in the deploy. Each step records what it read. A change's `tasks.md` gives its lines the same names.

- **R0. The hold begins.** What each change records before it, from what already exists. Any repeat of a rehearsal line, and the campaign's test VM killed. Then the certificate-store precondition; the base line check, its four records each written down; the base line, its guests recorded last. With a finding, a serving answer that cannot be read, or a certificate precondition that fails or cannot be read: "A finding", and the rollout stops. Otherwise a rollback set under `/var/lib/mjolnir/rollback/` (0700 root): the path of the live controller release, a copy of the deploy registry directory, the base line, the list of the activation directories, the status as read, and `SUMS`.
- **R1. The deploy command**, from the clean worktree, with the gated commit, both readings of `git status --porcelain` and the staged `.source-revision` recorded; and with the second read: the time the driver was stopped and that it was seen stopped, its `ssh` child and that child's command line at both looks, the status and its time, and which of the three outcomes of "Which `ssh` the driver waits on" applied. With the window not proved: what was read of an activation in flight, and row 1. After a kill, the four records of "After such an abort" and whether the abort is proved, and the rollout stops; the hold ends only as "How an abort ends" says.
- **R2. After the deploy:** the fresh activation record and the live release, recorded; the checks; the row of the table, named.
- **R3. First use.** Not a step of the rollout: "First use".
- **R4. The way back**, when a row sends there, or by decision afterwards, with the list of the activation directories saved again before its command.

## Unverified

Read from the code, the runbook and the reviews; nothing here was run.

- That `_SYSTEMD_INVOCATION_ID` with `systemctl show -p InvocationID` selects exactly the lines of the present run of `mjolnir.service` on that host is how journald is documented, not tried there. Nor that the invocation's start time and its earliest journal line can be compared as item 2 says.
- That a local driver stopped with `SIGSTOP` issues no activation while its `ssh` child carries the build is the review's trace of `scripts/deploy.sh:71–87`, `106–114`, confirmed in round 3 and not run. What an abort leaves on the host is what the rehearsal of the abort shows.
- That a fresh record is found by the saved list and its two paths was read from `release_control.py:287–292`, `332`, not tried. It is rehearsed beside the abort, with the journal selection of the first point (plan round 1): the list saved, an activation made, its record found and an older record of the same candidate passed over.
- That `mjolnir-gateway serving` gives the whole table in a form two readings of which can be compared host by host is the runbook's (`docs/runbooks/application-releases.md:255–256`), not tried for this comparison; the rehearsal tries it (plan round 2). That each entry of `.applied.hosts[]` carries `serving`, a kind and the backend fields named in "The base line" is the review's reading of `native/mjolnir_gateway/src/serving.rs:1063–1105`.
- That the stopped driver has exactly one `ssh` child whose command line shows the remote unit's name is read from `scripts/deploy.sh:8`, `107–114`, where `remote` runs one `ssh` with the whole command as its argument; not tried. The rehearsal of the abort shows it, or shows that it is not so, and then the deploy does not start (plan round 2).
- The exact command of the runbook's controller rollback is cited, not restated.

## Answers to advise round 3 of the plan

`reviews/2026-12-31-advise-plan-3.md`; steer 28 to 30. Read before the answers: `scripts/deploy.sh:71–83`; `docs/runbooks/application-releases.md:8–15`, `253–262`; `native/mjolnir_gateway/src/serving.rs:1063–1070`.

**Must change**

1. *Its subject is removed (steer 28).* No test redeploy is made, so no inputs are left to bound. "Why no test write is made"; "First use".
2. *Taken (steer 30).* "The base line", the routes: serving entries only, by name, kind and backend. The alternative that allowed by-name extras is gone with the test app.
3. *Taken (steer 30).* "The base line", the guests; step R0 records them last.
4. *Taken (steer 29).* "The deploy command", "Where it is run from"; step R1; task RH5 of this change.
5. *Its subject is removed (steer 28).* There is no write whose window could be misstated.

**Should change**

- *The two explanations limited: taken where the subject remains.* The sentence below the table of "After the deploy"; the other was in "Before a test write", which is gone.
- *An unreadable serving answer at R0, and the backup prerequisites: taken.* "The base line", the routes; "The deploy command".

**Removed by steer 28:** the sections "Before a test write", "A test redeploy" and "The end of a test step"; "How it advances"; the order of test steps; the hold's exception; the words "test step" in the table's rows and in steps R3 and R4; the paragraph on existing evidence, of which one sentence remains.
