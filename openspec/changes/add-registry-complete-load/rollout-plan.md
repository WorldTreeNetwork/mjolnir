# Rollout plan

First text of this file, 2026-12-31 (steer 21). It is D6 of [`design.md`](design.md) and the rules of tasks R0 to R4 as the third text of this change had them (commit `77646df8`), moved here unchanged in substance, and then amended by advise round 3 (`reviews/2026-12-31-advise-3.md`) as steer 22 takes it. Places amended by round 3 carry "(round 3)"; the last section answers it. **Steer n** is point n of [`steer.md`](steer.md) of this directory.

Second text, 2026-12-31, after advise round 1 of the plan (`reviews/2026-12-31-advise-plan-1.md`, send-back, four points and three should-change items) and steer 24, which takes all as the review states them. Places amended carry "(plan round 1)"; the last section answers it.

## What this plan covers

A controller deploy that carries one or more of three changes: `add-registry-complete-load` (`RL`), `add-domain-edit-on-current-row` (`DE`) and `add-serialised-vm-stop` (`ST`). The rules are the same for each and are stated here once.

Each change adds two things of its own, in its own `tasks.md`: **its test step**, the one registry write the hold allows it, and what that step records; and any item it adds to the base line. Nothing else of a rollout is stated in a change.

This plan is advised by itself and needs its own accept. A change may be built when its contract is accepted. **Nothing is deployed before this plan is accepted too** (steer 21).

Words. **The candidate** is the release being deployed. **The retained release** is the one that was live at R0. **The owner** is the owner of the host. `RP` is `remove-elixir-gateway-parser`. **The store's design** is `openspec/changes/add-one-certificate-store/design.md`. Paths without a root are under `lib/mjolnir/`.

## Order

After A3 of `RP` is done and recorded (`../remove-elixir-gateway-parser/rollout.md`, A2; its `tasks.md`, A3), never in its place. `RL` first, or with `DE` in one deploy; `DE` is not deployed before `RL`. `ST` after both. Changes that share a deploy share one hold and one activation, and each makes its own test step.

## The certificate-store precondition

*(Steer 5.)* An activation restarts the controller, and when its verification fails it restarts it once more, with the previous release; nothing between the two looks at the certificate requests (`scripts/cutover-release.sh:6`; `scripts/release_control.py:294–309`). The guard for that is bead `mjolnir-08hs.24`, which none of the three changes builds. The rollout has a precondition in its place:

- `CertRequests.status/0` gives the value `dormant` and `claimed: []`; `MJOLNIR_CERT_STORE_NAMES` is unset or empty in `/etc/mjolnir/env`; and `/etc/mjolnir/cert-requests.json` does not exist.
- It is read at entry, and a second time before the controller restarts. From the first read to the end of the rollout nobody changes the allow-list or the requests path.
- When a name is on the allow-list, or the file exists, nothing is deployed until `mjolnir-08hs.24` has landed. When the status cannot be read, zero claims are not inferred and the deploy does not start.

**The second read** (steer 18). `scripts/deploy.sh` goes from its build straight to the activation (`deploy.sh:107–114`), and it is the local driver that issues the activation. As soon as the remote build unit `mjolnir-build-<release>` runs, the local driver is stopped with `SIGSTOP`, and its state is read back as stopped before anything else is done (round 3). The remote build goes on, and no activation can be issued. The status is then read under a time limit of thirty seconds, because `CertRequests.status/0` has none of its own (`gateway/cert_requests.ex:521`). On a pass within the limit the driver is continued. On anything else, a failed check, a status that cannot be read or the limit, the driver is ended with `SIGKILL` while it is still stopped, and no activation was issued. An operator who cannot stop the driver while the build runs does not start the deploy.

**After such an abort** (round 3) four things are recorded: what became of the build (running, ended, failed); the path of the staged tree; that no activation record names that release; and that the live release is the one of before. The driver's `ssh` child and the remote build may go on; the build never switches the active release (`scripts/build-release.sh`; `cutover-release.sh:6`). The abort is rehearsed once in the test VM before R0.

**How an abort ends** (plan round 1). A stopped driver alone does not show which command it was waiting on. The abort is **proved** when three things are recorded: while the driver was stopped, its `ssh` child was the one that carries the unit `mjolnir-build-<release>`, or the driver had not yet reached it; no activation record names that release as its candidate and no unit `mjolnir-release-<release>` exists or has run; and the live release is the one of before. A proved abort is handed to the owner with its four records, and the hold ends with that report. When the driver was seen stopped only after the build had ended, or one of the three cannot be established, the abort is not proved: the hold stays, nothing is restarted, and the uncertainty goes to the owner as read.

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

**The rollout repairs no registry.** No step of it moves, deletes, restores or edits a registry file by hand; the ordinary replacement of a record by a test step's own write is the one way a file changes (round 3). Repair is bead `mjolnir-08hs.33`, on an occasion of its own, and the rollout begins again at R0 after it.

## The hold

*(Steer 11, 13, 16.)* While it stands nobody makes a registry write: no deploy, no domain edit, no adoption, no deletion of an app. The exceptions are the test steps of the changes being deployed, one each, and each only under "The end of a test step". Nothing enforces it: it is the operator's rule. It stands from R0 until one of the ends this plan names, through the activation and through the automatic return that a failed activation makes (`release_control.py:294–309`), and again from the decision to go back until the way back is credited.

**Before the hold, existing evidence only** (plan round 1 point 1; steer 24). What a change has recorded before the hold, a clean stop of a previous VM on the live release among it, is taken from what already exists: the journal of the live release, the list of VMs and the records of earlier deploys. No registry write is made to obtain it, a reference redeploy least of all: it would replace a record's file before item 4 of the registry precondition has compared files against rows. When the evidence does not exist, the rollout stops there, with production as it was and nothing written.

## The base line

*(Steer 20, 24.)* The rows of the registry, as the running controller lists them; the gateway's table, which is what every public host serves, as the running gateway answers it (`mjolnir-gateway serving`); and the guests present; with the items a change adds. It is recorded at R0.

**How it advances** (plan round 1 point 3). Under one continuous hold it changes only by what a test step actually did, and in three parts. *The row:* that app's row as it then is. *The routes that row implies:* a redeploy puts that app's hosts at the new VM's live address and the port its row stores; every other route is unchanged. An edit that keeps the domain implies no change of any route. In the order of "The end of a test step" (steer 25) the redeploy of `RL` comes first and moves that app's routes to its new VM; the edit of `DE` that follows is compared with the routes so advanced and changes none; a redeploy for `ST` moves them once more. *The guests:* those present before each switch of the controller, less a VM that a test step has retired since. The comparison is always the gateway's actual table against the routes so expected, never against the table as it was saved: after a correct redeploy the saved one is wrong for that app's hosts. When the hold has ended and is taken again for a way back, the base line check is made and a new base line recorded first, and the way back is compared with that one.

## The deploy command

`MJOLNIR_CALL_ARTIFACT=/var/lib/mjolnir/call-artifacts/<build_id> MJOLNIR_CALL_ARTIFACT_SHA256=<sha256> MJOLNIR_REQUIRE_CALL_PAGE=1 ./scripts/deploy.sh root@45.76.77.97 --app-only`, with build and digest from `clients/call-crypto/logs/artifacts/`. The call page is enabled on production, and a controller release without the page artifact refuses to start. The gateway is not deployed. The campaign's test VM is killed before the deploy (`mjolnir-08hs.20`).

## After the deploy

*(Steer 19, 22; round 3 point 1: the rows are exclusive and exhaustive, uncertainty first.)*

**What is read first.** The record of this deploy's activation, `/var/lib/mjolnir/releases/<activation>/activation.json`, with its `phase` (`release_control.py:287–308`, `332–336`). The list of the directories under `/var/lib/mjolnir/releases/` is saved before the command, and the record is **fresh**: its directory is not in that list, its `candidate` is the path of the release this command activates, and its `previous` is the path that was live before the command (plan round 1). A record that only names the right candidate is not enough: a retained release can have a `verified` record from the day it was first deployed. No fresh record with both paths is row 1. Then and the live release, by the health answer of the API and by the link `/opt/mjolnir`. The activation unit runs with `--pipe --collect` and prints the path of its evidence only on success, so the record is looked up, not waited for. Then **the checks**: the controller is active and every guest of the base line re-attached; the base line check for the new invocation; the call page answers 200; the next publication is confirmed as `unchanged` or `socket`; the rows equal the base line's and the gateway's actual table equals the routes the base line expects (plan round 1).

The rows are tried from the top, and the first that holds applies. The last three pairs divide their case completely, so one row always applies and never two.

| | Case | How it is known | What follows |
|---|---|---|---|
| 1 | Uncertain | no fresh record names the candidate and the previous release; or its phase is neither `verified` nor `rolled_back`, `rollback_requested` among them; or the phase and the live release disagree; or any of the checks cannot be read | No test step, no restart, no way back. The hold stays, and the state as read goes to the owner. |
| 2 | Verified candidate, registry finding | phase `verified`, the candidate is live, and the base line check has a finding, whatever else passes or fails | The candidate stays. No test step and no way back. The hold stays, and the finding goes to the owner. |
| 3 | Verified candidate, another check fails | phase `verified`, the candidate is live, no finding, and a check fails | No test step. The way back. |
| 4 | Verified candidate, clean | phase `verified`, the candidate is live, and every check passes | The test steps. |
| 5 | Confirmed return, clean | phase `rolled_back`, the retained release is live, and every check passes | No test step: it would credit the earlier code. The rollout has failed, and the hold ends. |
| 6 | Confirmed return, not clean | phase `rolled_back`, the retained release is live, and a check fails or has a finding | No test step and no restart. The hold stays, and the state goes to the owner. |

In row 2 the candidate stays when it holds `RL`, because it keeps where the earlier release would stop. A candidate without `RL` cannot exist under "Order".

## The end of a test step

*(Round 3 point 2; plan round 1 point 2; steer 24.)* After each test step, its own assertions are read and the checks are made again, against the base line as that step advanced it. A step **passes** when its assertions passed and the repeated checks pass. Only a pass permits the next test step, and only on the same candidate: its fresh record still `verified` and it still live, read again before that step. **The order** (steer 25) is that of the changes' dependence, for those in the deploy: the test redeploy of `RL`, then the test edit of `DE`, then the step of `ST`. Each later step leans on what the earlier one showed: the edit on a registry seen to load completely and to answer its count, the stop on both. A step that fails, has a finding or cannot be read **ends R3**: no further test step is made, whatever the hold's exception would otherwise allow, because the next step's write could replace a record the registry no longer holds in memory. A way back, from any place, cancels every test step not yet made. The hold ends only when every test step passed. Otherwise:

- a registry finding in the repeated checks: the candidate stays, no way back, the hold stays, and the finding goes to the owner;
- an assertion or a check that fails or cannot be read, without a finding: the hold stays and the state goes to the owner. A way back from there is the way back below, under its own rules.

## The way back

Nothing on disk changes shape with any of the three changes, so the way back is the retained release, by the runbook's controller rollback (`docs/runbooks/application-releases.md:1174–1179`), which is the same activation as a deploy.

- It is not made while a registry finding is open (row 2), nor under `unreadable` or `lost`.
- The hold stands, or is taken again with a new base line.
- The certificate-store read is made immediately before the restart.
- **It is credited only on evidence** (round 3 point 4): the fresh record of that activation, found as in "After the deploy" from a list saved before the command, has the retained release as its candidate, the release left as its previous and the phase `verified`; the retained release is live; and the checks pass against the base line. A way back whose own activation returned to the candidate, failed, or cannot be read is not credited: the hold stays, no further restart is made, and the state as read goes to the owner.
- The registry copy of R0 is evidence, not a step. The hold ends when the way back is credited.
- **This rule controls for every change** (plan round 1 point 4; steer 24). Where the R4 of a change lists fewer checks, or says that the hold ends on its own checks, the way back is still credited and the hold still ended by this section alone: a retained release that fails its verification is replaced by the candidate again, which passes a shorter list (`release_control.py:300–310`). A change's own lines add to this rule and take nothing from it.

## The steps

Run by the owner, or by the orchestrator under the grant on `mjolnir-08hs`, after the gates and the rehearsal of every change in the deploy. Each step records what it read. A change's `tasks.md` gives its lines the same names.

- **R0. The hold begins.** What each change records before it, from existing evidence only; without it the rollout stops. Then the certificate-store precondition; the base line check, its four records each written down; the base line. With a finding, or a certificate precondition that fails or cannot be read: "A finding", and the rollout stops. Otherwise a rollback set under `/var/lib/mjolnir/rollback/` (0700 root): the path of the live controller release, a copy of the deploy registry directory, the base line, the list of the activation directories, the status as read, and `SUMS`. The test VM of the campaign is killed.
- **R1. The deploy command**, with the second read: the time the driver was stopped and that it was seen stopped, the status and its time, and whether the driver was continued or killed. After a kill, the four records of "After such an abort" and whether the abort is proved, and the rollout stops; the hold ends only as "How an abort ends" says.
- **R2. After the deploy:** the fresh activation record and the live release, recorded; the checks; the row of the table, named.
- **R3. The test steps**, for row 4 only, one at a time, each as its change states it and each followed by "The end of a test step"; the first that does not pass ends R3.
- **R4. The way back**, when a row or the end of a test step sends there, or by decision afterwards, with the list of the activation directories saved again before its command. It cancels the test steps not yet made.

## Unverified

Read from the code, the runbook and the reviews; nothing here was run.

- That `_SYSTEMD_INVOCATION_ID` with `systemctl show -p InvocationID` selects exactly the lines of the present run of `mjolnir.service` on that host is how journald is documented, not tried there. Nor that the invocation's start time and its earliest journal line can be compared as item 2 says.
- That a local driver stopped with `SIGSTOP` issues no activation while its `ssh` child carries the build is the review's trace of `scripts/deploy.sh:71–87`, `106–114`, confirmed in round 3 and not run. What an abort leaves on the host is what the rehearsal of the abort shows.
- That a fresh record is found by the saved list and its two paths was read from `release_control.py:287–292`, `332`, not tried. It is rehearsed beside the abort, with the journal selection of the first point (plan round 1): the list saved, an activation made, its record found and an older record of the same candidate passed over.
- That `mjolnir-gateway serving` gives the whole table in a form two readings of which can be compared host by host is the runbook's (`docs/runbooks/application-releases.md:255–256`), not tried for this comparison.
- The exact command of the runbook's controller rollback is cited, not restated.

## Answers to advise round 3

`reviews/2026-12-31-advise-3.md`; steer 21 and 22. Read before the answers: `scripts/release_control.py:280–336`; `docs/runbooks/application-releases.md:1170–1182`; `deploy/registry.ex:311–317`, `386–392`.

**Must change**

1. *Taken.* "After the deploy": six rows tried from the top, uncertainty first; a verified candidate divided into finding, other failure and clean; a confirmed return divided into clean and not clean, which holds and reports with no test step and no restart. An unreadable check is row 1 and so can no longer mean both a way back and no restart.
2. *Taken.* "The end of a test step": the hold ends only on the step's assertions and the repeated checks; a finding keeps the candidate and the hold and forbids the way back; a failed or unreadable check has a held exit.
3. *Taken.* "The registry precondition", item 4: decoded names all different and equal to the live names, each file's name the slug of its own name, no two names on one path. "A finding": no file is touched by hand; a test step's ordinary replacement is the one exception.
4. *Taken.* "The way back", "It is credited only on evidence".

**Should change**

- *Timestamps, the id read again, explicit unknowns: taken.* "The registry precondition", items 1 and 2; "A finding".
- *The driver seen stopped, `SIGKILL`, the abort's records and its rehearsal: taken.* "The second read" and "After such an abort"; step R1; task RH5 of this change.
- *The activation record and the live release: taken.* "After the deploy", "What is read first"; `rollback_requested` is row 1.

## Answers to advise round 1 of the plan

`reviews/2026-12-31-advise-plan-1.md`; steer 24. Read before the answers: `scripts/release_control.py:284–336`; `scripts/deploy.sh:68–114`; `gateway/cert_requests.ex:874–892`; `docs/runbooks/application-releases.md:255–256`.

**Must change**

1. *Taken.* "The hold", "Before the hold, existing evidence only"; step R0; task R0 of this change.
2. *Taken.* "The end of a test step": a pass alone permits the next step, on the same candidate read again; any other end closes R3; a way back cancels the rest. "The hold" binds its exception to that section; steps R3 and R4.
3. *Taken.* "The base line", "How it advances": the row, the routes it implies and the guests. "After the deploy", the checks: the gateway's actual table against the expected routes.
4. *Taken, in the plan alone (steer 24).* "The way back", "This rule controls for every change". The accepted contract of `DE` is not edited; where its R4 and this section differ, this section is the rule.

**Should change**

- *A proved abort and an unproved one: taken.* "How an abort ends"; step R1.
- *Direct entry into `lost`, and no comparison with `main`: taken.* The last paragraph of "The certificate-store precondition"; "A finding".
- *The saved list and the fresh record with both paths, rehearsed: taken.* "After the deploy", "What is read first"; row 1; "The way back"; steps R0, R2 and R4; "Unverified"; task RH5 of this change. The pointer in `DE`'s tasks to "the other three rows" is left as it is, because that directory is not edited now.
