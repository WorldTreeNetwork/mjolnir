# Design

Second text of this change after its review, 2026-12-31: advise round 1 (`reviews/2026-12-31-advise-1.md`, send-back, eleven points) and steer 9 to 14. Written against `main` at `57d0f93d`; `lib/`, `test/` and `scripts/` are unchanged since `0bf37fbb`, so the line numbers are those of both. The text the review read is commit `ce2140bc`. Places amended now carry "(second text, 2026-12-31)"; the last section answers the review point by point.

Third text, 2026-12-31: the split of steer 15, and nothing else. The registry's load rule moved to [`add-registry-complete-load`](../add-registry-complete-load/design.md) (`RL`, node `mjolnir-08hs.31`), which ships first: the rule of D1, condition R13 of D8, commit 0 of D10, tasks B0, TB10 and RH10, and the journal precondition of D12. What stays here is what this change relies on from it (D2) and the word a deploy gives a VM kept for that reason (D7). `lib/`, `test/` and `scripts/` are still those of `0bf37fbb`. Places amended now carry "(third text, 2026-12-31)".

Fourth text, 2026-12-31: advise round 2 (`reviews/2026-12-31-advise-2.md`, send-back, seven points, five of them repeats) and steer 17 to 23. D8 is rewritten: `vm.ex` and `deploy/runtime.ex` stay compared, by permitted hunks. D7's classification is rewritten as one total table. D5 has the guard as the reviewer states it and the bound the deploy holds itself. `lib/`, `test/` and `scripts/` are still those of `0bf37fbb`. Places amended now carry "(fourth text, 2026-12-31)"; the last section answers round 2. One fork is reported with this text, on the division of D8.

**Steer n** is point n of [`steer.md`](steer.md). `DE` is [`add-domain-edit-on-current-row`](../add-domain-edit-on-current-row/design.md), now at its fifth text (`e2081653`; fourth text, 2026-12-31: this line named its second), which ships first (steer 1). `RL` is at its second text (`fa989d9f`). Every rule is stated here once (steer 8); [`proposal.md`](proposal.md), [`tasks.md`](tasks.md) and the [spec delta](specs/serialised-vm-stop/spec.md) cite decisions by number.

**Numbering.** The decisions keep the numbers of the first text (`c0dcf4ca`), so that the steer's references hold. D2 states what this change relies on from `DE` and, since the third text, from `RL`.

Words. **A** is the previous VM of a deploy, **B** the new one. **The decision** is everything from taking A's lock to the VM's answer. **Fact n** is a numbered fact of the proposal. `SQ` is `add-gateway-serving-query`, `RP` is `remove-elixir-gateway-parser`. Paths without a root are under `lib/mjolnir/`. Adoption is `api/adopt.ex`. **Routed** means: the row the deploy wrote has a domain and routes are enabled (`deploy/runtime.ex:507`). **Distinct displacement** means: the write replaced a row whose VM has another canonical id than B (`runtime.ex:603`, `811–813`).

## D1. A later publication alone cannot make a stop wrong, on a registry that loaded completely

*Decided (steer 7, steer 9).* This change adds no mechanism against a later publication of the controller and does not touch the route reconciler. The argument needs one rule in the registry, which is `RL`'s (third text, 2026-12-31; steer 15: the second text added it here). This is the only place where the argument is made.

Advise round 1 tried the argument first: claims C1 to C5 hold, and C6 was broken as an exhaustive proof by a registry that had skipped a row at its start. C6 is rewritten below and claims what holds (second text, 2026-12-31).

**The schedule the earlier reviews gave** (`../add-gateway-serving-query/reviews/2026-12-29-advise-1.md`, must-fix 1). H is the app's name.

1. A deploy replaces A with B. Its publication is confirmed: H is served at B.
2. A second deploy replaces B with C. Its registry write names C (`deploy/runtime.ex:433–443`, `501`). Its publication has written the generated file and its reload is held just before the gateway swaps tables.
3. The first deploy, under A's lock, asks the gateway (`runtime.ex:618`, `632–680`). The answer still shows H at B alone and no route to A.
4. The swap happens. H is now served at C.
5. The first deploy reads A's count and epoch. They equal those of the displacement (`runtime.ex:619`, `732–746`). It stops A.

**What is true at step 5.** No registry row names A: the first deploy's write named B, the second's named C, and A's count has not moved since the displacement. No published route points to A. A serves nothing and nothing will route to it. What the schedule shows is that "H is served at B" no longer holds when the stop is sent. That condition is about B, and nothing about A depends on it once A is named by nothing.

**The argument, as claims a reviewer can test.** A stop of A is wrong when, after it, something the controller publishes or the gateway serves points to A, or a row names A.

- **C1. One publication at a time, built from a registry read made after it started, and none restores an earlier file.** The reconciler starts a worker only when none runs (`gateway/route_reconciler.ex:201–216`); a deploy that asks during a render waits for the next one (`:193–199`); the worker is the only caller of `Routes.render_and_reload/1` (`route_reconciler.ex:304`), which with routes enabled goes to the publisher (`gateway/routes.ex:254–276`); the publisher reads the registry inside its run (`gateway/publisher.ex:58–59`, `688–696`); the generated file is replaced only by renaming this run's candidate (`publisher.ex:85–89`), and a failed run removes its candidate and nothing else (`:633`). The direct write of `routes.ex:290–320` runs only with routes disabled, and then a deploy takes the immediate cutover and never reaches this decision (`runtime.ex:507–513`). *Held in round 1.*
- **C2. A route's target is a function of a VM id.** A route is built from a row with a domain, a port and a service VM, or from a configured extra that gives a VM id or an app whose row gives one (`routes.ex:90–111`, `333–370`); the address is the one of that id (`routes.ex:274`, `433`). This is not a claim that addresses are unique (D9, limit 5). *Held in round 1.*
- **C3. An extra that names A keeps A from the displacement on, for a fixed list of extras and a complete table.** The registry computes `named` over all rows and all extras at the write (`deploy/registry.ex:256–303`), and a named VM is never stopped (`runtime.ex:606–607`). No code of the controller changes the list (`routes.ex:634`). *Held in round 1.*
- **C4. Every successful write of a row that names A raises A's count, inside the registry process.** The writes are `put` (`registry.ex:147–163`, the raise at `:154`, `249–254`) and, with `DE`, `set_domain`. Deleting a row names nothing (`registry.ex:180–182`, `197–209`). A restarted registry has another epoch (`registry.ex:143`, `184–186`). Loading files at a start is not a write and raises nothing. *Held in round 1, for writes.*
- **C5. The count and the epoch are read last among the evidence, under A's lock.** Step 6 of D3; on `main`, `runtime.ex:610–619`. A write that named A before that read keeps A, and so does a registry restart that happened before it. A restart after that read is not seen by it. *Held in round 1, as a claim about order.*
- **C6. After the count read, nothing can newly name A, on two conditions.** (Second text, 2026-12-31.) A row can come to name A in two ways: a write, or a load at a start of the registry.
  - *By a write.* The writers of rows are three. An adoption holds A's lock from before its read to after its write (`api/adopt.ex:48–71`), the decision holds the same lock, and an adoption that gets the lock afterwards reads A's state first and fails for a process that has accepted a stop (`api/adopt.ex:49`, `84–90`; `vm.ex:426–445`). A deploy names the VM its own spawn returned (`runtime.ex:235–238`, `327–329`, `433–435`), and a spawn makes a new id (`vm.ex:269`); the one exception is bead `mjolnir-k9rm` (steer 4; D9, limit 1). A domain edit writes the VM id the row has at that moment (`DE` D1, step 5). In `lib`, `Registry.put` has no other caller than `runtime.ex:501`, `api/adopt.ex:66` and, until `DE`, `domains.ex:89` and `132`.
  - *By a load.* `Deploy.Registry` is restarted by its own supervisor, apart from everything else (`deploy/supervisor.ex:24–29`). The new process builds its table from the files (`registry.ex:138–143`, `383–410`). A file the earlier start could not read, and that this start can, is a row the earlier table did not have. Round 1 gave the schedule: J and H share A; a start skips J's file on a read error; H is redeployed to B and A is displaced with `named` false; the registry alone restarts after the count read and loads J; the next publication routes J to A; A is stopped. **The condition:** the epoch of the displacement began with a complete load, which `RL` D1 lets a decision know (third text, 2026-12-31; D2). Then every row on disk was in the table when `named` and the count were computed, every later change of the files went through a write (C4), and a later load can find nothing that names A.
  - *What the two conditions leave out,* each under D9: `mjolnir-k9rm`; a registry file changed by something other than the registry; a `delete` whose file could not be removed, which leaves a file its table no longer has (`registry.ex:197–208`; no caller in `lib`).

From C1 to C6: after the count read, under those conditions, no row names A and none can come to name A, so no publication of the controller, at any later time, has a route to A. What the controller's own base-file editor writes back is D6.

**The rule C6 rests on is `RL`'s** (third text, 2026-12-31; steer 15). How an incomplete load is known, what it does, what the journal says, how it ends, what a restart of `Deploy.Registry` alone does, and the two alternatives not chosen stood here in the second text and are now `RL` D1. D2 says what of it this change uses. This change's part is one line: at step 6 of D3 the answer `{:error, :incomplete_load}` keeps the VM with the word `registry` (D7).

**What the argument does not give.** It does not make "H is served at B" true at the moment of the stop. When a later publication has already taken H elsewhere at step 3, the gateway's answer keeps A, as on `main` (`runtime.ex:696`); nothing stops that A later (D9, limit 2). When B dies between step 3 and step 5, A is stopped and H is down; A would not have served H either, because no row names it.

**Why the stop is not moved.** The draft moved the decision into the reconciler. Three of the five must-fix items of `SQ` review 3 exist only because of that move (DECISION 14 on `mjolnir-08hs`). Here a deploy decides on its own publication, the state is read under the lock, and slow work is cut off by D5 without holding publications. `gateway/route_reconciler.ex` and `gateway/publisher.ex` are not edited.

*Not chosen: the stop as a step of the reconciler.* It adds a waiting set, expiries, a second owner of the VM lock and seconds without publications per stop, to exclude a schedule in which the stop is right.
*Not chosen: keep A whenever a publication is in flight at the decision.* A deploy's own VM events ask for a render, so nearly every deploy would keep its previous VM.

## D2. What this change relies on from `add-domain-edit-on-current-row`

*Decided (steer 1).* The rule that a domain edit changes the row as it is, with the actor, is `DE` D1 and is not restated here. `DE` is built, reviewed and deployed before this change.

This change relies on three things of it (second text, 2026-12-31: the step numbers and the list are those of `DE`'s second text; fourth text, 2026-12-31: they are the same in its fifth, `DE` D1 steps 5 and 6):

1. A domain edit writes no VM id but the one the current row names (`DE` D1, step 5). C6 of D1 uses it.
2. A domain edit raises the count of the VM its row names, after the file is in place (`DE` D1, step 6). C4 of D1 uses it.
3. `deploy/registry.ex` keeps the conditions of `DE` D3, each under a test of its own. (Third text, 2026-12-31.) This change does not edit that file, `api/domains.ex` or the router.

Without `DE` deployed, D1's claim has one more exception: the stale write of a domain edit. D3 to D7 hold either way.

**And from `add-registry-complete-load`** (third text, 2026-12-31; steer 15). The rule that an incomplete load inhibits routed stops is `RL` D1 and is not restated here. `RL` is built, reviewed and deployed before this change. This change relies on three things of it:

1. A registry records at its start whether every stored record was loaded, and while it was not, `generation/1` answers `{:error, :incomplete_load}` for every VM id until a start that loads completely; no write and no read ends it (`RL` D1). C6 of D1 uses it: a count that can be read was computed on a table that had every stored record.
2. A restart of the registry alone gives a new epoch, zero counts and a load judged anew (`RL` D1). Step 6 of D3 and limit 7 of D9 use it.
3. The start logs `Deploy.Registry: load incomplete (<n> skipped); …` and, per file, the warning `Deploy.Registry skipping` of today (`RL` D1, D6). Tasks R0 and R2 read them.

Without `RL` deployed, C6 has the hole round 1 found, and step 6 never sees that answer: the word `registry` is then never given. D3 to D7 hold either way. This change adds one thing to `RL`'s rule and takes nothing from it: the word and the sentence a deployer reads for a VM kept for that reason, where `RL` alone leaves the sentence of `main` (`RL` D7).

## D3. The order of the decision

The deploy's steps before the decision are those of `main` and stay in the deploy's process: the publication's result, the new VM's address, the name served alone at B in the publication's check, nothing distinct displaced, and `named` (`runtime.ex:559–607`). One line is added: immediately before it asks for the publication (`runtime.ex:560`), the deploy notes the base-file activity (D6).

**Where the inputs come from** (second text, 2026-12-31; round 1 point 8). On both guest paths (`runtime.ex:252–290`, `417–454`) the previous VM is the one in the displacement that the successful write returned, the domain is the one that write stored, and the port is the one of the row as written (`runtime.ex:498–513`, `531–543`). None of the three is taken from the row the deploy read before its write. The body the conditions judge is the one the publication's confirmation returned; it is not read again (`RP`'s requirement, "on the same input").

The decision runs in one process, **the stop worker**, started for this one decision, which does nothing else. Its home is a new module, `Mjolnir.Deploy.Stop`. In this order:

1. Take A's lock (`Mjolnir.Deploy.VmLock.transact/2`, unchanged). The worker holds it until its function returns. Nothing of A is read before the lock is held (fourth text, 2026-12-31).
2. Resolve A's registered process once, by the exact id and then by the canonical one (`vm.ex:2781–2790`). Read the state from that process. Then, in this order: that process is still the registered one; the state is `running`; its address normalises. *(as `vm.ex:506–516`, `runtime.ex:614–616`)* When the first of these fails, nothing further is read.
3. In the body of the publication's check: the name served alone at B, and no route that points to A's address. *(as `runtime.ex:616–617`, `748–753`)*
4. Read the clock: *t_e*. Ask the veto. *(as `runtime.ex:632–680`: only for a `socket` or `unchanged` confirmation, not under `off`; evidence that is not of that shape keeps, `:634–636`, `677–680`)*
5. The base-file activity equals the note, and the note shows none in flight (D6).
6. A's registry count and epoch equal those of the displacement. A read that fails, for an incomplete load or for any other reason, keeps. *(as `runtime.ex:732–746`; read last among the evidence)* The read is bounded from the worker's side (D5; fourth text, 2026-12-31).
7. A's registered process is still the one of step 2. *(as `vm.ex:518`)*
8. Read the clock: *t_c*. It must be before the decide limit, and less than the evidence window after *t_e* (D5).
9. Announce to the guard, with the expiry *t_c* plus the accept window (D5). Then send the stop request to the process of step 2 (D4). The id is not looked up again for the send (fourth text, 2026-12-31; round 2 point 5).
10. Wait for the VM's answer and for its end (D4), and report.

A failed condition ends the worker with `kept` and the word of D7; no stop was sent by this decision. The first condition that fails gives the word, and nothing after it is read (fourth text, 2026-12-31; steer 20; the order is table T4 of D7). Where the code of each step lives, and what the deploy hands the worker, is D8, "What Q2 hands the worker". Steps 2, 3, 4, 6 and 7 are the conditions of `main` in the order of `main`. Steps 5 and 8 are new and can only keep. Step 9 replaces `GenServer.stop/3`. The worker never retries, and never calls `Mjolnir.VM.stop/1`, whose fallback kills the hypervisor by id (`vm.ex:469–495`).

**What each observation is tied to** (second text, 2026-12-31; steer 10). Identity is what step 7 saw: a loss of the registered process that is visible at that lookup keeps, and one that happens after it is not seen. Base-file overlap is what step 5 saw: an edit that begins after step 5 is not seen, and D6 says why that is enough. Time is what step 8 read. Acceptance is the VM's own check (D4).

**The single place where "send the stop" is decided** is step 9 of the stop worker. While deciding it holds A's lock and nothing else: not the base-file lock, not the reconciler.

The immediate cutover of an app without a routed domain (`runtime.ex:507–513`, `874–895`) is not touched.

## D4. A stop request expires in the VM

*Decided (steer 3, steer 11).*

**The race on `main` (reachable).** `VM.stop_if/2` sends the stop with `GenServer.stop(pid, :normal, timeout)` (`vm.ex:519`). When A's process is busy in a long call, the wait ends after ten seconds with an exit, which is caught and reported as `not_confirmed` (`vm.ex:524–526`); the deploy reports A as kept (`runtime.ex:622–625`). The termination request is still in A's mailbox, and the timeout drops the monitor without withdrawing the request. A stops when its process is free again, at any later time.

**The rule.** The worker sends a call `{:stop_by, expiry}`, where `expiry` is a reading of the node's monotonic clock in milliseconds. `Mjolnir.VM` handles it as an ordinary call, in mailbox order:

- its own reading of that clock is **at most** `expiry`, and its state is `running`: it answers `:accepted` with `GenServer.reply/2`, once, and then returns the stop tuple that carries no reply, with reason `:normal` (second text, 2026-12-31; round 1 point 4). So the answer leaves before `terminate/2` begins. The stop then runs the `terminate/2` every normal stop of a running VM takes (`vm.ex:2566–2586`).
- otherwise it answers `{:refused, :expired}` or `{:refused, :not_running}` and goes on.

A reading equal to the expiry accepts; one millisecond later refuses. A request taken from the mailbox after its expiry does nothing. Only a running VM that takes the request from its mailbox can accept it: a booting VM refuses, and a process that is detaching or already terminating answers no further call, so no answer is promised in every state.

**What the worker sees** (second text, 2026-12-31). It monitors A's process before it sends, sends once, and waits for the answer until one second after the expiry.

| Seen | Result |
|---|---|
| `:accepted`, then the monitor's `DOWN` with reason `:normal` within `:vm_stop_timeout_ms` | `stopped` |
| `:accepted`, then a `DOWN` with another reason | `unknown`, `abnormal` |
| `:accepted`, and no `DOWN` in that time | `unknown`, `ending` |
| `{:refused, _}` | `kept`, `expired` or `not_running` |
| the `DOWN` and no answer (the process ended some other way) | `unknown`, `gone` |
| nothing by expiry + 1 s | `unknown`, `no_answer` |

`stopped` therefore needs both: the VM's acceptance of this request, and after it the normal end of the process that accepted. The VM compares the clock before the state, so a request that is late for a VM that is not running is `expired` (fourth text, 2026-12-31; steer 20). The six rows are rows 15 to 21 of table T4 in D7, which gives their order.

`VM.stop_if/2` has no other caller in `lib` (Fact 4) and leaves with its last caller, and its helper `same_process?/2` with it. The lookup `registered/1` stays, used throughout `vm.ex`; the worker reaches it through one public function that returns the registered process of an id (second text, 2026-12-31). `Mjolnir.VM.stop/1` and `mj kill` are not changed.

*Not chosen: keep `GenServer.stop/3` and name the result `unknown`.* The race is then reported and not closed.
*Not chosen: a stop the worker can withdraw.* A withdrawal is a second message that can sit behind the first.
*Not chosen: answer through the four-element stop tuple.* OTP sends that answer after `terminate/2` has returned, so a slow end would read as no answer.

## D5. One deadline, kept by a guard

*(Second text, 2026-12-31; steer 10, steer 11. This section replaces the first text's "one deadline", in which the deploy itself was the watchdog.)*

On `main` nothing bounds the decision: `:global.trans/3` retries without limit (`deploy/vm_lock.ex:10–13`), and the individual limits of the reads do not bound the whole (Fact 5).

**The numbers**, each an application setting so that tests can shorten them:

| Name | Default | Meaning |
|---|---|---|
| `:stop_decide_ms` | 15 000 | the **decide limit** is *t0* + 15 s; step 8 needs *t_c* before it |
| `:stop_evidence_ms` | 3 000 | the **evidence window**: step 8 needs *t_c* − *t_e* less than it |
| `:stop_accept_ms` | 2 000 | the **accept window**: the expiry is *t_c* + 2 s |
| `:vm_stop_timeout_ms` | 10 000 | the wait for A's end after `:accepted` (existing) |
| `:stop_cleanup_ms` | 1 000 | the **cleanup bound**: the wait for a killed worker's `DOWN` |

**One model of time.** One clock, the node's monotonic clock in milliseconds. Three readings, each at a named step: *t0* by the deploy before it starts the guard; *t_e* at step 4; *t_c* at step 8. The two tests of step 8 are made on *t_c* and nowhere else. The expiry is *t_c* plus the accept window. The VM accepts by its own reading, inclusive at the expiry (D4).

**What is bounded, and what is not.** The VM's acceptance check of a request of this decision is made no later than its expiry, and the expiry is less than 17 s after *t0* and less than 5 s after *t_e*, with the defaults. Those are bounds on that check. They are not bounds on when the request physically leaves the worker, which may be after the decide limit when the worker stalls between step 8 and the send; nor on how long the VM takes to end; nor on the age of the publication's confirmation, which is older than *t_e* by the time the lock and the first reads took.

*On the inference path* no veto is asked, so *t_e* is the time of no observation of the gateway. There the evidence window bounds only the age of the worker's own later reads, steps 5 to 7, and says nothing about the gateway (D9, limit 3).

**What the deploy keeps itself** (fourth text, 2026-12-31; steer 19; round 2 point 2). Before it starts the guard, the deploy reads *t0*, makes the decision's reference (D7), and computes two absolute times from the settings:

- **the acceptance bound**, *t0* + decide + accept, 17 s with the defaults. Every expiry of this decision lies before it, because *t_c* is before the decide limit. After it no request of this decision can be accepted, whatever became of the guard and the worker.
- **the end**, decide limit + accept window + 1 s + `:vm_stop_timeout_ms` + 1 s, which is *t0* + 29 s with the defaults.

It hands both to the guard and keeps both.

**The guard** (fourth text, 2026-12-31; steer 18; round 2 point 1: built as the reviewer states it). The deploy does not watch the worker itself. It starts one process, the guard, without a link, and monitors it. The guard, in this order:

1. traps exits;
2. monitors the deploy;
3. arms one timer for the end, the absolute time it was given. A guard that gets to run late arms it for that same time. One that reaches this step at or after the end starts no worker and classifies at once (D7);
4. starts the worker, linked and monitored in the one act of starting it. The worker does not trap exits.

Then:

- The worker tells the guard twice at most: the announcement of step 9, which carries the expiry, and one terminal report. Both carry the reference.
- **`EXIT` and `DOWN`.** The link gives the guard an `EXIT` message when the worker ends. The guard takes it and does nothing with it. The one record of the worker's end is the `DOWN` of its one monitor, taken in one place. The guard classifies once, by D7.
- **The kill.** At the end, and when the deploy's `DOWN` arrives, the guard kills the worker if it still lives, unconditionally. Before a kill at the end, and only then, it writes down "killed at the end" (D7 tells `deadline` from `died` by it). After a kill it waits for the `DOWN` no longer than the cleanup bound. A kill waits for nothing: not for a journal line, not for a message to the deploy.
- **When the guard may end.** Only after it has the worker's `DOWN`, or after it issued a kill and the cleanup bound has passed. It never returns while the worker lives and no kill is issued: a normal end of a guard that traps exits would leave its worker running. It stays after it has passed a result on, and when the deploy is gone.
- **When the guard dies.** The worker is linked and does not trap exits, so it dies with the guard. A request already in A's mailbox does not die with them; that is what the acceptance bound is for.
- The guard passes a result to the deploy when it has classified, with the one delay D7 names. The worker reports before its lock function returns, so the deploy does not wait for the release.

So 29 s is the time at which the kill is **scheduled**. The kill itself, the worker's death and the release of its lock follow as the scheduler and OTP's lock server get to them: OTP removes the locks of a dead holder when its own monitor fires, which is after the death and not at the moment the guard sees the `DOWN`. A lock held by a killed worker is therefore free *eventually*, and no time is promised for it.

**What is cut short and what is not.** Every call the worker makes before step 8 keeps its timeout of today, cut to what is left before the decide limit. When nothing is left, the call is not made and the worker reports `deadline`. (Fourth text, 2026-12-31; round 2, note under "Commit order".) Two of those calls have a limit their caller cannot set: the count read, because `Registry.generation/1` calls with the default timeout (`deploy/registry.ex:123–125`) and `deploy/registry.ex` is not edited here; and the veto, whose question has one second inside a held function (`runtime.ex:706–707`). The worker makes each of the two in a process started for that one call, monitored and not linked, and waits for its answer or its `DOWN` no longer than the smaller of today's limit and what is left before the decide limit. Without an answer in that time it kills that process and keeps, with the word of the step, `veto` or `count`. Such a process that outlives a killed worker only finishes a read. The waits after the send, for the answer and for the end (D4), are not cut. Taking the lock cannot be cut by the worker, because `vm_lock.ex` is not edited: a worker that waits for the lock waits until the guard's end. A late lock is harmless: step 8 fails.

**Why late work cannot be accepted.** Step 8 makes one clock reading serve twice: it allows the decision only before the decide limit, and the expiry is computed from that same reading. A worker that stalls anywhere before step 8 fails step 8. A worker that stalls between step 8 and the send delivers a request that the VM accepts only until the expiry. A killed worker sends nothing after its death.

**The deploy's own wait** (fourth text, 2026-12-31; steer 19) is for the guard's result, until the outer cutoff: the end plus the cleanup bound plus one second. When the guard's `DOWN` arrives first and no result has, the deploy waits on until the acceptance bound and then reports; a result of the guard that was already in its mailbox counts. When the outer cutoff passes, it reports. Both cases are row c of table T1 in D7.

The deploy's wait for its publication (up to 45 s, `route_reconciler.ex:76`) is before all this and unchanged.

## D6. A base-file edit in flight keeps the VM

*Decided (steer 2).*

**The race on `main` (reachable).** A certificate install runs in the process of the API request or of the nightly renewal. Under the base-file lock it reads the whole `gateway.toml` (`gateway/certs.ex:120`, `366`), does its work, and writes its edited copy back (`certs.ex:389`, `428–441`); the reload follows outside the lock (`certs.ex:127`, `720–722`). Neither the route worker nor the stop looks at that lock (`gateway/base_file.ex:11–14`).

1. Someone outside the controller saves a `[[route]]` from name J to A's address in the base file, without a reload.
2. An install reads the base file, with J in it.
3. The same someone removes J from the base file.
4. A deploy displaces A. Its publication's check reads the disk: no J. It is confirmed. The veto finds the live table clean. A is stopped.
5. The install writes its copy, with J, and reloads. J is routed to a stopped VM.

Steps 1 and 3 need a person who edits the base file twice within the seconds of one install. The writer of step 5 is the controller, which is why this is not under the campaign's exclusion of files saved by others.

**The rule.** `BaseFile.transact/1` counts. Two counters, `began` and `finished`, live in one `:atomics` reference. Once `transact/1` holds the lock it sets `finished` to `began` (a holder that was killed left them apart, and under the lock nobody else is in flight), adds one to `began`, runs the function, and on every way out sets `finished` to `began`. `BaseFile.activity/0` returns `{reference, began, finished}`, or `:unknown` when no reference exists.

**The instant of a sample** (fourth text, 2026-12-31; round 2, should-change 1). The two counters are two reads. `activity/0` reads `began`, then `finished`, then `began` again, and returns `:unknown` when the two readings of `began` differ. `began` only grows, so a sample that is returned is exact for one instant, that of its read of `finished`. "The note" and "step 5" below mean those instants. An edit that finished just before the note's instant is one that finished before the note, and the fourth case below covers it.

**One reference per node's life** (second text, 2026-12-31; round 1 notes). `Mjolnir.Application` creates the reference before it starts any child, and only when none exists. A start of the application inside a node that already has one keeps it: a process that came in by `rpc` and is inside `transact/1` outlives the application's stop, and a new reference under it would lose its edit. A new node has no such process and gets a new reference.

**The two samples.** The note is the activity read by the deploy immediately before it asks for its publication, which is after its registry write (D3). Step 5 reads the activity again. It passes only when the note is a reference with two equal numbers and the second read is the same reference with the same two numbers. `:unknown`, another reference, or any difference keeps, with the word `base`, and no stop is sent. A busy pair that did not change does not pass, and neither does another reference with equal numbers (fourth text, 2026-12-31; mutant M9 of D8). This holds on every confirmation path, inference included, and under every value of the serving setting.

**Why this is enough.** The publication's check reads the disk after the note. Take any base-file edit of the controller:

- it began before the note and had not finished: the note's numbers differ. Kept.
- it began after the note and before step 5, whether or not it has finished by step 5: `began` has moved, so the pairs differ. Kept. (Second text, 2026-12-31: an edit that begins and ends between the two samples leaves both samples idle, and is caught by the pair, not by idleness.)
- it finished before the note: its write is on disk before the check, so J is in the check's body and step 3 keeps, or J is already live and the veto keeps.
- it begins after step 5: it reads the disk after the check. What it writes back has J only if somebody saved J after the check, which is the campaign's standing exclusion (D9, limit 4).

The accepted cost (steer 2) is a kept VM whenever a deploy's cutover overlaps any pass through `transact/1`: an install, a renewal, a removal, an unpinning, the removal of an automatic owner, and also a pass that changes nothing or fails (`certs.ex:120`, `190`, `227`, `264`, `379–389`). It is named in the journal and to the deployer by the word `base` (D7).

`gateway/certs.ex` is not edited. When node `mjolnir-08hs.8` removes the `[[cert]]` editor, the counter stays correct for the edits that remain.

*Not chosen: the decision takes the base-file lock and checks the disk under it.* It needs a `config check` inside the decision on both paths, a second lock with an order, and a bound on a lock that an install may hold through a validation.
*Not chosen: leave it to node `mjolnir-08hs.8`.* That node waits on the owner and has no date.

## D7. What the deploy reports is what it observed

*Decided (steer 6, steer 11, steer 12, steer 20, steer 22). (Second text, 2026-12-31: the scope, two words for S1 and both other sentences. Fourth text, 2026-12-31: "How one decision is classified", the words and the owner of the journal line are rewritten as one total table; round 2 points 3 and 6.)*

**Scope: a distinct displacement only.** The three results below, their fields, words, sentences and journal lines exist only for a routed deploy that displaced a distinct VM. Everything else is as on `main`:

- a first deploy, or a redeploy onto the same canonical id, whose publication or whose check of the new VM fails: `route: "pending"` with `route_detail: "the route is not confirmed"` and no `previous_vm` field (`runtime.ex:782–795`, `865–870`);
- the same, successful: no `route` field and no journal line.

**The results.**

| Result | Meaning | Word | Deploy's result | Decision line |
|---|---|---|---|---|
| **stopped** | the VM accepted this request, and its process was then seen to end normally (D4) | none | no `route` field, as today | info `Deploy.Runtime: <app> previous VM <id> stopped ref=<reference>` |
| **kept** | no stop was sent by this decision, or the VM refused it | one | `route: "pending"`, `route_detail` with the sentence, `previous_vm: "kept"`, `previous_vm_id`, `previous_vm_reason` | warning `Deploy.Runtime: <app> previous VM <id> kept (<word>) ref=<reference>` |
| **unknown** | a request was or may have been sent, and neither a refusal nor an accepted, normal end was seen | one | the same with `previous_vm: "unknown"` | warning `Deploy.Runtime: <app> previous VM <id> unknown (<word>) ref=<reference>` |

`kept` says what this decision did, not that A runs: with `process` or `state`, A may already have been absent or not running (fourth text, 2026-12-31). `route: "pending"` keeps its place and means that the cutover is not complete; the sentence says what is. `route_detail` reaches the deployer as a progress line, as today (`deploy/orchestrator.ex:669–671`). The three `previous_vm` fields are carried into the orchestrator's result and so into the last line of the deploy API's answer (`deploy/orchestrator.ex:77–82`, `156–168`, `624–628`; `api/router.ex:2973–2994`), beside `route` and `route_detail`. The existing lines `Deploy.Runtime: veto kept the previous VM (<word>)` stay, because the runbook counts them.

**The reference.** The deploy makes one fresh reference per decision, printable, before it starts the guard. Every message of the decision carries it, and so does every decision line. A message with another reference, or one that arrives after the decision is classified, is discarded.

**How one decision gets its result** (fourth text, 2026-12-31; steer 20). Exactly one row of table T1 applies. The rows are read from the top, and the first whose condition holds gives the result; T2 and T3 say the same of the two rows that need it. No row can apply together with an earlier one, and the last row has no condition.

*T1: who classifies.*

| | Condition | Result and word | Sentence | Who writes the decision line |
|---|---|---|---|---|
| a | a condition the deploy tests before a worker exists fails (T2) | kept, the word of T2 | S1a, S1b or S2 by the word | the deploy |
| b | the deploy has a result from the guard | the guard's (T3) | by the word | the guard |
| c | the guard's `DOWN` reached the deploy, or the deploy's own wait ended (D5), and no result from the guard had arrived | unknown, `unproven` | S3 | the deploy, as the fallback |

In row c the deploy reports only when the acceptance bound of D5 has passed. What the guard or the worker saw and did not deliver does not count.

*T2: before a worker exists.* The conditions in the order in which the deploy tests them (`runtime.ex:559–607`); the first that fails gives the word.

| Order | What failed | Word | Sentence |
|---|---|---|---|
| 1 | the publication was not confirmed | `route` | S1a |
| 2 | the name is among those the publication left out | `omitted` | S1b, with the conflicting file as today |
| 3 | the new VM's address is unknown | `target` | S1b |
| 4 | the name is not served alone at B in the publication's check | `served` | S1b, with the conflicting file as today |
| 5 | another row or an extra named A at the displacement | `named` | S2 |

*T3: the guard's result.* The guard classifies once, at the first of three moments: it takes a valid terminal report; it takes the worker's `DOWN`; the cleanup bound passes after a kill it issued. At the second and third moment it first takes whatever report and announcement already wait in its mailbox. The `DOWN` of a process arrives after every message that process sent to the same receiver, so at a `DOWN` the guard knows whether a report or an announcement was made. These are the reviewer's four classes (round 2, notes).

| Class | Valid report | Announcement | The worker's end | Result and word | Sentence |
|---|---|---|---|---|---|
| 1 | yes | either | any, seen or not | the report's (T4) | by the word |
| 2 | no | no | `DOWN` seen | kept; `deadline` when the guard had recorded its kill at the end before this `DOWN`, otherwise `died` | S2 |
| 3 | no | yes | `DOWN` seen | unknown; the same two words by the same record | S3 |
| 4 | no | either | no `DOWN` within the cleanup bound after a kill | unknown, `unproven` | S3 |

- **Valid** means: the message carries the decision's reference, comes from the worker this guard started, and holds a pair of T4, or `stopped` without a word. Anything else is no report, and the decision is classified by classes 2 to 4. No word outside the list is ever logged (fourth text, 2026-12-31: the word `internal` of the second text is gone from decision lines; the veto's own line keeps its).
- **`deadline` and `died`.** The guard writes down "killed at the end" before it sends that kill, and at no other time. A `DOWN` that follows this record is `deadline`. Every other observed end of the worker is `died`: an exit of its own, a kill by anything else, and the guard's kill after the loss of the deploy.
- **A valid report wins** over everything that comes with it or after it: a `DOWN`, the end, a stalled release of the lock, the loss of the deploy.
- **In class 4** a proof that arrives within the cleanup bound moves the decision to class 2 or 3; one that arrives later is discarded.
- **A guard that starts no worker** because the end has already passed (D5) classifies as class 2 with `deadline`.

*T4: the worker's report.* One pair per decision: the first failure in the order of D3 gives it, and nothing after that failure is read. In the VM the clock is compared before the state, so a late request to a VM that is not running is `expired`.

| Order | Step of D3 | What was observed | Result, word | Sentence |
|---|---|---|---|---|
| 1 | 2 | no registered process, or the VM registry is restarting | kept, `process` | S2 |
| 2 | 2 | the state read failed or timed out | kept, `state` | S2 |
| 3 | 2 | the process is no longer the registered one | kept, `process` | S2 |
| 4 | 2 | the state is not `running`, or its address does not normalise | kept, `state` | S2 |
| 5 | 3 | the check's rows carry no endpoint (`Hosts.untyped?/1`, `gateway/hosts.ex:129–132`) | kept, `untyped` | S2 |
| 6 | 3 | a route in the check may point to A's address | kept, `points` | S2 |
| 7 | 3 | the body check fails for neither reason | kept, `served` | S1b |
| 8 | 4 | the veto does not pass; its own word is in the veto's line | kept, `veto` | S2 |
| 9 | 5 | the base-file samples (D6) | kept, `base` | S2 |
| 10 | 6 | the registry answered `{:error, :incomplete_load}` (`RL` D1) | kept, `registry` | S2 |
| 11 | 6 | the count or the epoch differs, or the read failed or timed out | kept, `count` | S2 |
| 12 | 7 | A's registered process is missing or another | kept, `process` | S2 |
| 13 | 2 to 8 | no time is left before the decide limit when a call is to be made, or *t_c* is not before it | kept, `deadline` | S2 |
| 14 | 8 | *t_c* − *t_e* is not less than the evidence window | kept, `stale` | S2 |
| 15 | 10 | the VM refused, its clock past the expiry | kept, `expired` | S2 |
| 16 | 10 | the VM refused, not `running` | kept, `not_running` | S2 |
| 17 | 10 | `:accepted`, then `DOWN` with `:normal` within `:vm_stop_timeout_ms` | stopped | none |
| 18 | 10 | `:accepted`, then `DOWN` with another reason | unknown, `abnormal` | S3 |
| 19 | 10 | `:accepted`, and no `DOWN` in that time | unknown, `ending` | S3 |
| 20 | 10 | `DOWN` and no answer | unknown, `gone` | S3 |
| 21 | 10 | neither by expiry + 1 s | unknown, `no_answer` | S3 |

Rows 5 to 7 name one failure, of the one check of step 3: the check decides, and the word is chosen after it failed and cannot make it pass. Row 13 stands where the worker meets it: before each call of steps 2, 4 and 6, and at step 8 before row 14. Rows 15 to 21 are the six rows of D4's table, by answer and end: a refusal stands whatever follows it; an answer of a process precedes its `DOWN`, so "no answer" at a `DOWN` is known. A `DOWN` after row 21's wait changes nothing. The word `registry` therefore needs a decision that reached step 6 in an incomplete epoch; an earlier row wins (round 2, should-change 2).

The pair `died` and `deadline` appears twice, in classes 2 and 3 of T3, with different results; rows 13 and class 2 both say `kept`, `deadline`, for the same fact seen by the worker or by the guard.

**When an `unknown` is told** (fourth text, 2026-12-31; steer 19; this narrows "the deploy waits through the latest possible acceptance" of the second text, steer 16). The deployer is told `unknown` only when no acceptance of this request can follow:

- `abnormal`, `gone`: A's process is dead. Told at once.
- `ending`: the request was accepted already. Told at once.
- `no_answer`: the worker's wait ended after the expiry.
- class 3: the guard tells the deploy not before one second after the expiry the announcement carried.
- class 4, and row c of T1: after the end, or after the acceptance bound, both of which lie after every possible expiry (D5).

So the sentence S3 does not have to say that the request may still take effect later. A `kept` and a `stopped` are told as soon as the guard has them.
*Not chosen: return at once and say until when the request may still be accepted.* The sentence would be true for two seconds and read for much longer.

On an uncertain dispatch the deploy does not send again and does not kill by id (steer 11).

**Who writes the decision line** (fourth text, 2026-12-31; steer 22; round 2 point 6). One owner per row of T1.

- For a decision that has a guard, the guard writes the line, once, at classification and before it passes the result to the deploy, whether or not the deploy still lives. The deploy writes no decision line for a result it got from the guard.
- The deploy writes the line for row a, where no guard exists, and for row c.
- The guard does not wait for the journal. It hands the line to a process started for that one line and goes on, so no kill, no timer and no forwarding waits behind a write. "Before" above means handed over before.
- **Not claimed:** exactly one line per decision across the death of the guard or of the logger. In row c a guard that still lives, or that died after it handed its line over, may add a second line; a line handed over to a logger that is lost may be missing. Lines of one decision carry one reference, and whoever counts decisions counts references (task R4). A decision whose line is missing is found by what R5 looks at.

**The words.** A closed list: those of T2 and T4, and `died`, `deadline` and `unproven` of T1 and T3.

- **S1a**, unchanged from today (`runtime.ex:798–809`): "the route is not confirmed; previous VM `<id>` may still be running. Check that no route or app still uses it before mj kill `<id>`. Until then both versions can run, including scheduled jobs against a shared database."
- **S1b** (second text, 2026-12-31): "the publication is confirmed, but `<domain>` is not verified at the new VM; previous VM `<id>` may still be running. Check that no route or app still uses it before mj kill `<id>`. Until then both versions can run, including scheduled jobs against a shared database."
- **S2** (second text, 2026-12-31: it said "was kept and is still running", which is false for a VM whose process is missing): "the route is confirmed; previous VM `<id>` was not stopped (`<word>`) and may still be running. Check that no route or app still uses it before mj kill `<id>`. Until then both versions can run, including scheduled jobs against a shared database."
- **S3** (second text, 2026-12-31: it said a stop was sent): "the route is confirmed; a stop may have been sent to previous VM `<id>`, and it was not seen to end cleanly (`<word>`). It may have ended, may be ending or may still be running: see mj info `<id>`. Check that no route or app still uses it before mj kill `<id>`."

This corrects finding F1 of the `RP` rehearsal (`../remove-elixir-gateway-parser/rehearsal.md`): a VM kept after a confirmed route is no longer reported as "the route is not confirmed".

*Not chosen: also `route: "confirmed"` for a VM kept after a confirmed route.* It changes the meaning of an absent `route` field and on the order of a hundred assertions (steer 6).
*Not chosen: journal words only.* The deployer would still read "the route is not confirmed" for a confirmed route.

## D8. The comparison with `87eec25f` stays, by permitted hunks

*Decided (steer 17, which supersedes steer 5 for `vm.ex` and `deploy/runtime.ex`). (Fourth text, 2026-12-31: this section is rewritten. The second and third text lifted the comparison of both files, and every guard in them then owed a test and a mutant; round 2 point 5 found more unlisted guards.)*

When this change is built, `DE` and `RL` have landed, and `test/mjolnir/gateway/veto_test.exs` compares with commit `87eec25f`: `vm.ex` and `deploy/vm_lock.ex` byte for byte (`veto_test.exs:21–30` on `main`, less what `DE` and `RL` changed there), and `deploy/runtime.ex` outside permitted hunks (`:31–66`).

- `deploy/vm_lock.ex` is not edited. Its byte comparison stays.
- `vm.ex` leaves the byte list and is compared as `87eec25f` with the hunks W1 to W3 below, each at one place, the whole file compared, as the router is (`veto_test.exs:68–72`, `100–106`).
- `deploy/runtime.ex` keeps its comparison, which gains the hunks Q1 to Q5 below, each at one place.
- `deploy/stop.ex` is new. Nothing of it is compared, and everything in it binds.
- `deploy/registry.ex`, `api/domains.ex` and the router are not edited by this change (steer 16).

**The rule.** A condition whose lines are inside a hunk, or in the new file, has a test, and the builder's report shows for it each mutant named below, caught. A condition whose lines are outside every hunk is held by the comparison: it owes no test and no mutant here, and its existing tests stay and must pass. A mutant is one named edit of that commit's code, made in the working tree and never committed; the report gives the mutant, the test and the line of its failure. A test binds by the mutants it must catch, not by its way of observing.

**If a held line must change.** A builder who finds that a line outside the hunks has to change stops and reports it. The hunk and what it then owes are added by a new text of this section, not by the build.

### The hunks of `vm.ex`

| | Hunk | Commit of D10 |
|---|---|---|
| W2 | added: one public function that returns the registered process of an id, by calling `registered/1` | 2 |
| W3 | added: the clause of `handle_call/3` for `{:stop_by, expiry}`, and the pure comparison of a clock reading with an expiry that it calls (D4, D11) | 2 |
| W1 | removed: `stop_if/2` with its doc and spec, and `same_process?/2` (`vm.ex:498–539`) | 4 |

Held: `registered/1` (`vm.ex:2781–2790`), `terminate/2` (`:2566–2586`), `stop/1` and its kill by id (`:469–495`), and every other line. In commits 2 and 3 `stop_if/2` is still there and still compared, so it owes nothing in those commits.

### The hunks of `deploy/runtime.ex`

All in commit 4.

| | Hunk |
|---|---|
| Q1 | `finish_routed/6` (`:559–580`): one line added before `case publish_route(ops) do`, which takes the note of D6 and carries it in `ops`; and its three calls of `keep_previous` gain their word (`omitted`, `omitted`, `route`). The three patterns, both lines `if domain in omitted do` and both calls of `maybe_stop/8` are the lines of today. |
| Q2 | `maybe_stop/8` (`:586–628`): the calls of `keep_previous` in its first, second and fourth branch gain their word (`target`, `served`, `named`); the body of its last branch (`:609–626`) is replaced by the lines that build the worker's input, start the guard, wait (D5) and turn the result into the deploy's (D7). The five branch heads and the body of the third branch are the lines of today. |
| Q3 | removed: `generation_holds?/3` (`:732–746`) and `stop_bound/3` (`:773–777`). |
| Q4 | `keep_previous/5` and `unconfirmed_line/2` (`:782–809`) are rewritten: the word, the fields and the sentences of D7, and the deploy's decision line for row a of T1. |
| Q5 | `route_fields/2` (`:861–872`) gains the clauses for the results of D7. |

**What Q2 hands the worker.** The checks of steps 2 to 4 that live in `runtime.ex` stay there, unchanged, and the worker reaches each through one function that the last branch builds: for A's address, `state_ip/1`; for step 3, `serves_new_only?/5` over this confirmation's body, the stored domain, B's address and the port, taking A's address; for step 4, `serving_veto?/6` with this `ops` and this evidence and the same four values, taking A's address. For step 6 the branch hands over the read function (`ops.generation`, by default `Registry.generation/1`) and the count and epoch of the displacement, and the worker compares. The note travels with them.

### The division

*Reported as a fork with this text (steer 17); written as recommended there.* Three conditions the steer names:

| Condition | Do its lines change? | So |
|---|---|---|
| The managed-secrets refusal (`runtime.ex:331–352`, `376–393`) | No. No hunk touches `secrets_gate/2` or its caller. | Held. No test and no mutant owed. |
| The veto's operands | In two places. What the question asks (`Serving.ask` with `served_alone` at B and `points_to` A's address, `:641–646`), when nothing is asked (`:632`, `:637`), malformed evidence (`:677–680`), the words (`:689–700`) and the deadline (`:706–707`): no. The call that gives `serving_veto?/6` its operands (`:618`): yes, it is in the branch Q2 replaces. | The function is held. The call binds: mutants M6 and M7. |
| The confirmation body | In two places. `serves_new_only?/5` and the rows it reads (`:748–753`): no. The call that gives it the body and A's address (`:617`): yes, Q2. | The function is held. The call binds: mutant M5. |

The rest of what `deploy/runtime.ex` guards:

| Condition | Where | Held or binding |
|---|---|---|
| the publication confirmed; a result of another shape is not | `:560–579` (the patterns), `832–858` | held; the word of the keep is Q1 |
| the name not left out | `:562`, `:570` | held; the word is Q1 |
| the new VM's address known | `:587–592`, `757–768` | held; the word is Q2 |
| the name served alone at B, the deploy's own test | `:594–599` | held; the word is Q2 |
| nothing distinct displaced is no keep and no stop | `:603–604`, `811–815` | held |
| `named` | `:606` | held; the word is Q2 |
| A's address normalises | `state_ip/1`, `:770–771`, `779–780` | the function held; its use in the worker binds (step 2) |
| the VM lock, taken before the state is read | `:610` | binding: it moves into the worker (M1, M2) |
| count and epoch; a failed read keeps | `:619`, `732–746` | binding: Q3 removes it, and the worker's step 6 is new |
| the order of the conditions | `:613–619` | binding: the worker |
| an app without a routed domain takes the immediate cutover | `:507–513`, `582–584`, `874–895` | held |
| the previous VM is the one the successful write displaced, on both guest paths; the domain and the port are those of the written row | `:252–290`, `417–454`, `498–513`, `531–543` | held |
| a stateful app refuses a redeploy; admission precedes the start; an unready VM and a failed write tear the new VM down and stop nothing | `:154–179`, `195–209`, `274–295`, `327–357`, `409–465`, `501–518` | held |
| what the deployer reads | `:782–809`, `861–872` | binding: Q4, Q5 (TB7) |

The comment above `serving_veto?/6` names `stop_if` (`:630–631`). It stays as it is, because the function is held; what it says of the function, that it never raises, still holds for the worker's use.

### What binds, and its mutants

**In the VM's clause (W3), commit 2.**

| | Condition | Mutants |
|---|---|---|
| V7 | A request past its expiry is refused and changes nothing; at the expiry it is accepted | the expiry not compared; compared with "less than" |
| V8 | A request to a VM that is not `running` is refused and changes nothing | the state not compared in the clause |
| V9 | The answer `:accepted` is sent before the stop begins | the answer given through the stop tuple |

**In the worker, commit 3, and once more on the worker as commit 4 wires it.** V1 to V6 were the conditions of `stop_if/2` (`vm.ex:506–534`), which W1 removes; they are rewritten in the worker and bind there (steer 17).

| | Condition | Mutants |
|---|---|---|
| V1 | The process is resolved once, and the state is read from that process | the state read by id a second time |
| V2 | A state that is not `running` sends nothing | the `running` match dropped |
| V3 | A process replaced during the state read sends nothing, and no later condition is read | the first comparison of the process dropped; the conditions read after it failed |
| V4 | A process replaced during the conditions sends nothing | step 7 dropped |
| V5 | A failed or timed-out read or request is followed neither by a kill by id nor by a second request | `VM.stop/1` called on a failure; the request sent again after a timeout, and after an uncertain dispatch |
| V6 | A VM registry that is restarting counts as unknown, and the worker reports `process` | the rescue of the registry's error dropped |
| V10 | The process is looked up by the exact id, then by the canonical one | W2 or the worker looking up the exact id only |
| M1 | A's lock is held from before the state read to the worker's return | the lock not taken |
| M2 | the same | the lock taken after the state read |
| M3 | The request goes to the process of step 2 | the request sent to a fresh lookup of the id at step 9 |
| M4 | Steps 2 to 8, each, and their order | each step removed; steps 5 and 6 exchanged; the clock of step 8 read before step 6; the expiry computed at the send |
| M8 | Step 6 (the worker's own comparison) | the count not compared; the epoch not compared; a failed read, a raise, and a read that outlasts its bound each taken as a match; `{:error, :incomplete_load}` taken as a match, and reported as `count` |
| M9 | Step 5: the note idle, and the second sample the same reference with the same numbers (D6) | a busy pair that did not change accepted; another reference with equal numbers accepted; a pass whenever each sample is idle |

**In Q2, commit 4.**

| | Condition | Mutants |
|---|---|---|
| M5 | Step 3 judges the body of this publication's confirmation | another body handed over: a check read again, and an empty table; A's address and B's exchanged |
| M6 | The veto asks about B as the target and about A's address | B's address handed over where A's belongs |
| M7 | The veto gets this publication's evidence | `:inference` handed over for a `socket` confirmation |

M3, M5, M6 and the bypass of the secrets refusal are the reviewer's four of round 2 point 5; the last is held and owes nothing, by the first row of the division. M1, M2 and M9 are the others the steer names.

**The altered files.** As for the router (`veto_test.exs:74–98`), the comparison test of each file also shows texts that must not pass: a hunk at another place; a hunk twice; a changed line inside a hunk's surroundings; a longer file; and one alteration outside every hunk. Outside, for `deploy/runtime.ex`: the operand `points_to: prev_ip` of the veto's question changed (`:642`), and the stop of the new VM after a failed unlock removed (`:351`). For `vm.ex`: `registered/1` without its second lookup.

**The order test** records the reads of a clean stop. The record is made by the functions that read, each wrapped to note its call, or by tracing those calls; it is not made from the names of the gates. It asserts D3, from commit 3 on. (Fourth text, 2026-12-31: the order test of `main`'s order in commit 2 is gone, because `stop_if/2` is held there.)

**A check that is made twice.** The name served alone at B is tested by the deploy before the decision and again at step 3, on the same body. No change of the world fails the second alone. Its test gives the worker its input directly, with a body that fails; the same holds for every pure check of the worker.

The cases of the earlier controller's keeps (`SQ` spec, "Every keep of the earlier controller") stay and must pass unchanged in meaning; where they assert the sentence, they assert S1a, S1b or S2 by the tables of D7.

*Not chosen: lift the comparison of both files (steer 5, superseded for them by steer 17).* Every guard in them then owes a test and a mutant, and each review round found one more that was not listed.
*Not chosen: move the checks of steps 3 and 4 into the worker's module.* Their lines would change, and with them every operand, word and clause of the veto would owe a mutant here. It is the other option of the fork.

## D9. What this change does not close

*Decided (steer 4) for limits 1 and 2.* Each with its owner. The spec delta repeats none of the reasons.

1. **A VM adopted before its deploy committed** (`mjolnir-k9rm`). Deploy X starts A and has not yet written its row; an operator force-adopts A into app Y while Y deploys B; Y displaces and stops A; X's write then names a stopped VM. It is the one registry write that introduces a VM id without that VM's lock (`runtime.ex:501`).
2. **A kept VM is not stopped later** (`mjolnir-migo`). This change adds reasons to keep (`base`, `deadline`, `stale`, `expired`; `registry` is `RL`'s reason, third text, 2026-12-31) and gives every kept VM a word in the journal, which is what a later retry would start from.
3. **Confirmation by inference.** There is no veto on that path, so a reload that somebody else caused and that is in flight at the decision is not seen, and the evidence window there bounds no observation of the gateway (D5). D4, D5 and D6 hold on that path as on the others. Owner: node `mjolnir-08hs.7`, which removes the path.
4. **A file saved by someone outside the controller** after the publication's check, and any reload that loads it; and a registry file changed by something other than the registry. The campaign's standing exclusion (DECISION 11).
5. **The health of B**, connections opened under an earlier table, two VMs with one address, and an app without a routed domain, whose stop is immediate and reads neither the count nor the rule of `RL` D1. As in the `SQ` requirement.
6. **A stop that was accepted and is slow, or fails, to finish.** After `unknown` with `ending` or `abnormal`, A is or was terminating. Nothing here shortens or repairs `terminate/2`.
7. (Second text, 2026-12-31.) **What happens after the step that observed it.** A registered process lost after step 7; a base-file edit that begins after step 5 (D6 says why it is harmless); a restart of the registry after step 6 on a complete load (D1 says why it is harmless). Steer 10.
8. (Second text, 2026-12-31.) **When a killed worker's lock is free.** Eventually (D5).
9. (Second text, 2026-12-31.) **A registry `delete` whose file could not be removed** (D1, C6; `RL` D2). No caller in `lib`.

## D10. Order of commits

One invariant binds, not a list (steer 8): **every commit compiles with no warning that is not in `openspec/changes/remove-elixir-gateway-parser/logs/warnings-4acf8ce9.txt`, and passes the gateway, deploy and API suites on its own. A test, a fixture or a caller is changed in the commit that breaks it.** A missing entry in the inventories below is a should-change of the review.

The base is `main` with `DE` and `RL` landed. (Second text, 2026-12-31: the inventories of commits 2 and 4 are longer. Third text, 2026-12-31: commit 0 of the second text, the load rule, is `RL`'s one commit; the numbers 1 to 4 are kept. Fourth text, 2026-12-31; steer 17: commits 2 to 4 say which hunks of D8 each brings, and the tests of V1 to V6 and V10 start in commit 3, with the worker.)

1. `BaseFile` counts, and `Mjolnir.Application` creates the reference when none exists. No reader yet. *Breaks:* nothing expected.
2. `Mjolnir.VM` answers `{:stop_by, expiry}` and offers the lookup of D4: hunks W2 and W3. `stop_if/2` still exists and is still compared. The tests and mutants of V7 to V9. *Breaks:* the entry `vm.ex` in the byte comparison of `veto_test.exs`, which becomes the comparison by hunks, with its altered files (D8).
3. `Mjolnir.Deploy.Stop`: the worker and the guard of D3 to D5, with their own tests against stand-ins. The tests and mutants of V1 to V6, V10, M1 to M4, M8 and M9; the order test asserts D3. No caller yet.
4. `Deploy.Runtime` notes the activity, starts the guard, and reports by D7: hunks Q1 to Q5. `Deploy.Orchestrator` carries the three fields. `VM.stop_if/2` and `same_process?/2` leave: hunk W1. The mutants M5 to M7; and the mutants of commit 3 once more, on the worker as it is now wired, in the same report. *Breaks, not exhaustive:*
   - the comparison of `runtime.ex`, which gains Q1 to Q5 and its altered files, and the string assertions beside it (`veto_test.exs:31–66` and its helpers from `:299`); the comparison of `vm.ex`, which gains W1;
   - the stand-ins, which must answer the request: `Mjolnir.Test.StandInVm`, `test/support/gateway_cutover.ex`, and the local `Mjolnir.Gateway.CutoverStandIn` (`test/mjolnir/gateway/cutover_test.exs:1–28`);
   - every test that injects `stop_if` (`cutover_test.exs`, `veto_deploy_test.exs`, `path_split_test.exs`, `serving_query_test.exs`, `veto_test.exs`), and any direct test of `stop_if/2`;
   - every assertion of the sentence, or of a bare `:pending`, for a distinct VM kept after a confirmed route (`cutover_test.exs`, `cutover_paths_test.exs`, `veto_deploy_test.exs`, `serving_real_test.exs`, `publication_test.exs`, `no_answer_test.exs`); the assertions of a bare `pending` without a distinct displacement stay as they are (D7);
   - `runtime_test.exs`, `runtime_guest_test.exs`, `runtime_registry_integration_test.exs`; the orchestrator's result type and tests, and the deploy API's test of its last line.

## D11. Tests

A rule that guards a stop has a test that fails when the rule is broken; the task names the wrong implementation. Races are forced with gates, not with sleeps: a gate is a function the test passes through the existing `ops` seam, which blocks until the test releases it. Where a test must outlast a window, it shortens the setting of D5; it does not wait the default.

The worker's seams, all absent in production (second text, 2026-12-31: `:announced` and `:lock` are new):

- `:at`, called with the step's name before steps 4, 5, 6, 7, 8 and 9, and with `:announced` after the announcement and before the send; and called by the guard with `:guard` as its first act and with `:armed` after it has armed the end and before it starts the worker (fourth text, 2026-12-31: the guard's two are new);
- `:now`, the clock of the worker and of a stand-in;
- `:lock`, the function that takes the lock, by default `VmLock.transact/2`, so that a test can make the release stall;
- `:log`, the function that writes a decision line, by default the logger, so that a test can hold a write (fourth text, 2026-12-31).

"After the request is in the VM's mailbox" needs no seam: the stand-in is blocked, and the test waits until the stand-in's message queue holds the request (`Process.info/2`).

The comparison of a clock reading with an expiry is one pure function of two integers, which the VM's clause calls; equality is tested on it and through a stand-in with the `:now` seam.

The tests against the real gateway need the hooked binary (`cargo test --no-run` in `native/mjolnir_gateway`, then `MJOLNIR_REQUIRE_GATEWAY_BINARY=1`; FACT 27 and 28 of the campaign). Which tests those are is in the tasks.

## D12. Rehearsal, rollout and the way back

**Nothing on disk changes shape.** The counters and the request live in memory, and this change writes no row. So the way back is the controller release that was live before.

**The precondition of the rollout** (second text, 2026-12-31; steer 13; this replaces "the restart preflight"). It is the precondition of `DE` D6, "The precondition of the rollout", with every clause of it: what is read, when, what happens when it does not hold or cannot be read, and that it governs a rollback. It is not restated here. (Fourth text, 2026-12-31; round 2, should-change 4.) How the second check is made with `scripts/deploy.sh` is `DE` D6, "How 'immediately before the activation' is done with the tool as it is", and `DE`'s task R1, in `DE`'s current text; this rollout does the same.

**The journal precondition** (second text, 2026-12-31; third text, 2026-12-31: it is `RL`'s now, `RL` D6, and is read again here). Since the last start of the controller the journal has no `Deploy.Registry skipping`, no `could not list` and no `load incomplete` line of the registry. With one, a routed redeploy whose decision reaches step 6 keeps its previous VM with `registry`, and R3 cannot show a stop. What is done about such a file is `RL` D6 and D7. (Fourth text, 2026-12-31; round 2, should-change 2.) Such a line blocks the rollout also when a restart of the registry alone has loaded completely since: the journal then shows a file that was unreadable once, and the rollout does not go on over it before `RL` D7 has been followed.

**Order** (third text, 2026-12-31; steer 15). The chain is: A3 of `RP`; then `RL` and `DE`, in either order or together (`RL` D6, `DE` D6); then this change. Its controller deploy comes after the deploys of both are done and recorded, and never stands in for one of them. It may share a deploy with another accepted and rehearsed change that is not before it in the chain.

**The way back, and what it is compared with** (second text, 2026-12-31; round 1 point 11). The rollout itself changes rows: its test redeploy gives the test app another service VM. So the state after a rollback is compared, app by app, with the state read immediately before the rollback, and the changes recorded since R0 explain the difference from R0. R0 stays the record of the release to go back to and of the first checks. Before the switch no decision is in flight: no deploy runs, and the quiet interval has passed since the last one ended. (Fourth text, 2026-12-31; round 2, should-change 3.) The quiet interval is the end of D5 plus the cleanup bound plus one second, computed from the five settings of D5 as the running controller has them, which are read first; it is thirty seconds with the defaults and longer when they are larger. Deploys are kept out from the start of that interval until the checks after the switch are done, not only up to the switch. The interval lies after the last possible acceptance and after the scheduled kill. It does not prove that a worker is dead, that its lock is free or that a VM has finished ending, so the checks after the switch stay as they are. A restart of the node ends workers and guards with it; a request already accepted goes on in the VM or is cut by the restart. So every VM that the journal names as `unknown` since R1, and every one whose decision the switch may have cut, is looked at after the restart: its process, its guest, its row and what routes to it.

**Deploy command.** `MJOLNIR_CALL_ARTIFACT=/var/lib/mjolnir/call-artifacts/<build_id> MJOLNIR_CALL_ARTIFACT_SHA256=<sha256> MJOLNIR_REQUIRE_CALL_PAGE=1 ./scripts/deploy.sh root@45.76.77.97 --app-only`, with build and digest from `clients/call-crypto/logs/artifacts/`. The gateway is not deployed by this change. The campaign's test VM is killed before it (`mjolnir-08hs.20`).

The lines themselves are in the tasks. The previous VM of the rehearsal is a stand-in process, as in the `RP` rehearsal: the test VM has no KVM. (Fourth text, 2026-12-31; steer 23.) A redeploy there is `Mjolnir.Deploy.Runtime.start/4` called in the running release with stand-in operations (`RP` `rehearsal.md`, "The stand-in"). It returns the `Runtime` result, a map, and produces no line of the deploy API. The rehearsal therefore reads the sentence and the three fields on that map. The orchestrator's result and the API's last line are shown by TB7 with test doubles, not by the rehearsal. A stand-in is a process of the node, so each restart of the controller ends it, and it is registered again before the next line that needs it.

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
| Review 3, note 3: message and lock semantics | D5, the guard; D7, the classification; D3: never `VM.stop/1` |

## Unverified

Read from the code and the reviews, not run. No suite, build or host was used for this text.

Settled by round 1 from the OTP sources, and no longer open: that the lock of a dead holder is released, eventually (D5); that an accepted call and `GenServer.stop/3` reach the same `terminate/2` for a running VM, with a different moment of the answer (D4); that no production path enters `transact/1` again from inside it (D6); that an adoption after an accepted stop fails for that process (D1, C6); the places of V1 to V6 (D8). The reviewer read OTP 26 and 29, not the target OTP 27.

Still open:

- (Fourth text, 2026-12-31.) Which existing test fails on each mutant of D8 was not established; the builder's report does that. That every line outside Q1 to Q5 and W1 to W3 can stay as it is was read from the code, not built: the note carried in `ops`, the three functions handed to the worker, and no warning for an unused private function after Q3. D8 says what the builder does when it is not so.
- (Fourth text, 2026-12-31.) That a process started with a link and a monitor in one act leaves no window between the two, and that a process that does not trap exits ends when its linked guard is killed, are OTP's documented behaviour and were not run.
- Whether production has a registry file that is skipped at every start. (Third text, 2026-12-31.) `RL`'s rollout finds that out first; R0 here reads the journal again.
- That `Process.send_after/4` with an absolute time, or its equivalent, gives the guard one timer for the end was not looked up; D5 needs only that one timer is armed for one time.
- That the last line of the deploy API's answer carries whatever the orchestrator's result holds was read at `api/router.ex:2982–2993` (`Map.put(r, :ok, true)`), not run.
- The inventory of D10 comes from searches for `stop_if`, the stand-ins and the sentence in `test/`, and from the review.
- The quiet interval of D12 before a switch is the end of D5 plus the cleanup bound plus one second; that nothing else of this change outlives a deploy's return but the guard, its worker, a process for one bounded read and a process for one journal line was reasoned, not run (fourth text, 2026-12-31).

## Answers to advise round 1

`reviews/2026-12-31-advise-1.md`. The cited code was read before each answer.

**Race 1.** C1 to C5 stand with the limits the review put on them, which are now in the claims. C6 is rewritten: writes and loads apart, and the two conditions named.

**Must change**

1. *Taken (steer 9). Third text, 2026-12-31: what this answer names moved to `RL` with steer 15, as D1, D3 to D5 and tasks TL1 and TL2 there.* D1, "The rule: an incomplete load inhibits routed stops": how it is known, what it does, what is said, how it ends, what a restart of the registry alone does. Condition R13 in D8, commit 0 in D10, task TB10 with the skipped row and its recovery at the gate before step 7, and its mutants. Read: `deploy/registry.ex:130–144`, `383–411`; `deploy/supervisor.ex:24–29`; `application.ex:121`, `155`; `deploy/runtime.ex:732–746`.
2. *Taken (steer 10).* D5, "One model of time" and "What is bounded, and what is not"; D3, "What each observation is tied to"; D4, inclusive at the expiry. The spec's two SHALLs on the send are replaced by SHALLs on the VM's acceptance; the registry scenario is scoped to a loss visible at the last lookup; TB4 has the equality case and the stall that crosses the decide limit inside the accept window. On inference *t_e* observes nothing of the gateway, and D5 says what the window then bounds.
3. *Taken (steer 11).* D5, "The guard": one absolute end, live through the worker's exit and the deploy's loss, one `DOWN` taken once, a cleanup bound, 29 s as the scheduled kill, the lock free eventually, only the calls before step 8 cut. TB4 has the death of a real lock holder, a stalled release and the loss of the caller. Read: `deploy/vm_lock.ex`; `gateway/serving.ex:77–118`.
4. *Taken (steer 11).* D4: `GenServer.reply/2` once and then the stop tuple without a reply; `stopped` needs the acceptance and then a normal `DOWN`; `abnormal`, `gone`. TB2 runs the VM's real clause inside a GenServer with a gated `terminate/2`, with a kill during it. Read: `vm.ex:506–539`, `2566–2586`.
5. *Taken (steer 11), with the choice decided.* D7, "How one decision is classified": the precedence, the tie-break, the words for death, deadline and abnormal end, discarded late messages, and the wait through the latest possible acceptance, which is decided here and not left as a fork. S2 and S3 are corrected. TB4 has the gates after the announcement and after the request is in the mailbox, and the report against the `DOWN`.
6. *Taken (steer 12).* D7, "Scope"; words `route` and `target` with S1a and S1b; TB7 on both guest paths. Read: `runtime.ex:252–296`, `409–466`, `559–607`, `782–809`, `861–872`; `cutover_test.exs:2345–2389`.
7. *Taken.* The spec's "Rebased at the fold" names both clauses, "three things SHALL differ … and nothing else" and "only the third SHALL differ", in the requirement as it stands in `RP` (line 21) and in `SQ` (line 343), with the original check input and no veto on inference preserved, and the limits of points 1 and 2 added to "Excluded". TB9 says what `off` and inference must now give.
8. *Taken.* D3, "Where the inputs come from"; D8 with V3, V5, V9, V10, the five new rows for `runtime.ex`, the existing tests, V1 to V6 against the final worker, the order test made from the reads, and the check that is made twice. Read: `vm.ex:2781–2790`; `runtime.ex:498–543`, `632–680`, `832–858`; `cutover_test.exs:175`, `:411`, `:861`.
9. *Taken.* D6, "One reference per node's life" and "The two samples"; TB5 has the completed overlap and the edit busy at the note and finished at step 5, on inference too.
10. *Taken (steer 13).* D12 cites `DE` D6 and restates nothing; tasks R0, R1 and R5.
11. *Taken.* D12, "The way back, and what it is compared with"; task R5.

**Should change**

1. *Taken.* D7 and D10 commit 4 name `deploy/orchestrator.ex:77–82`, `156–168`, `624–628` and `api/router.ex:2973–2994`; TB7 asserts the orchestrator's result and the last line.
2. *Taken.* D10 commit 4 has the local `CutoverStandIn` and the direct `stop_if` tests; D4 keeps the lookup without an unused private helper; D8 maps the stateful refusal, admission, readiness, the failed write and the stored domain.
3. *Taken.* TB2, TB3, RH7 and the stand-ins after a restart (D12).
4. *Taken.* Fact 3; task R4; the spec's first requirement.

**Notes.** Inside step 2 the order is registration, `running`, address (D3). The counter's reference is not replaced under a surviving writer (D6). Adoption is `api/adopt.ex` throughout.

## Answers to advise round 2

`reviews/2026-12-31-advise-2.md`; steer 17 to 23 decide each point. The cited code was read again before the answers: `deploy/runtime.ex:325–395`, `495–520`, `555–900`; `vm.ex:498–539`, `2776–2790`; `gateway/hosts.ex:128–160`; `deploy/registry.ex:118–125`; `test/mjolnir/gateway/veto_test.exs:14–110`, `299–340`.

**Must change**

1. *Taken (steer 18).* D5, "The guard": exits trapped first, the deploy monitored and the end armed before the worker exists, the worker linked and monitored in one act and not trapping; `EXIT` taken apart from `DOWN`; one classification; no return while the worker lives without a kill issued; a late start keeps the original end. Tasks TB4, "the guard's start".
2. *Taken (steer 19).* D5, "What the deploy keeps itself" and "The deploy's own wait": the acceptance bound, held by the deploy. D7, "When an `unknown` is told": `gone`, `abnormal` and `ending` at once, every other `unknown` after the last possible acceptance; the outer cutoff and the rule of expiry plus one second stay. TB4 has the guard killed after the request is queued.
3. *Taken (steer 20).* D7, tables T1 to T4: `stopped` without a word is a valid report; the first failure gives the word, `deadline` before `stale` and `expired` before `not_running`; `deadline` by the guard's record and `died` for every other observed end, the kill after the loss of the deploy included. The spec's word requirement exempts `stopped`, and its death and lock scenarios are scoped to no valid report and an observed end. TB4 bounds the release of the expired request.
4. *Taken (steer 21).* The spec's "Rebased at the fold", last bullet: the five scenarios of `SQ` and the one of `RP` by line, and every other inherited scenario that ends in a stop; no question on inference, the original body, and `RP`'s last comparison tied to step 7. Task O3.
5. *Taken as steer 17 decides: the comparison stays and the mutants inside the hunks bind.* D8: hunks W1 to W3 and Q1 to Q5, "The division", and mutants M1 to M9 with V1 to V6 and V10 on the worker. Of the reviewer's four: dispatch by a fresh lookup is M3; the substituted body is M5; the veto's operands are M6 and M7 at the call, and held inside `serving_veto?/6`; the bypass of the secrets refusal is held, its lines unchanged. The lock is M1 and M2, the busy pair and the other reference M9. One fork is reported on the two conditions that have lines on both sides.
6. *Taken (steer 22).* D7, "Who writes the decision line" and "The reference"; D5, "The kill" waits for nothing. TB4 has the loss of the deploy right after the result was passed on; R4 counts references.
7. *Taken (steer 23).* D12, last paragraph; task RH5 reads the `Runtime` result; TB7 keeps the orchestrator and the API's last line.

**Should change**

1. *Taken.* D6, "The instant of a sample". TB6.
2. *Taken.* D12, "The journal precondition", blocks also after a recovery; D7, below T4: `registry` needs step 6, an earlier row wins; D7's results table and D3: "no stop was sent by this decision", which says nothing on whether A runs; the spec's scenario "Each condition alone".
3. *Taken.* D12, "The way back": the settings read, the interval computed from them, deploys kept out through the checks after the switch, and what the interval does not prove. Task R5.
4. *Taken.* The header and D2 name `DE`'s fifth text; D12 names where the second check is described there. `tasks.md`, header.

**Note under "Commit order".** D5, "What is cut short and what is not": the count read and the veto each run in a process of their own, awaited no longer than what is left.

**Fork reported with this text.** D8, "The division": the checks of steps 3 and 4 stay in `deploy/runtime.ex` and are held, and only their calls bind; the other option is in D8's "Not chosen".
