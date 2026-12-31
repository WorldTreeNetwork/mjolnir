# Design

Second text, 2026-12-31, written against `main` at `0bf37fbb`. The first text (`c0dcf4ca`) had six forks; all are decided in [`steer.md`](steer.md), cited below as "steer point n". The registry rule of the first text (its D2, Part A) has moved to [`add-domain-edit-on-current-row`](../add-domain-edit-on-current-row/design.md), cited as `DE`, which ships first (steer point 1). Every rule is stated here once (steer point 8); [`proposal.md`](proposal.md), [`tasks.md`](tasks.md) and the [spec delta](specs/serialised-vm-stop/spec.md) cite decisions by number.

**Numbering.** The decisions keep the numbers of the first text, so that the steer's references hold. D2 no longer states the moved rule; it states what this change relies on from `DE`.

Words. **A** is the previous VM of a deploy, **B** the new one. **The decision** is everything from taking A's lock to sending the stop. **Fact n** is a numbered fact of the proposal. `SQ` is `add-gateway-serving-query`, `RP` is `remove-elixir-gateway-parser`. Line numbers are those of `0bf37fbb`; paths without a root are under `lib/mjolnir/`.

## D1. A later publication alone cannot make a stop wrong, so the stop stays where it is

*Decided (steer point 7).* This change adds no mechanism against a later publication of the controller, and does not touch the route reconciler. The reviewer is asked to break the argument of this section first. It is the only place where the argument is made.

**The schedule the reviews gave** (`../add-gateway-serving-query/reviews/2026-12-29-advise-1.md`, must-fix 1; the draft called it S1). H is the app's name.

1. A deploy replaces A with B. Its publication is confirmed: H is served at B.
2. A second deploy replaces B with C. Its registry write names C (`deploy/runtime.ex:433–443`, `501`). Its publication has written the generated file and its reload is held just before the gateway swaps tables.
3. The first deploy, under A's lock, asks the gateway (`runtime.ex:618`, `632–680`). The answer still shows H at B alone and no route to A.
4. The swap happens. H is now served at C.
5. The first deploy reads A's count and epoch. They equal those of the displacement (`runtime.ex:619`, `732–746`). It stops A.

The review's variant: in place of the second deploy, a domain removal leaves H with no route.

**What is true at step 5.** No registry row names A: the first deploy's write named B, the second deploy's write named C, and A's count has not moved since the displacement, which is what step 5 read. No published route points to A: the generated file of step 2 was built from rows that name C. A serves nothing and nothing will route to it. Stopping A is what a deploy is for. What the schedule shows is that the condition "H is served at B" no longer holds when the stop is sent. That condition is about B, and nothing about A depends on it once A is named by nothing.

In the variant, the removal writes the row it holds. When it read the row after the first deploy's write, the row names B and the same holds. When it read the row before, it writes A back: that is not a publication superseding evidence, it is the stale registry write that `DE` closes (D2).

**The argument, as claims a reviewer can test.** A stop of A is wrong when, after it, something the controller publishes or the gateway serves points to A, or a row names A.

- **C1. One publication at a time, built from a registry read made after it started, and none restores an earlier file.** The reconciler starts a worker only when none runs (`gateway/route_reconciler.ex:201–216`); a deploy that asks during a render waits for the next one (`:193–199`); the worker is the only caller of `Routes.render_and_reload/1` (`route_reconciler.ex:304`), which with routes enabled goes to the publisher (`gateway/routes.ex:254–276`); the publisher reads the registry inside its run (`gateway/publisher.ex:58–59`, `688–696`); the generated file is replaced only by renaming this run's candidate (`publisher.ex:85–89`), and a failed run removes its candidate and nothing else (`:633`). The direct write of `routes.ex:290–320` runs only with routes disabled, and then a deploy takes the immediate cutover and never reaches this decision (`runtime.ex:507–513`). *Breaks if:* a second writer of the generated file exists, or a run can rename a file built from an earlier read after a later run has renamed.
- **C2. A route's target is a function of a VM id.** A route is built from a row with a domain, a port and a service VM, or from a configured extra that gives a VM id or an app whose row gives one (`routes.ex:90–111`, `333–370`); the address is the one of that id (`routes.ex:274`, `433`). *Breaks if:* a route source exists that is neither.
- **C3. An extra that names A keeps A from the displacement on.** The registry computes `named` over all rows and all extras at the write (`deploy/registry.ex:256–303`), and a named VM is never stopped (`runtime.ex:606–607`). An extra that reaches A through an app is covered by that app's row. *Breaks if:* the list of extras changes while the controller runs. No code of the controller changes it (`routes.ex:634`); a person changing the application's configuration in the running node is outside the claim.
- **C4. Every write of a row that names A raises A's count, inside the registry process.** The writes are `put` (`registry.ex:147–163`, the raise at `:154`, `249–254`) and, with `DE`, `set_domain`. Deleting a row names nothing (`registry.ex:180–182`, `197–209`). A restarted registry has another epoch (`registry.ex:143`, `184–186`). *Breaks if:* a write path skips the raise, or the count is kept under a spelling that differs between writer and reader (`registry.ex:185`, `250`, `305`).
- **C5. The count is read last, under A's lock.** Step 6 of D3; on `main`, `runtime.ex:610–619`. A write that named A before that read keeps A. *Breaks if:* a condition that can take time is read after the count. D3 puts only a lookup in the VM registry and one clock reading after it.
- **C6. After the count read, no writer can name A.** The writers of rows are three.
  - *An adoption* holds A's lock from before its read to after its write (`api/adopt.ex:48–71`). The decision holds the same lock until the worker ends (D3, D5). An adoption that gets the lock afterwards reads A's state first and is refused when A has accepted a stop (`adopt.ex:49`, `84–90`; `vm.ex:426–441`).
  - *A deploy* names the VM its own spawn returned (`runtime.ex:235–238`, `327–329`, `433–435`), and a spawn makes a new id (`vm.ex:269`). The one exception: A is such a VM, started by a deploy that has not yet written its row, and an operator has force-adopted it elsewhere in between. That is bead `mjolnir-k9rm`, left out (steer point 4; D9, limit 1).
  - *A domain edit* writes the VM id the row has at that moment (`DE` D1). A row that names A at that moment was written naming A by one of the two writers above, so by C4, C5 and the two points above it either raised the count before the read or could not happen.
  *Breaks if:* a fourth writer of rows exists. In `lib`, `Registry.put` is called from `runtime.ex:501`, `adopt.ex:66` and, until `DE`, `domains.ex:89` and `132`.

From C1 to C6: after the count read, no row names A and none can come to name A, so no publication of the controller, at any later time, has a route to A. What somebody outside the controller saves is D9, limit 4, and what the controller's own base-file editor writes back is D6.

**What the argument does not give.** It does not make "H is served at B" true at the moment of the stop. When a later publication has already taken H elsewhere at step 3, the gateway's answer keeps A, as on `main` (`runtime.ex:696`); nothing stops that A later (D9, limit 2). When B dies between step 3 and step 5, A is stopped and H is down; A would not have served H either, because no row names it.

**Why the stop is not moved.** The draft moved the decision into the reconciler to exclude step 4. Three of the five must-fix items of `SQ` review 3 exist only because of that move (DECISION 14 on `mjolnir-08hs`): whose confirmation governs a delayed stop (item 3), a state read taken before queueing (item 1, second half), and a reconciler held by unbounded work (item 4). Here a deploy decides on its own publication, the state is read under the lock, and slow work is cut off by D5 without holding publications. `gateway/route_reconciler.ex` and `gateway/publisher.ex` are not edited.

*Not chosen: the stop as a step of the reconciler.* It adds a waiting set, expiries, a second owner of the VM lock and up to 16 s without publications per stop, to exclude a schedule in which the stop is right.
*Not chosen: keep A whenever a publication is in flight at the decision.* A deploy's own VM events ask for a render, so nearly every deploy would keep its previous VM.

## D2. What this change relies on from `add-domain-edit-on-current-row`

*Decided (steer point 1).* The rule that a domain edit changes the row as it is, with the actor, is `DE` D1 and is not restated here. `DE` is built, reviewed and deployed before this change.

This change relies on three things of it, and on nothing else:

1. A domain edit writes no VM id but the one the current row names (`DE` D1, step 4). C6 of D1 uses it.
2. A domain edit raises the count of the VM its row names, after the file is in place (`DE` D1, step 5). C4 of D1 uses it.
3. `deploy/registry.ex` keeps the conditions R1 to R7 of `DE` D3, each under a test of its own. This change does not edit `deploy/registry.ex`, `api/domains.ex` or the router.

Without `DE` deployed, D1's claim has a second exception besides `mjolnir-k9rm`: the stale write of a domain edit. D3 to D7 hold either way.

## D3. The order of the decision

The deploy's steps before the decision are those of `main` and stay in the deploy's process: the publication's result, the new VM's address, the name served alone at B in the publication's check, nothing displaced, and `named` (`runtime.ex:559–607`). One line is added: before it asks for the publication (`runtime.ex:560`), the deploy notes the base-file activity (D6).

The decision then runs in one process, **the stop worker**, which the deploy starts for this one decision and which does nothing else. Its home is a new module, `Mjolnir.Deploy.Stop`. In this order:

1. Take A's lock (`Mjolnir.Deploy.VmLock.transact/2`, unchanged). The worker holds it until it exits.
2. Resolve A's registered process once. Read the state from that process. It must be `running` with a normalised address, and that process must still be the registered one. *(as `vm.ex:506–516`)*
3. In the body of the publication's check: the name served alone at B, and no route that points to A's address. *(as `runtime.ex:616–617`, `748–753`)*
4. Read the clock: *t_e*. Ask the veto. *(as `runtime.ex:632–680`: only for a `socket` or `unchanged` confirmation, not under `off`)*
5. The base-file activity equals the note, and the note shows none in flight (D6).
6. A's registry count and epoch equal those of the displacement. *(as `runtime.ex:732–746`; read last among the evidence, as the living requirement says)*
7. A's registered process is still the one of step 2. *(as `vm.ex:518`)*
8. Read the clock: *t_c*. It must be before the send limit, and less than the evidence window after *t_e* (D5).
9. Tell the deploy `dispatching`. Then send the stop request to that one process, with the expiry *t_c* plus the accept window (D4).
10. Wait for the VM's answer and for its end (D4, D5), and report.

A failed condition ends the worker with `kept` and the word of D7; nothing was sent. Steps 2, 3, 4, 6 and 7 are the conditions of `main` in the order of `main`. Steps 5 and 8 are new and can only keep. Step 9 replaces `GenServer.stop/3`. The worker never calls `Mjolnir.VM.stop/1`, whose fallback kills the hypervisor by id (`vm.ex:469–495`).

**The single place where "send the stop" is decided** is step 9 of the stop worker. While deciding it holds A's lock and nothing else: not the base-file lock, not the reconciler. What bounds it in time is D5.

The immediate cutover of an app without a routed domain (`runtime.ex:507–513`, `874–895`) is not touched.

## D4. A stop request expires in the VM

*Decided (steer point 3).*

**The race on `main` (reachable).** `VM.stop_if/2` sends the stop with `GenServer.stop(pid, :normal, timeout)` (`vm.ex:519`). When A's process is busy in a long call, for example a snapshot (`vm.ex:2084`), the wait ends after ten seconds with an exit, which is caught and reported as `not_confirmed` (`vm.ex:524–526`); the deploy reports A as kept (`runtime.ex:622–625`). The termination request is still in A's mailbox. A stops when its process is free again, at any later time, on evidence of any age, after the lock has gone and after an operator may have adopted A back.

**The rule.** The worker sends a call `{:stop_by, expiry}`, where `expiry` is a reading of the node's monotonic clock in milliseconds. `Mjolnir.VM` handles it as an ordinary call, in mailbox order:

- its own clock reads at most `expiry`, and its state is `running`: it answers `:accepted` and stops with reason `:normal`, through the `terminate/2` every stop takes today;
- otherwise it answers `{:refused, :expired}` or `{:refused, :not_running}` and goes on.

A request taken from the mailbox after its expiry does nothing. So this request can begin to stop A only until the expiry, which D5 puts at most 17 s after the worker started and at most 5 s after the evidence. That is the whole claim. It does not say the deploy always learns which of the two happened (D7, `unknown`).

The worker monitors A's process before it sends, sends once, and never sends a second request. It waits for an answer until one second after the expiry. After `:accepted` it waits for the end of the process for `:vm_stop_timeout_ms` (10 s, the wait of today).

`VM.stop_if/2` has no other caller in `lib` (Fact 4) and leaves with its last caller. `Mjolnir.VM.stop/1` and `mj kill` are not changed.

*Not chosen: keep `GenServer.stop/3` and name the result `unknown`.* The race is then reported and not closed: after `unknown` the VM may stop at any later time. DECISION 11 of the campaign bounded the claim of `SQ` and left this race to this node (steer point 3).
*Not chosen: a stop the worker can withdraw.* A withdrawal is a second message that can sit behind the first.

## D5. One deadline

On `main` nothing bounds the decision: `:global.trans/3` retries without limit (`deploy/vm_lock.ex:10–13`), and OTP's lock primitive waits without limit even for one attempt (`SQ` review 3, item 4). The state read may take 10 s, the count read 5 s, the wait for the stop 10 s.

The numbers, each an application setting so that tests can shorten them:

| Name | Default | Meaning |
|---|---|---|
| `:stop_decide_ms` | 15 000 | from the worker's start *t0* to the **send limit** *t0* + 15 s |
| `:stop_evidence_ms` | 3 000 | the **evidence window**: *t_c* − *t_e* must be less |
| `:stop_accept_ms` | 2 000 | the **accept window**: the expiry is *t_c* + 2 s |
| `:vm_stop_timeout_ms` | 10 000 | the wait for A's end after `:accepted` (existing) |

**Who owns what.** The worker owns the lock, the evidence and the send. The deploy owns the deadline. The deploy monitors the worker and waits for its report until the **end**: send limit + accept window + 1 s + `:vm_stop_timeout_ms` + 1 s, 29 s with the defaults. At the end, or when the worker dies, the deploy kills the worker, waits for its `DOWN`, and then looks once in its own mailbox for `dispatching`. Not found: `kept`, word `deadline` (or `internal` for a worker that died by itself). Found: `unknown`. The `DOWN` of a process arrives after every message it sent to the same receiver, so this look is exact. `dispatching` is sent before the request, so a worker that died between the two gives `unknown` with nothing sent, which errs to the safe side.

**How late work is kept from sending.** Step 8 makes one clock reading serve twice: the send is allowed only before the send limit, and the expiry is computed from that same reading. A worker that stalls anywhere before step 8 fails step 8. A worker that stalls between step 8 and the send delivers a request that has expired. A killed worker sends nothing. So no stall of any primitive, the lock, a file read or a call, can make A begin to stop after send limit + accept window.

**Cleanup.** The lock belongs to the worker's process and goes when that process ends or is killed (OTP releases the locks of a dead holder; task TB4 asserts it, it is not taken on trust). Every sub-step keeps its own timeout of today, cut to what is left before the send limit.

The deploy's wait for its publication (up to 45 s, `route_reconciler.ex:76`) is before all this and unchanged.

## D6. A base-file edit in flight keeps the VM

*Decided (steer point 2).*

**The race on `main` (reachable).** A certificate install runs in the process of the API request or of the nightly renewal. Under the base-file lock it reads the whole `gateway.toml` (`gateway/certs.ex:120`, `366`), does its work, and writes its edited copy back (`certs.ex:389`, `428–441`); the reload follows outside the lock (`certs.ex:127`, `720–722`). Neither the route worker nor the stop looks at that lock (`gateway/base_file.ex:11–14`).

1. Someone outside the controller saves a `[[route]]` from name J to A's address in the base file, without a reload.
2. An install reads the base file, with J in it.
3. The same someone removes J from the base file.
4. A deploy displaces A. Its publication's check reads the disk: no J. It is confirmed. The veto finds the live table clean. A is stopped.
5. The install writes its copy, with J, and reloads. J is routed to a stopped VM.

Steps 1 and 3 need a person who edits the base file twice within the seconds of one install. The writer of step 5 is the controller, which is why this is not under the campaign's exclusion of files saved by others.

**The rule.** `BaseFile.transact/1` counts. Two counters, `began` and `finished`, live in one `:atomics` reference that `Mjolnir.Application` creates before it starts any child. Once `transact/1` holds the lock it sets `finished` to `began` (a holder that was killed left them apart, and under the lock nobody else is in flight), adds one to `began`, runs the function, and on every way out sets `finished` to `began`. `BaseFile.activity/0` returns `{began, finished}`, or `:unknown` when the reference does not exist.

The deploy notes the activity before it asks for its publication (D3). Step 5 of the decision passes only when the note is a pair of equal numbers and the activity read now is the same pair. `:unknown` keeps.

**Why this is enough.** The publication's check reads the disk after the note. Take any base-file edit of the controller:

- it began before the note and had not finished: the note's numbers differ. Kept.
- it began after the note and before step 5: `began` has moved. Kept.
- it finished before the note: its write is on disk before the check, so J is in the check's body and step 3 keeps, or J is already live and the veto keeps.
- it begins after step 5: it reads the disk after the check. What it writes back has J only if somebody saved J after the check, which is the campaign's standing exclusion (D9, limit 4).

The accepted cost (steer point 2) is a kept VM whenever a deploy's cutover overlaps any base-file edit: an install, a renewal that has blocks to renew, or one of the three other edits (`certs.ex:190`, `227`, `264`). It is named in the journal and to the deployer by the word `base` (D7). The rule holds on every confirmation path and under every value of the serving setting.

`gateway/certs.ex` is not edited. When node `mjolnir-08hs.8` removes the `[[cert]]` editor, the counter stays correct for the edits that remain.

*Not chosen: the decision takes the base-file lock and checks the disk under it.* It needs a `config check` inside the decision on both paths (the decision on `main` reads no file), a second lock with an order, and a bound on a lock that an install may hold through a validation.
*Not chosen: leave it to node `mjolnir-08hs.8`.* That node waits on the owner and has no date; until then only a runbook rule would stand against the schedule.

## D7. Three results, and what the deployer and the journal are told

*Decided (steer point 6).*

The cutover of an app with a routed domain ends in exactly one of:

| Result | When | Deploy's result | Journal |
|---|---|---|---|
| **stopped** | A's process was seen to end after `:accepted`; or nothing was displaced | no `route` field, as today | info `Deploy.Runtime: <app> previous VM <id> stopped` (no line when nothing was displaced) |
| **kept** | nothing was sent, or the VM answered `refused` | `route: "pending"`, `route_detail`, `previous_vm: "kept"`, `previous_vm_id`, `previous_vm_reason` | warning `Deploy.Runtime: <app> previous VM <id> kept (<word>)`, then the sentence |
| **unknown** | `dispatching` was sent and neither a refusal nor the end of the process was seen in time | the same with `previous_vm: "unknown"` | warning `Deploy.Runtime: <app> previous VM <id> unknown (<word>)`, then the sentence |

`route: "pending"` keeps its place and from here on means that the cutover is not complete; the sentence says what is. `route_detail` reaches the deployer as a progress line, as today (`deploy/orchestrator.ex:624–628`, `669–671`). The existing lines `Deploy.Runtime: veto kept the previous VM (<word>)` stay as they are, because the runbook counts them.

**The words.** A closed list. A word outside it is logged as `internal`.

| Word | Condition that failed | Sentence |
|---|---|---|
| `route` | the publication was not confirmed, or the new VM's address is unknown | S1 |
| `omitted` | the name is among those the publication left out | S1, with the conflicting file as today |
| `served` | the name is not served alone at B in the publication's check | S1, with the conflicting file as today |
| `named` | another row or an extra named A at the displacement | S2 |
| `state` | A's state could not be read, is not `running`, or has no address | S2 |
| `untyped` | step 3, and the check's routes carry no endpoint (`Hosts.untyped?/1`, `gateway/hosts.ex:129–132`) | S2 |
| `points` | step 3, a route in the check points to A's address | S2 |
| `veto` | step 4; the veto's own word is in the veto's line | S2 |
| `base` | step 5 | S2 |
| `count` | step 6 | S2 |
| `process` | A's registered process changed (steps 2 and 7) | S2 |
| `stale`, `deadline` | step 8, or the deploy's end | S2 |
| `expired`, `not_running` | the VM refused | S2 |
| `internal` | the worker died by itself, or an unknown word | S2 |
| `no_answer`, `ending` | `unknown`: no answer by expiry + 1 s; accepted and not ended in time | S3 |

- **S1**, unchanged from today (`runtime.ex:798–809`): "the route is not confirmed; previous VM `<id>` may still be running. Check that no route or app still uses it before mj kill `<id>`. Until then both versions can run, including scheduled jobs against a shared database."
- **S2**: "the route is confirmed; previous VM `<id>` was kept (`<word>`) and is still running. Check that no route or app still uses it before mj kill `<id>`. Until then both versions can run, including scheduled jobs against a shared database."
- **S3**: "the route is confirmed; a stop was sent to previous VM `<id>` and it was not seen to end (`<word>`). It may be ending or may still be running: see mj info `<id>`. Check that no route or app still uses it before mj kill `<id>`."

This corrects finding F1 of the `RP` rehearsal (`../remove-elixir-gateway-parser/rehearsal.md`): a VM kept for an untyped check, and every other VM kept after a confirmed route, is no longer reported as "the route is not confirmed". The deployer reads S2 with the word `untyped`.

*Not chosen: also `route: "confirmed"` for a VM kept after a confirmed route.* It changes the meaning of an absent `route` field and on the order of a hundred assertions, for no gain to the deployer (steer point 6).
*Not chosen: journal words only.* The deployer would still read "the route is not confirmed" for a confirmed route.

## D8. The comparison with `87eec25f` ends for the files this change edits

*Decided (steer point 5).*

When this change is built, `DE` has landed, and `test/mjolnir/gateway/veto_test.exs` compares three files with commit `87eec25f`: `vm.ex` and `deploy/vm_lock.ex` byte for byte (`veto_test.exs:21–30` on `main`, less the two entries `DE` removes), and `deploy/runtime.ex` outside permitted hunks (`:31–66`). `RP` D8 and D11 hold those files still for every node but this one, which owns the stop.

- `deploy/vm_lock.ex` is not edited. Its comparison stays.
- `vm.ex` leaves the comparison in the commit that adds the request of D4.
- `deploy/runtime.ex` leaves it in the commit that moves the decision into the worker (D3).
- The router's comparison (`veto_test.exs:68`) is not this change's: this change does not edit the router.

**The condition.** In the commit that lifts the comparison for a file, each condition that file guards has a test of its own, and the builder's report shows for each a mutant that the test catches. A mutant is one named edit of that commit's code, made in the working tree and never committed; the report gives the mutant, the test and the line of its failure. The order test lands in the first of the two commits.

The conditions `vm.ex` guards, in `stop_if/2`:

| | Condition | Where |
|---|---|---|
| V1 | The process is resolved once, and the state is read from that process | `vm.ex:507–512` |
| V2 | A state that is not `running` sends nothing | `vm.ex:515` |
| V3 | A process replaced during the state read sends nothing | `vm.ex:515` |
| V4 | A process replaced during the caller's conditions sends nothing | `vm.ex:518` |
| V5 | A failed or timed-out read or stop is not followed by a kill by id | `vm.ex:524–526`, against `:476–490` |
| V6 | A VM registry that is restarting counts as unknown, not as absent | `vm.ex:531–534` |

and, new with the commit, V7 and V8: a request past its expiry, and a request to a VM that is not `running`, are refused and change nothing (D4).

The conditions `deploy/runtime.ex` guards are the steps before the decision and steps 3, 4 and 6 of D3: the publication confirmed (`runtime.ex:560–579`); the name not left out (`:562–565`); the new VM's address known (`:588–592`); the name served alone at B (`:594–599`); nothing displaced is not a keep (`:603–604`); `named` (`:606–607`); A's address known (`:614–616`); no route to A in the check (`:617`); the veto and each of its words (`:618`, `689–700`); count and epoch (`:619`, `732–746`); and that an app without a routed domain takes the immediate cutover (`:507–513`).

**The order test** records the reads of a clean stop through the seams. In the commit that lifts `vm.ex` it asserts the order of `main`: state, check body, veto, count, process, stop. In the commit that lifts `runtime.ex` it asserts the order of D3.

The cases of the earlier controller's keeps (`SQ` spec, "Every keep of the earlier controller") stay and must pass unchanged in meaning; where they assert the sentence, they assert S1 or S2 by the table of D7.

*Not chosen: compare against this change's base commit with a list of permitted hunks per commit.* The list is long, because the decision moves to another module, and is worthless once the change has landed.

## D9. What this change does not close

*Decided (steer point 4) for limits 1 and 2.* Each with its owner. The spec delta repeats none of the reasons.

1. **A VM adopted before its deploy committed** (`mjolnir-k9rm`). Deploy X starts A and has not yet written its row; an operator force-adopts A into app Y while Y deploys B; Y displaces and stops A; X's write then names a stopped VM. It is the one registry write that introduces a VM id without that VM's lock (`runtime.ex:501`), and the one stated exception to D1. *Not chosen: take it in.* `commit/5` would take the new VM's lock around its write and refuse when that VM no longer answers as running; every deploy test with a fake `spawn` would have to supply that answer, and a refused deploy would hold a VM that now belongs to another app.
2. **A kept VM is not stopped later** (`mjolnir-migo`). A later stop is a decision without a deploy watching it and needs its own evidence and its own record that survives a restart. This change adds reasons to keep (`base`, `deadline`, `stale`, `expired`), each rare, and gives every kept VM a word in the journal, which is what a later retry would start from.
3. **Confirmation by inference.** There is no veto on that path, so a reload that somebody else caused and that is in flight at the decision is not seen (`SQ` review 3, item 2, second part). D4, D5 and D6 hold on that path as on the others. Owner: node `mjolnir-08hs.7`, which removes the path. Until then production uses it only while no entry exists at the socket path.
4. **A file saved by someone outside the controller after the publication's check**, and any reload that loads it. The campaign's standing exclusion (DECISION 11).
5. **The health of B**, connections opened under an earlier table, the reuse of an address, an app without a routed domain. As in the `SQ` requirement.
6. **A stop that was accepted and is slow to finish.** After `unknown` with the word `ending`, A is terminating. Nothing here shortens `terminate/2`.

## D10. Order of commits

One invariant binds, not a list (steer point 8): **every commit compiles with no warning that is not in `openspec/changes/remove-elixir-gateway-parser/logs/warnings-4acf8ce9.txt`, and passes the gateway, deploy and API suites on its own. A test, a fixture or a caller is changed in the commit that breaks it.** A missing entry in the inventories below is a should-change of the review.

The base is `main` with `DE` landed.

1. `BaseFile` counts, and `Mjolnir.Application` creates the counters. No reader yet. *Breaks:* nothing expected; tests that start `BaseFile` users without the application get `:unknown` from `activity/0`.
2. `Mjolnir.VM` answers `{:stop_by, expiry}`. `stop_if/2` still exists. The tests of V1 to V8 and the order test of `main`'s order (D8). *Breaks:* the entry `vm.ex` in the byte comparison of `veto_test.exs`.
3. `Mjolnir.Deploy.Stop`, the worker of D3 to D5, with its own tests against stand-ins. No caller yet.
4. `Deploy.Runtime` notes the activity, starts the worker, and reports by D7; `VM.stop_if/2` and the helpers that moved leave; the order test asserts D3. *Breaks, not exhaustive:* the comparison of `runtime.ex` and the string assertions beside it (`veto_test.exs:31–66` and its helpers from `:299`); `Mjolnir.Test.StandInVm` and the cutover support (`test/support/gateway_cutover.ex`), which must answer the request; every test that injects `stop_if` (`cutover_test.exs`, `veto_deploy_test.exs`, `path_split_test.exs`, `serving_query_test.exs`, `veto_test.exs`); every assertion of the sentence or of a bare `:pending` for a VM kept after a confirmed route (`cutover_test.exs`, `cutover_paths_test.exs`, `veto_deploy_test.exs`, `serving_real_test.exs`, `publication_test.exs`, `no_answer_test.exs`); `runtime_test.exs`, `runtime_guest_test.exs`, `runtime_registry_integration_test.exs`.

## D11. Tests

A rule that guards a stop has a test that fails when the rule is broken; the task names the wrong implementation. Races are forced with gates, not with sleeps: a gate is a function the test passes through the existing `ops` seam, which blocks until the test releases it. The worker takes one more seam for this, `:at`, called with the step's name before steps 4, 5, 6, 7, 8 and 9; it is absent in production. The clock of the worker and of the stand-in is the seam `:now`. Where a test must outlast a window, it shortens the setting of D5; it does not wait the default.

The tests against the real gateway need the hooked binary (`cargo test --no-run` in `native/mjolnir_gateway`, then `MJOLNIR_REQUIRE_GATEWAY_BINARY=1`; FACT 27 and 28 of the campaign). Which tests those are is in the tasks.

## D12. Rehearsal, rollout and the way back

**Nothing on disk changes shape.** The counters and the request live in memory, and this change writes no row. So the way back is the controller release that was live before.

**The restart preflight.** Immediately before every step that restarts the controller, in rehearsal and on production: `CertRequests.status/0`. Under `value: {:unresolved, :unreadable}` or `{:unresolved, :lost}` there is no restart and no deploy; "Withdraw by hand" of `docs/runbooks/application-releases.md` comes first. Before a rollback of the controller the same, and zero claims.

**Order.** This change's controller deploy comes after the deploy of `DE` is done and recorded, which itself comes after A3 of `RP` (`DE` D6). It never stands in for either.

**Deploy command.** `MJOLNIR_CALL_ARTIFACT=/var/lib/mjolnir/call-artifacts/<build_id> MJOLNIR_CALL_ARTIFACT_SHA256=<sha256> MJOLNIR_REQUIRE_CALL_PAGE=1 ./scripts/deploy.sh root@45.76.77.97 --app-only`, with build and digest from `clients/call-crypto/logs/artifacts/`. The gateway is not deployed by this change. The campaign's test VM is killed before it (`mjolnir-08hs.20`).

The lines themselves are in the tasks. The previous VM of the rehearsal is a stand-in process, as in the `RP` rehearsal: the test VM has no KVM.

## Answers to what the draft owed

"Review n" is `../add-gateway-serving-query/reviews/2026-12-29-advise-n.md`.

| Owed | Answer |
|---|---|
| Review 1, item 1: a later publication supersedes the final observation | D1 |
| Review 3, item 1: the final check of the registered process; the body the conditions judge; the state read taken before the lock | Not moved: steps 2, 3 and 7 of D3 are those of `main`, the state is read under the lock |
| Review 3, item 2: the base file restored by the controller | D6 |
| Review 3, item 2, second part: inference has no observation at rest | D9, limit 3 |
| Review 3, item 3: whose confirmation path governs a delayed stop | Does not arise: no stop waits behind another publication (D1) |
| Review 3, item 4: the bound rests on unbounded operations | D5 |
| Review 2, item 1: reloads the controller causes outside the route worker | D6 for the base file; a reload of files nobody in the controller changed loads what the check read |
| Review 2, item 2: "kept" cannot be promised for a failed stop | D4, D7 |
| Review 2, item 3: a VM adopted before its deploy committed | D9, limit 1 |
| Review 2, item 4: a domain edit authorised on the row it changes | `DE` D1 |
| Review 3, note 3: message and lock semantics | D5: monitor, one send, `DOWN` before the look for `dispatching`; D3: never `VM.stop/1` |

## Unverified

Read from the code and the reviews, not run. No suite, build or host was used for this text.

- That OTP releases a `:global` lock when its holder is killed is from OTP's documentation. D5 depends on it; task TB4 tests it.
- That a call answered with `:accepted` and a `:normal` stop runs the same `terminate/2` as `GenServer.stop/3` in every state of `Mjolnir.VM` was read at `vm.ex:2566–2577` only (`:normal` does not take the detach branch, `vmm_scope.ex:167`). The builder checks it before task B2.
- That no function inside a `BaseFile.transact/1` body calls `transact/1` again was read from the four call sites (`certs.ex:120`, `190`, `227`, `264`), not traced through every helper. D6's counter assumes it; task TB6 asserts it for `ensure/2`.
- That an adoption arriving after an accepted stop is refused (C6 of D1) rests on a state read queued behind a terminating process ending in an exit (`vm.ex:426–441`). Task TB3 tests it with a stand-in, not with a real VM.
- Which existing tests already cover V1 to V6 and each condition of `runtime.ex` in D8 was not mapped. The cutover and veto tests exercise most of them; the builder maps or adds them (task B5).
