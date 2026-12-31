# Design

Second text of this change after its review, 2026-12-31: advise round 1 (`reviews/2026-12-31-advise-1.md`, send-back, eleven points) and steer 9 to 14. Written against `main` at `57d0f93d`; `lib/`, `test/` and `scripts/` are unchanged since `0bf37fbb`, so the line numbers are those of both. The text the review read is commit `ce2140bc`. Places amended now carry "(second text, 2026-12-31)"; the last section answers the review point by point.

Third text, 2026-12-31: the split of steer 15, and nothing else. The registry's load rule moved to [`add-registry-complete-load`](../archive/2026-12-31-add-registry-complete-load/design.md) (`RL`, node `mjolnir-08hs.31`), which ships first: the rule of D1, condition R13 of D8, commit 0 of D10, tasks B0, TB10 and RH10, and the journal precondition of D12. What stays here is what this change relies on from it (D2) and the word a deploy gives a VM kept for that reason (D7). `lib/`, `test/` and `scripts/` are still those of `0bf37fbb`. Places amended now carry "(third text, 2026-12-31)".

Fourth text, 2026-12-31: advise round 2 (`reviews/2026-12-31-advise-2.md`, send-back, seven points, five of them repeats) and steer 17 to 23. D8 is rewritten: `vm.ex` and `deploy/runtime.ex` stay compared, by permitted hunks. D7's classification is rewritten as one total table. D5 has the guard as the reviewer states it and the bound the deploy holds itself. `lib/`, `test/` and `scripts/` are still those of `0bf37fbb`. Places amended now carry "(fourth text, 2026-12-31)"; the last section answers round 2. One fork is reported with this text, on the division of D8.

Fifth text, 2026-12-31: advise round 3 (`reviews/2026-12-31-advise-3.md`, send-back, six points; no false `stopped` or `kept` found in the tables) and steer 26 to 32, which narrow the contract and supersede steer 11, 18, 19 and 22 where those say more. This text is shorter: the deploy classifies and writes the line, the guard is a keeper of the worker's lifetime, and what is not needed for the four promises below is a description or is gone. Places amended carry "(fifth text, 2026-12-31)"; the last section answers round 3.

Sixth text, 2026-12-31: advise round 4 (`reviews/2026-12-31-advise-4.md`, send-back, five points, one of them against the design; the tables T2 to T4, the hunks and the commit order confirmed) and steer 33 to 35. Nothing of this change ends a worker while a request of its decision can still be accepted, and C6 stands on that; the deploy has one absolute cutoff. Places amended carry "(sixth text, 2026-12-31)"; the last section answers round 4.

Seventh text, 2026-12-31: advise round 5 (`reviews/2026-12-31-advise-5.md`, send-back, five points, three of them repeats; steer 34's fix, the tables and the named mutants confirmed) and steer 36 to 40. The deploy's wait is one armed wake-up; the mutant list is a floor; a registry write that commits after its lock is the fourth exception. Places amended carry "(seventh text, 2026-12-31)"; the last section answers round 5.

Eighth text, 2026-12-31: advise round 6 (`reviews/2026-12-31-advise-6.md`, send-back, six points, none against the design) and steer 41 to 43. Only the lines those points name are changed, and they carry "(eighth text, 2026-12-31)"; the last section answers round 6.

**Steer n** is point n of [`steer.md`](steer.md). `DE` is [`add-domain-edit-on-current-row`](../archive/2026-12-31-add-domain-edit-on-current-row/design.md), now at its fifth text (`e2081653`; fourth text, 2026-12-31: this line named its second), which ships first (steer 1). `RL` is at its second text (`fa989d9f`). Every rule is stated here once (steer 8); [`proposal.md`](proposal.md), [`tasks.md`](tasks.md) and the [spec delta](specs/serialised-vm-stop/spec.md) cite decisions by number.

**Numbering.** The decisions keep the numbers of the first text (`c0dcf4ca`), so that the steer's references hold. D2 states what this change relies on from `DE` and, since the third text, from `RL`.

Words. **A** is the previous VM of a deploy, **B** the new one. **The decision** is everything from taking A's lock to the VM's answer. **Fact n** is a numbered fact of the proposal. `SQ` is `add-gateway-serving-query`, `RP` is `remove-elixir-gateway-parser`. Paths without a root are under `lib/mjolnir/`. Adoption is `api/adopt.ex`. **Routed** means: the row the deploy wrote has a domain and routes are enabled (`deploy/runtime.ex:507`). **Distinct displacement** means: the write replaced a row whose VM has another canonical id than B (`runtime.ex:603`, `811–813`).

## What this change promises

*Decided (steer 27).* Four things, and nothing else is a guarantee.

1. **No wrong stop.** A stop of A is accepted by A only on a decision made under A's lock, with every check of D3 passed, no later than the request's expiry, and while that lock is still held (D3, D4, D5, D6; sixth text, 2026-12-31; steer 34: the last clause, on the premise of D1, C6).
2. **No false `stopped`.** The deploy says `stopped` only after `:accepted` and a matching normal `DOWN` (D4, D7).
3. **No false `kept`.** The deploy says `kept` only when it knows that no request of this decision was sent, or that the VM refused it (D7; steer 33).
4. **The deploy returns** when it handles the one wake-up it armed at the start for the cutoff, if not before, with `unknown` when it knows neither. No clock time is promised (D5, D7; seventh text, 2026-12-31; steer 39).

Everything else this text says of reporting is description and best effort: when a worker dies, whether a journal line was written, how many there are. "A wrong stop" is the one of D1, with the premises and exceptions D1 and D9 state.

## D1. A later publication alone cannot make a stop wrong, on a registry that loaded completely

*Decided (steer 7, steer 9).* This change adds no mechanism against a later publication of the controller and does not touch the route reconciler. The argument needs one rule in the registry, which is `RL`'s (third text, 2026-12-31; steer 15: the second text added it here). This is the only place where the argument is made.

Advise round 1 tried the argument first: claims C1 to C5 hold, and C6 was broken as an exhaustive proof by a registry that had skipped a row at its start. C6 is rewritten below and claims what holds (second text, 2026-12-31).

**The schedule the earlier reviews gave** (`../archive/2026-12-31-add-gateway-serving-query/reviews/2026-12-29-advise-1.md`, must-fix 1). H is the app's name.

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
  - *By a write.* The writers of rows are three. An adoption holds A's lock from before its read to after its write (`api/adopt.ex:48–71`). (Sixth text, 2026-12-31; steer 34; round 4 point 1.) The decision holds the same lock from before its state read until A has answered the request, A's process is seen to have ended, or the worker's clock reads past the expiry (D3, steps 1 and 10), and nothing of this change ends the worker before the end, which lies after every expiry (D5). So no adoption gets the lock while a request of this decision can still be accepted. One that gets it afterwards reads A's state first (`api/adopt.ex:49`, `84–90`; `vm.ex:426–445`): after `:accepted` it fails, for a process that has accepted a stop; after a refusal, or after an expiry that has passed, A is not stopped by this decision, and the adoption names a VM that runs on. This rests on no order between the signals of different senders. **Its premises** (seventh text, 2026-12-31; steer 36, 37) are two. A write made under A's lock is committed before that lock is released; and no process outside this change kills the worker or its keeper, and the worker does not fault, between its send and that moment. *The first fails today:* an adoption's `put` is a call with a limit of five seconds (`deploy/registry.ex:93–95`); when the registry is stalled for longer, the adopter leaves the lock and its write can commit afterwards (eighth text, 2026-12-31; round 6 point 6: what a decision in between reads depends on a further order, and nothing is claimed of it). That is a fault of every writer under the lock, wrong whether or not anything is stopped, because the caller is told the adoption failed and the row says it happened. It is bug `mjolnir-08hs.35`, the fourth stated exception, and nothing here guards against it (D9, limit 13). *The second:* such a kill or fault frees the lock while the request is live; an adopter can then read A as running and write its row before A takes the request, and A accepts while named. That is outside the first promise, as a killed VM process is (D9, limit 12). A deploy names the VM its own spawn returned (`runtime.ex:235–238`, `327–329`, `433–435`), and a spawn makes a new id (`vm.ex:269`); the one exception is bead `mjolnir-k9rm` (steer 4; D9, limit 1). A domain edit writes the VM id the row has at that moment (`DE` D1, step 5). In `lib`, `Registry.put` has no other caller than `runtime.ex:501`, `api/adopt.ex:66` and, until `DE`, `domains.ex:89` and `132`.
  - *By a load.* `Deploy.Registry` is restarted by its own supervisor, apart from everything else (`deploy/supervisor.ex:24–29`). The new process builds its table from the files (`registry.ex:138–143`, `383–410`). A file the earlier start could not read, and that this start can, is a row the earlier table did not have. Round 1 gave the schedule: J and H share A; a start skips J's file on a read error; H is redeployed to B and A is displaced with `named` false; the registry alone restarts after the count read and loads J; the next publication routes J to A; A is stopped. **The condition:** the epoch of the displacement began with a complete load, which `RL` D1 lets a decision know (third text, 2026-12-31; D2). Then every row on disk was in the table when `named` and the count were computed, every later change of the files went through a write (C4), and a later load can find nothing that names A.
  - *What the two conditions leave out,* each under D9: `mjolnir-k9rm`; a registry file changed by something other than the registry; a `delete` whose file could not be removed, which leaves a file its table no longer has (`registry.ex:197–208`; no caller in `lib`).

From C1 to C6: after the count read, under those conditions, no row names A and none can come to name A, so no publication of the controller, at any later time, has a route to A. What the controller's own base-file editor writes back is D6.

**The premise about addresses** (fifth text, 2026-12-31; steer 26; round 3 point 1). C2 makes a route's target a function of a VM id, through that VM's address. The argument holds while no render gives another routable VM an address that is A's live address. Today a render can: for a VM that does not answer its probe it puts the address the allocator would give that id (`gateway/routes.ex:582–628`), and a reattached VM's real address need not be that one. Such a route can point at A while no row names A. That is a fault of the render, wrong whether or not anything is stopped, and it is bug `mjolnir-08hs.34`. It is the second stated exception to this argument, beside `mjolnir-k9rm`; the third is a kill from outside and the fourth a write that commits after its lock (C6, "Its premises"). Nothing here guards against it.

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

1. A registry records at its start whether every stored record was loaded, and while it was not, `generation/1` answers `{:error, :incomplete_load}` for every VM id until a start that loads completely; no write and no read ends it (`RL` D1). C6 of D1 uses it: a count that can be read was computed on a table that had every stored record the start saw. (Fifth text, 2026-12-31; round 3, should-change 3.) What `RL` supplies is a load with no observed skip, with the limits of `RL` D2: a listing that succeeds and is short, and two files that decode to one app name, are not seen.
2. A restart of the registry alone gives a new epoch, zero counts and a load judged anew (`RL` D1). Step 6 of D3 and limit 7 of D9 use it.
3. The start logs `Deploy.Registry: load incomplete (<n> skipped); …` and, per file, the warning `Deploy.Registry skipping` of today (`RL` D1, D6). Tasks R0 and R2 read them.

Without `RL` deployed, C6 has the hole round 1 found, and step 6 never sees that answer: the word `registry` is then never given. D3 to D7 hold either way. This change adds one thing to `RL`'s rule and takes nothing from it: the word and the sentence a deployer reads for a VM kept for that reason, where `RL` alone leaves the sentence of `main` (`RL` D7).

## D3. The order of the decision

The deploy's steps before the decision are those of `main` and stay in the deploy's process: the publication's result, the new VM's address, the name served alone at B in the publication's check, nothing distinct displaced, and `named` (`runtime.ex:559–607`). One line is added: immediately before it asks for the publication (`runtime.ex:560`), the deploy notes the base-file activity (D6).

**Where the inputs come from** (second text, 2026-12-31; round 1 point 8). On both guest paths (`runtime.ex:252–290`, `417–454`) the previous VM is the one in the displacement that the successful write returned, the domain is the one that write stored, and the port is the one of the row as written (`runtime.ex:498–513`, `531–543`). None of the three is taken from the row the deploy read before its write. The body the conditions judge is the one the publication's confirmation returned; it is not read again (`RP`'s requirement, "on the same input").

The decision runs in one process, **the stop worker**, started for this one decision, which does nothing else. Its home is a new module, `Mjolnir.Deploy.Stop`. In this order:

1. Take A's lock (`Mjolnir.Deploy.VmLock.transact/2`, unchanged). The worker holds it until its function returns, which is not before step 10 lets it (sixth text, 2026-12-31). Nothing of A is read before the lock is held (fourth text, 2026-12-31).
2. Resolve A's registered process once, by the exact id and then by the canonical one (`vm.ex:2781–2790`). Read the state from that process. Then, in this order: that process is still the registered one; the state is `running`; its address normalises. *(as `vm.ex:506–516`, `runtime.ex:614–616`)* When the first of these fails, nothing further is read.
3. In the body of the publication's check: the name served alone at B, and no route that points to A's address. *(as `runtime.ex:616–617`, `748–753`)*
4. Read the clock: *t_e*. Ask the veto. *(as `runtime.ex:632–680`: only for a `socket` or `unchanged` confirmation, not under `off`; evidence that is not of that shape keeps, `:634–636`, `677–680`)*
5. The base-file activity equals the note, and the note shows none in flight (D6).
6. A's registry count and epoch equal those of the displacement. A read that fails, for an incomplete load or for any other reason, keeps. *(as `runtime.ex:732–746`; read last among the evidence)*
7. A's registered process is still the one of step 2. *(as `vm.ex:518`)*
8. Read the clock: *t_c*. It must be before the decide limit, and less than the evidence window after *t_e* (D5).
9. Announce to the deploy (fifth text, 2026-12-31: it said the guard), with the expiry *t_c* plus the accept window (D5). Then send the stop request to the process of step 2 (D4). The id is not looked up again for the send (fourth text, 2026-12-31; round 2 point 5).
10. Wait for the VM's answer and for its end (D4), and report. (Sixth text, 2026-12-31; steer 34.) Once it has sent, the worker returns, and so frees the lock, only after one of three: A's answer; the `DOWN` of A's process; its own reading of the clock past the expiry. No limit of that wait is shorter than the expiry, and a wait that ends by its limit before the expiry frees nothing.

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

## D5. One deadline

*(Fifth text, 2026-12-31; steer 27, 28, 30, 31: the guard of the second to fourth text, which classified and forwarded, is a keeper now; the deploy's acceptance bound and the per-call processes are gone. Sixth text, 2026-12-31; steer 34, 35: the keeper no longer watches the deploy; nothing ends a worker before the end; the deploy has one cutoff.)*

On `main` nothing bounds the decision: `:global.trans/3` retries without limit (`deploy/vm_lock.ex:10–13`), and the individual limits of the reads do not bound the whole (Fact 5).

**The numbers**, each an application setting so that tests can shorten them:

| Name | Default | Meaning |
|---|---|---|
| `:stop_decide_ms` | 15 000 | the **decide limit** is *t0* + 15 s; step 8 needs *t_c* before it |
| `:stop_evidence_ms` | 3 000 | the **evidence window**: step 8 needs *t_c* − *t_e* less than it |
| `:stop_accept_ms` | 2 000 | the **accept window**: the expiry is *t_c* + 2 s |
| `:vm_stop_timeout_ms` | 10 000 | the wait for A's end after `:accepted` (existing); also the limit of the state read, as today (eighth text, 2026-12-31) |
| `:stop_cleanup_ms` | 1 000 | the **cleanup bound**: the time from the end to the cutoff |

**One model of time.** One clock, the node's monotonic clock in milliseconds. Three readings, each at a named step: *t0* by the deploy before it starts the keeper and the worker; *t_e* at step 4; *t_c* at step 8. The two tests of step 8 are made on *t_c* and nowhere else. The expiry is *t_c* plus the accept window. The VM accepts by its own reading, inclusive at the expiry (D4).

**What is bounded, and what is not.** Only a check that accepts is bounded (sixth text, 2026-12-31): the VM accepts a request of this decision by a check made no later than its expiry, and a check that refuses may be made at any later time (TB2 makes one). The expiry is less than 17 s after *t0* and less than 5 s after *t_e*, with the defaults. Those are bounds on an accepting check. They are not bounds on when the request physically leaves the worker, which may be after the decide limit when the worker stalls between step 8 and the send; nor on how long the VM takes to end; nor on the age of the publication's confirmation, which is older than *t_e* by the time the lock and the first reads took.

*On the inference path* no veto is asked, so *t_e* is the time of no observation of the gateway. There the evidence window bounds only the age of the worker's own later reads, steps 5 to 7, and says nothing about the gateway (D9, limit 3).

**The end and the cutoff** (seventh text, 2026-12-31; steer 34, 35, 39). Before it starts anything, the deploy reads *t0*, makes the decision's reference (D7) and computes two absolute times, once:

- **the end**: decide limit + accept window + 1 s + `:vm_stop_timeout_ms` + 1 s, which is *t0* + 29 s with the defaults. The keeper's kill of the worker is scheduled for it;
- **the cutoff**: the end + the cleanup bound, *t0* + 30 s with the defaults. The cleanup bound is the time left for the `DOWN` of a worker killed at the end to reach the deploy.

29 s is a budget, not a fact about the worker: a worker that is never stalled has reported by then, and one that stalls between two of its steps may not have.

**The settings as used.** Each of the five is read through one function: a value below zero counts as zero, and one above one hour counts as one hour (steer 36, 39). They are read once, at *t0*, and that one snapshot gives the end, the cutoff and every limit of the worker, the accept window of the expiry among them (eighth text, 2026-12-31). The longest cutoff is so 14 402 000 ms after *t0*. Every sum is then a legal value for a timer, the keeper's among them, and for the worker's own waits. Every expiry is *t_c* plus the accept window with *t_c* before the decide limit, so it is before decide limit + accept window, and the end is that sum plus at least 2 s: the end lies after every expiry by its derivation, whatever the settings. No setting is refused.

**How the worker is started** (fifth text, 2026-12-31; steer 28). Two processes, in this order.

1. *The keeper.* The deploy starts it without a link and gives it the end. The keeper traps exits and arms one timer for the end, an absolute time. It does not monitor the deploy (sixth text, 2026-12-31; steer 34).
2. *The worker.* The deploy starts it with `spawn_monitor`, so the monitor exists from the worker's first instant. The worker does not trap exits. Its first act is to link itself to the keeper; then it runs D3.

The worker sends two messages at most, both to the deploy and both with the reference: the announcement of step 9, which carries the expiry, and one terminal report.

**Why a report cannot be lost behind the `DOWN`.** OTP preserves the order of signals from one process to another (Erlang reference manual, "Processes", "Delivery of signals"). The announcement, the report and the `DOWN` of the monitor are all signals from the worker to the deploy, and the monitor was set at the spawn, before the worker could send or end. So when the deploy takes the `DOWN`, every message the worker sent is already in its mailbox, and the deploy looks for them first (D7). *Not chosen: the keeper starts the worker and the deploy monitors the pid it is told.* That monitor can be set after the worker's death; the `DOWN` it then gives does not come from the worker, and no documented order ties it to the worker's earlier report.

**Nothing of this change ends a worker before the end** (sixth text, 2026-12-31; steer 34; round 4 point 1). Two things of this change can end a worker: the keeper, when its timer for the end fires, and the deploy, when it handles its wake-up for the cutoff (seventh text, 2026-12-31). Neither is before the end, and the end lies after every expiry. So while a request of this decision can still be accepted, the worker lives and holds A's lock, unless something outside this change kills it or its keeper, or it faults (D1, C6, "Its premises").

**The keeper** keeps the worker's lifetime and has no part in the result: it sends nothing to the deploy, records nothing and writes nothing.

- When the timer fires, it ends with a reason that is not `normal`. The worker is linked and does not trap exits, so it ends too.
- When the worker ends, the keeper gets its exit message and ends.
- A worker whose keeper is already gone fails its link and ends before it has read anything.
- The keeper does not learn that the deploy is gone. A worker that outlives its deploy finishes, or is ended at the end; its messages go to a process that is no more. That is harmless.
- A keeper that is lost takes its worker with it, which is the kill from outside of C6's premise. The deploy then sees the worker's `DOWN` and classifies it as any other (D7): the result stays true.

When the worker actually dies is best effort and no promise (steer 30). The end is the time at which that is **scheduled**; when the keeper gets to run, when the worker dies and when OTP's lock server frees its lock follow as the scheduler gets to them, never before the end. A lock held by a killed worker is free *eventually*. A request already in A's mailbox does not die with the worker: it is accepted until its expiry and not after (D4), and at the end every expiry has passed.

**No call is cut short** (fifth text, 2026-12-31; steer 31; this replaces the fourth text's two helper processes). The veto and the count read keep their implementations of today, with their limits of one second and five (`runtime.ex:706–707`; `deploy/registry.ex:123–125`), inside held code, and log as today. The state read is not held code (eighth text, 2026-12-31; round 6 point 5): its lines (`vm.ex:509–512`) leave with W1, and the worker copies them, a call of `:get_state` to the pid of step 2 whose limit is `:vm_stop_timeout_ms` as normalised above, ten seconds by default. `VM.get/1` is not used for it: it resolves by id and has another setting. The worker starts no process per call. An answer that comes late fails step 8, which is what the decide limit is for. Taking the lock has no limit, because `vm_lock.ex` is not edited: a worker that waits for it waits until the end.

**Why late work cannot be accepted.** Step 8 makes one clock reading serve twice: it allows the decision only before the decide limit, and the expiry is computed from that same reading. A worker that stalls anywhere before step 8 fails step 8. A worker that stalls between step 8 and the send delivers a request that the VM accepts only until the expiry. A killed worker sends nothing after its death.

**The deploy's own wait** (seventh text, 2026-12-31; steer 39; round 5 points 3 and 4: this replaces the receives with computed limits of the sixth text). At *t0*, before it starts the keeper, the deploy arms one timer for the cutoff, as an absolute time, whose message carries the reference: **the wake-up**. The deploy then has one blocking receive, which matches three things and has no limit of its own: a valid report, the worker's `DOWN`, the wake-up. No receive of the deploy computes a duration, so none can be entered late with a stale one.

- A valid report, or the `DOWN`, taken before the wake-up: the deploy classifies (D7) and returns.
- The wake-up: the deploy looks once, without blocking, for a valid report and for the worker's `DOWN`, classifies by what it finds (D7), kills the worker when it found no `DOWN`, and returns. It does not wait for that kill to take effect.

**"By the cutoff"** means, everywhere in this contract: taken before the wake-up, or found in the deploy's mailbox at that one look. A valid report that arrived after the cutoff's clock time and before a late deploy handled its wake-up is found, and counts. What arrives after the look counts for nothing.

A timer that is cancelled or left behind by a deploy that returned early delivers at most one message with a reference nobody matches.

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

**The rule.** `BaseFile.transact/1` counts. Two counters, `began` and `finished`, live in one `:atomics` reference. Once `transact/1` holds the lock it sets `finished` to `began` (a holder that was killed left them apart, and under the lock nobody else is in flight), adds one to `began`, runs the function, and on every way out sets `finished` to `began`. `BaseFile.activity/0` returns `{reference, began, finished}`, or `:unknown` when no reference exists; `transact/1`, holding the lock, creates the reference when none exists and counts its own pass, and the application's creation is serialised by the same lock (steer 44; code review 1 point 1).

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

*Decided (steer 6, 12, 20, 27, 28, 29). (Fifth text, 2026-12-31: the deploy classifies and writes the line; eighth text, 2026-12-31: it chooses the line and hands it over, below. Table T1, the rule for a lost guard, the delay before an `unknown` is told, the guard's record of its kill, the reference in the journal and the process that wrote a line are gone.)*

**Scope: a distinct displacement only.** The three results below, their fields, words, sentences and journal lines exist only for a routed deploy that displaced a distinct VM. Everything else is as on `main`:

- a first deploy, or a redeploy onto the same canonical id, whose publication or whose check of the new VM fails: `route: "pending"` with `route_detail: "the route is not confirmed"` and no `previous_vm` field (`runtime.ex:782–795`, `865–870`);
- the same, successful: no `route` field and no journal line.

**The results.**

| Result | Meaning | Word | Deploy's result | Decision line |
|---|---|---|---|---|
| **stopped** | the VM accepted this request, and its process was then seen to end normally (D4) | none | no `route` field, as today | info `Deploy.Runtime: <app> previous VM <id> stopped` |
| **kept** | no stop was sent by this decision, or the VM answered that it refused it | one | `route: "pending"`, `route_detail` with the sentence, `previous_vm: "kept"`, `previous_vm_id`, `previous_vm_reason` | warning `Deploy.Runtime: <app> previous VM <id> kept (<word>)` |
| **unknown** | everything else | one | the same with `previous_vm: "unknown"` | warning `Deploy.Runtime: <app> previous VM <id> unknown (<word>)` |

`kept` says what this decision did, not that A runs: with `process` or `state`, A may already have been absent or not running. `route: "pending"` keeps its place and means that the cutover is not complete; the sentence says what is. `route_detail` reaches the deployer as a progress line, as today (`deploy/orchestrator.ex:669–671`). The three `previous_vm` fields are carried into the orchestrator's result and so into the last line of the deploy API's answer (`deploy/orchestrator.ex:77–82`, `156–168`, `624–628`; `api/router.ex:2973–2994`), beside `route` and `route_detail`. The existing lines `Deploy.Runtime: veto kept the previous VM (<word>)` stay exactly as on `main`.

**The deploy classifies, once, in its own process.** Before a worker exists the result is T2's. With a worker it is T3's, at the first of three moments: a valid report; the worker's `DOWN`; the wake-up (seventh text, 2026-12-31; steer 39). At a `DOWN` the deploy first takes what already waits in its mailbox, and D5 says why that is everything the worker sent. At the wake-up it makes the one look of D5, which need not find everything: what is missing then is row 4.

**The reference** is one fresh term per decision, made by the deploy. The announcement, the report and the wake-up of D5 carry it. It is for those three messages only (eighth text, 2026-12-31; round 6 point 4): the monitor and the call to the VM keep OTP's own tags.

*T2: before a worker exists.* The conditions in the order in which the deploy tests them (`runtime.ex:559–607`); the first that fails gives the word.

| Order | What failed | Word | Sentence |
|---|---|---|---|
| 1 | the publication was not confirmed | `route` | S1a |
| 2 | the name is among those the publication left out | `omitted` | S1b, with the conflicting file as today |
| 3 | the new VM's address is unknown | `target` | S1b |
| 4 | the name is not served alone at B in the publication's check | `served` | S1b, with the conflicting file as today |
| 5 | another row or an extra named A at the displacement | `named` | S2 |

*T3: with a worker.* The rows are tried from the top.

| | What the deploy has | Result and word | Sentence |
|---|---|---|---|
| 1 | a valid report | the report's (T4) | by the word |
| 2 | the worker's `DOWN`, no valid report, no announcement | kept; `deadline` when the deploy's clock at that `DOWN` is at or after the end, otherwise `died` | S2 |
| 3 | the worker's `DOWN`, no valid report, an announcement | unknown; the same two words by the same reading | S3 |
| 4 | the wake-up, and neither a valid report nor a `DOWN` found at its look | unknown, `unproven` | S3 |

A report or a `DOWN` observed by the cutoff (D5, "By the cutoff") is row 1, 2 or 3; one that is not counts for nothing, whenever it was sent. T3 governs every case of missing proof, and chooses its word without regard to any check: a worker that failed a check and died before its report is row 2 with `died` or `deadline`. That word and the check's can both be `deadline`; the row decides (seventh text, 2026-12-31; round 5 point 4). **Valid** means: the message carries the reference, comes from the worker's pid, and holds a pair of T4, or `stopped` without a word. Anything else is no report (steer 25), and the decision is classified by the rows below the first.

*T4: the worker's report.* One pair per decision: the first failure in the order of D3 gives it, and nothing after that failure is read. In the VM the clock is compared before the state.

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
| 13 | 8 | *t_c* is not before the decide limit | kept, `deadline` | S2 |
| 14 | 8 | *t_c* − *t_e* is not less than the evidence window | kept, `stale` | S2 |
| 15 | 10 | the VM refused, its clock past the expiry | kept, `expired` | S2 |
| 16 | 10 | the VM refused, not `running` | kept, `not_running` | S2 |
| 17 | 10 | `:accepted`, then `DOWN` with `:normal` within `:vm_stop_timeout_ms` | stopped | none |
| 18 | 10 | `:accepted`, then `DOWN` with another reason | unknown, `abnormal` | S3 |
| 19 | 10 | `:accepted`, and no `DOWN` in that time | unknown, `ending` | S3 |
| 20 | 10 | `DOWN` and no answer | unknown, `gone` | S3 |
| 21 | 10 | neither by expiry + 1 s | unknown, `no_answer` | S3 |

Rows 5 to 7 name one failure, of the one check of step 3: the check decides, and the word is chosen after it failed and cannot make it pass. A word belongs to the check that was reached and failed: `untyped` and `registry` in one deploy give `untyped`, and step 6 is never read (fifth text, 2026-12-31; round 3 point 6). Rows 15 to 21 are the six rows of D4's table: a refusal stands whatever follows it; an answer of a process precedes its `DOWN`, so "no answer" at a `DOWN` is known.

**The promises, row by row** (steer 27). `stopped` is row 17 alone. `kept` is T2, where no worker exists; rows 1 to 14 of T4, where the worker ended before step 9; rows 15 and 16, the VM's refusal; and row 2 of T3, where the worker is dead and announced nothing, and it announces before it sends. Everything else is `unknown`. The wake-up and row 4 of T3 make the deploy return.

**An `unknown` is told at once** (fifth text, 2026-12-31; steer 28: the delay of the earlier texts is gone). In row 3 of T3 the request may still wait in A's mailbox, and A accepts it until its expiry. S3 says so: it names all three states.

On an uncertain dispatch the deploy does not send again and does not kill by id (steer 11).

**The decision line** is chosen by the deploy when it classifies. The deploy hands it to a process it starts without a link, which writes it, and goes on without waiting (eighth text, 2026-12-31; steer 43; round 6 point 3: a log handler under load answers synchronously, and a write in the deploy's own process would be a wait after the wake-up). It is best effort and no promise (steer 27, 29): a deploy that dies hands none over, and nothing is claimed about how many lines a decision leaves. Whoever needs to know what became of a displaced VM reads the displacement record, `Deploy.Runtime: replaced '<app>' service VM <id> with <new>` (`runtime.ex:545–552`), which is written before the decision, and looks at the VM (D12).

**The words.** A closed list: those of T2 and T4, and `died`, `deadline` and `unproven` of T3. The word of a result is that of the row that won (sixth text, 2026-12-31; round 4 point 3): in T2 and T4 that is the first check that was reached and failed; in rows 2 to 4 of T3 no check need have failed.

- **S1a**, unchanged from today (`runtime.ex:798–809`): "the route is not confirmed; previous VM `<id>` may still be running. Check that no route or app still uses it before mj kill `<id>`. Until then both versions can run, including scheduled jobs against a shared database."
- **S1b** (second text, 2026-12-31): "the publication is confirmed, but `<domain>` is not verified at the new VM; previous VM `<id>` may still be running. Check that no route or app still uses it before mj kill `<id>`. Until then both versions can run, including scheduled jobs against a shared database."
- **S2** (second text, 2026-12-31): "the route is confirmed; previous VM `<id>` was not stopped (`<word>`) and may still be running. Check that no route or app still uses it before mj kill `<id>`. Until then both versions can run, including scheduled jobs against a shared database."
- **S3** (second text, 2026-12-31): "the route is confirmed; a stop may have been sent to previous VM `<id>`, and it was not seen to end cleanly (`<word>`). It may have ended, may be ending or may still be running: see mj info `<id>`. Check that no route or app still uses it before mj kill `<id>`."

This corrects finding F1 of the `RP` rehearsal (`../archive/2026-12-31-remove-elixir-gateway-parser/rehearsal.md`): a VM kept after a confirmed route is no longer reported as "the route is not confirmed".

*Not chosen: also `route: "confirmed"` for a VM kept after a confirmed route.* It changes the meaning of an absent `route` field and on the order of a hundred assertions (steer 6).
*Not chosen: journal words only.* The deployer would still read "the route is not confirmed" for a confirmed route.

## D8. The comparison with `87eec25f` stays, by permitted hunks

*Decided (steer 17, which supersedes steer 5 for `vm.ex` and `deploy/runtime.ex`; steer 24; steer 32). (Fourth text, 2026-12-31: this section is rewritten. The second and third text lifted the comparison of both files, and every guard in them then owed a test and a mutant; round 2 point 5 found more unlisted guards.)*

When this change is built, `DE` and `RL` have landed, and `test/mjolnir/gateway/veto_test.exs` compares with commit `87eec25f`: `vm.ex` and `deploy/vm_lock.ex` byte for byte (`veto_test.exs:21–30` on `main`, less what `DE` and `RL` changed there), and `deploy/runtime.ex` outside permitted hunks (`:31–66`).

- `deploy/vm_lock.ex` is not edited. Its byte comparison stays.
- `vm.ex` leaves the byte list and is compared as `87eec25f` with the hunks W1 to W3 below, each at one place, the whole file compared, as the router is (`veto_test.exs:68–72`, `100–106`).
- `deploy/runtime.ex` keeps its comparison, which gains the hunks Q1 to Q5 below, each at one place.
- `deploy/stop.ex` is new: the function the deploy calls, which starts the keeper and the worker, waits and classifies (D5, D7), and the worker. Nothing of it is compared, and everything in it binds.
- (Fifth text, 2026-12-31; round 3, should-change 1.) The helper `strip_helpers/1` of the test (`veto_test.exs:376–382` at `0bf37fbb`; the file has moved since), which cuts the whole veto out of both texts before it compares, is retired: with it the veto's functions would not be held at all. The comparison builds the exact block of today from `87eec25f` with its existing hunks and then applies Q1 to Q5.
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
| Q2 | `maybe_stop/8` (`:586–628`): the calls of `keep_previous` in its first, second and fourth branch gain their word (`target`, `served`, `named`); the body of its last branch (`:609–626`) is replaced by the lines that build the worker's input, call the function of `deploy/stop.ex` and turn its result into the deploy's (D7). The five branch heads and the body of the third branch are the lines of today. |
| Q3 | removed: `generation_holds?/3` (`:732–746`) and `stop_bound/3` (`:773–777`). |
| Q4 | `keep_previous/5` and `unconfirmed_line/2` (`:782–809`) are rewritten: the word, the fields and the sentences of D7, and the deploy's decision line, handed over as D7 says. |
| Q5 | `route_fields/2` (`:861–872`) gains the clauses for the results of D7. |

**What Q2 hands the worker.** The checks of steps 2 to 4 that live in `runtime.ex` stay there, unchanged, and the worker reaches each through one function that the last branch builds: for A's address, `state_ip/1`; for step 3, `serves_new_only?/5` over this confirmation's body, the stored domain, B's address and the port, taking A's address; for step 4, `serving_veto?/6` with this `ops` and this evidence and the same four values, taking A's address. For step 6 the branch hands over the read function (`ops.generation`, by default `Registry.generation/1`), A's id, and the count and epoch of the displacement, and the worker compares. The note travels with them. (Fifth text, 2026-12-31; steer 31.) Nothing wraps the veto or the count read any more. The veto's line in the hunk is the call of `:618` as it stands, less its trailing `and`, inside one function of A's address; the function it calls, its one-second limit and its journal lines are those of `main`.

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
| a keep names no previous VM when the write displaced none or the same one | `:783–786`, inside `keep_previous/5` | binding: Q4 rewrites it (M10; fifth text, 2026-12-31) |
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

**The list is a floor** (seventh text, 2026-12-31; steer 38). For every condition and every operand of a rewritten hunk or of the worker that guards one of the four promises, the builder shows a mutant that a test catches, whether or not this text names it. The tables below are the ones five reviews found; they are where the builder starts, not where the duty ends. Completeness is judged against the code, by the code review, where a missing one is a must-fix. In a review of this text a missing entry is a should-change.

**In the VM's clause (W3), commit 2.**

| | Condition | Mutants |
|---|---|---|
| V7 | A request past its expiry is refused and changes nothing; at the expiry it is accepted | the expiry not compared; compared with "less than" |
| V8 | A request to a VM that is not `running` is refused and changes nothing; the clock is compared first | the state not compared in the clause; the state compared before the clock (fifth text, 2026-12-31) |
| V11 | An accepted request ends the process normally (fifth text, 2026-12-31) | `:accepted` answered and the process going on |
| V9 | The answer `:accepted` is sent before the stop begins | the answer given through the stop tuple |
| V12 | A refusal goes on: the callback's return after `{:refused, _}` is no stop (sixth text, 2026-12-31; round 4 point 4) | `{:refused, :expired}` answered and a normal stop returned, with both comparisons intact; the same for `{:refused, :not_running}`. Caught by TB2's direct call of the clause, which reads the returned tuple, and by its case through the test GenServer, where the process runs on |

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
| M8 | Step 6 (the worker's own comparison) | the count not compared; the epoch not compared; a failed read and a raise each taken as a match; `{:error, :incomplete_load}` taken as a match, and reported as `count` |
| M9 | Step 5: the note idle, and the second sample the same reference with the same numbers (D6) | a busy pair that did not change accepted; another reference with equal numbers accepted; a pass whenever each sample is idle |
| M14 | No false `kept`, no false `stopped`, and the return (fifth text, 2026-12-31; the classification of D7) | a `DOWN` after an announcement classified `kept`; the report sent before the announcement; `stopped` reported on `:accepted` without the normal `DOWN`; a report with the reference and a pair outside T4 taken as valid; no return at the wake-up (seventh text, 2026-12-31: it said "at the end"). (Sixth text, 2026-12-31; round 4 points 2 and 4.) The request dispatched before the announcement, in both places of the gate: send, gate `:announced`, announce; and send, announce, gate. TB4's kill at that gate catches each: the first gives `kept` with a request in the stand-in's mailbox, the second a request where none may be. (Seventh text, 2026-12-31; steer 38, 39; round 5 points 3 to 5.) A blocking receive of the deploy that does not match the wake-up; a receive with a limit computed from a clock reading; a report found at the look not counted; a second, blocking look after the wake-up. A normal `DOWN` of A without `:accepted` reported `stopped`; a normal `DOWN` of another process after `:accepted` reported `stopped`; `no_answer` reported `kept`. Caught by TB4's suspended deploy and by TB2's three cases of that name. (Eighth text, 2026-12-31; steer 43.) The decision line written in the deploy's own process. Caught by TB4's blocked log handler |
| M15 | The worker frees the lock only after A's answer, A's `DOWN` or a clock reading past the expiry (sixth text, 2026-12-31; steer 34) | the wait for the answer given a limit before the expiry, so that the lock is released at the call's timeout. Caught by TB3's waiting adoption |
| M16 | Nothing of this change ends a worker before the end (sixth text, 2026-12-31; steer 34) | the keeper kills on the deploy's `DOWN`; the keeper's timer armed for a time before the end; the deploy kills the worker before it has handled its wake-up. Caught by TB3's waiting adoption with the deploy killed, and by TB4 |

**In Q1 to Q5, commit 4.** (Fifth text, 2026-12-31; steer 32: M6 says more, and M10 to M13 are new.)

| | Condition | Mutants |
|---|---|---|
| M5 | Step 3 judges the body of this publication's confirmation | another body handed over: a check read again, and an empty table; A's address and B's exchanged |
| M6 | The veto asks about B as the target and about A's address | B's address handed over where A's belongs; another address or port handed over as B's |
| M7 | The veto gets this publication's evidence | `:inference` handed over for a `socket` confirmation |
| M10 | Q4: a keep names no previous VM when none, or the same one, was displaced | the same-id test removed, so that a failed publication names the new VM as the previous one |
| M11 | Q5: the three `previous_vm` fields reach the result | the fields dropped |
| M12 | Q2: the count read is of A | B's id handed to the read |
| M13 | Q1: the note is taken before the publication is asked for | the note taken after it |
| M17 | Q2: the count and epoch the worker expects are the displacement's (sixth text, 2026-12-31; round 4 point 4) | the generation read afresh in the branch and handed over as the expected one, so that M8's comparison passes against itself. Caught by TB3's adoption between the write and the decision |
| M19 | Q2: the one id handed to the worker, for the lock, the state read and the stop, is A's (seventh text, 2026-12-31; steer 38; round 5 point 5) | the id of an unrelated running VM C handed over there, while the count is still read of A. With no route to C every check passes and C is stopped. Caught by TB1's recipient case made through the deploy as wired |
| M18 | Q2, Q4: the worker's loss after an announcement reaches the deployer as `unknown` (sixth text, 2026-12-31; round 4 point 4) | the wiring turns T3 row 3 into `kept`; into `:confirmed`, with no `route` field. Each with M14 intact in `deploy/stop.ex`. Caught by TB4's kill at `:announced` made through the deploy as wired, which reads the result map |

M3, M5, M6 and the bypass of the secrets refusal are the reviewer's four of round 2 point 5; the last is held and owes nothing, by the first row of the division. M1, M2 and M9 are the others steer 17 names. **Dropped with their code** (steer 28 to 31): a read that outlasts its bound taken as a match, which needed the per-call process; and round 3's mutant of the deploy's wait to the acceptance bound after a lost guard, which no longer exists.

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
8. (Second text, 2026-12-31.) **When a worker dies and when its lock is free.** The end is scheduled, and both follow eventually (D5; fifth text, 2026-12-31; steer 30).
9. (Second text, 2026-12-31.) **A registry `delete` whose file could not be removed** (D1, C6; `RL` D2). No caller in `lib`.
10. (Fifth text, 2026-12-31; steer 26.) **A render that gives another VM A's address by the allocator's fallback** (D1, "The premise about addresses"). Bug `mjolnir-08hs.34`.
11. (Fifth text, 2026-12-31; steer 29.) **What a deploy that died decided.** It writes no line, unless it had already handed the line to the unlinked writer, which can still finish it (steer 43; code review 1). The displacement record and the VM itself say (D12).
12. (Sixth text, 2026-12-31; steer 34.) **A worker or its keeper killed from outside this change, or a fault in the worker, between its send and A's answer.** The lock is then free while the request can still be accepted (D1, C6, "Its premises"). No code of the controller does that; an operator's `Process.exit/2` could.
13. (Seventh text, 2026-12-31; steer 37.) **A registry write that times out and commits after its lock is released** (D1, C6, "Its premises"). Bug `mjolnir-08hs.35`.

## D10. Order of commits

One invariant binds, not a list (steer 8): **every commit compiles with no warning that is not in `openspec/changes/archive/2026-12-31-remove-elixir-gateway-parser/logs/warnings-4acf8ce9.txt`, and passes the gateway, deploy and API suites on its own. A test, a fixture or a caller is changed in the commit that breaks it.** A missing entry in the inventories below is a should-change of the review.

The base is `main` with `DE` and `RL` landed. (Second text, 2026-12-31: the inventories of commits 2 and 4 are longer. Third text, 2026-12-31: commit 0 of the second text, the load rule, is `RL`'s one commit; the numbers 1 to 4 are kept. Fourth text, 2026-12-31; steer 17: commits 2 to 4 say which hunks of D8 each brings, and the tests of V1 to V6 and V10 start in commit 3, with the worker.)

1. `BaseFile` counts, and `Mjolnir.Application` creates the reference when none exists. No reader yet. *Breaks:* nothing expected.
2. `Mjolnir.VM` answers `{:stop_by, expiry}` and offers the lookup of D4: hunks W2 and W3. `stop_if/2` still exists and is still compared. The tests and mutants of V7 to V9, V11 and V12. *Breaks:* the entry `vm.ex` in the byte comparison of `veto_test.exs`, which becomes the comparison by hunks, with its altered files (D8).
3. `Mjolnir.Deploy.Stop`: the function the deploy calls, the keeper and the worker of D3 to D5 and the classification of D7, with their own tests against stand-ins. The tests and mutants of V1 to V6, V10, M1 to M4, M8, M9 and M14 to M16; the order test asserts D3. Beyond the named ones, D8's floor. No caller yet. (Fifth text, 2026-12-31.)
4. `Deploy.Runtime` notes the activity, calls that function, and reports by D7: hunks Q1 to Q5. `Deploy.Orchestrator` carries the three fields. `VM.stop_if/2` and `same_process?/2` leave: hunk W1. The mutants M5 to M7, M10 to M13 and M17 to M19, and D8's floor for Q1 to Q5; and the mutants of commit 3 once more, on the worker as it is now wired, in the same report. *Breaks, not exhaustive:*
   - the comparison of `runtime.ex`, which gains Q1 to Q5 and its altered files, and the string assertions beside it (`veto_test.exs:31–66` and its helpers from `:299`); the comparison of `vm.ex`, which gains W1;
   - the stand-ins, which must answer the request: `Mjolnir.Test.StandInVm`, `test/support/gateway_cutover.ex`, and the local `Mjolnir.Gateway.CutoverStandIn` (`test/mjolnir/gateway/cutover_test.exs:1–28`);
   - every test that injects `stop_if` (`cutover_test.exs`, `veto_deploy_test.exs`, `path_split_test.exs`, `serving_query_test.exs`, `veto_test.exs`), and any direct test of `stop_if/2`;
   - every assertion of the sentence, or of a bare `:pending`, for a distinct VM kept after a confirmed route (`cutover_test.exs`, `cutover_paths_test.exs`, `veto_deploy_test.exs`, `serving_real_test.exs`, `publication_test.exs`, `no_answer_test.exs`); the assertions of a bare `pending` without a distinct displacement stay as they are (D7);
   - the assertions that A's lock is free immediately after a deploy has returned (D11, "The lock after a return"; sixth text, 2026-12-31);
   - `runtime_test.exs`, `runtime_guest_test.exs`, `runtime_registry_integration_test.exs`; the orchestrator's result type and tests, and the deploy API's test of its last line.

## D11. Tests

A rule that guards a stop has a test that fails when the rule is broken; the task names the wrong implementation. Races are forced with gates, not with sleeps: a gate is a function the test passes through the existing `ops` seam, which blocks until the test releases it. Where a test must outlast a window, it shortens the setting of D5; it does not wait the default.

The seams, all absent in production (fifth text, 2026-12-31: the guard's two and `:log` are gone with what they tested):

- `:at`, called by the worker with the step's name before steps 4, 5, 6, 7, 8 and 9, and with `:announced` after the announcement and before the send;
- `:now`, the clock of the deploy's wait, of the worker and of a stand-in;
- `:lock`, the function that takes the lock, by default `VmLock.transact/2`, so that a test can make the release stall.

"After the request is in the VM's mailbox" needs no seam: the stand-in is blocked, and the test waits until the stand-in's message queue holds the request (`Process.info/2`).

**The lock after a return** (sixth text, 2026-12-31; round 4, should-change). The worker reports before its function returns, so the deploy can have its result while the lock is still held. Tests that probe the lock at once after a deploy do so at `veto_test.exs:118` and `138`, `veto_deploy_test.exs:44`, `55` and `361`, and `cutover_paths_test.exs:279`; these are line numbers at `0bf37fbb`, and the files have moved since (seventh text, 2026-12-31). Where a worker ran, such a probe polls for the release; where none ran, it stays immediate.

The end and the cutoff are one pure function of *t0* and the settings; that the end is after the latest expiry and every sum a legal timer value, for any setting, one below zero and one above an hour among them, is tested on it. The wake-up is a real timer of the node; a test shortens the settings and does not replace it.

The comparison of a clock reading with an expiry is one pure function of two integers, which the VM's clause calls; equality is tested on it and through a stand-in with the `:now` seam.

The tests against the real gateway need the hooked binary (`cargo test --no-run` in `native/mjolnir_gateway`, then `MJOLNIR_REQUIRE_GATEWAY_BINARY=1`; FACT 27 and 28 of the campaign). Which tests those are is in the tasks.

## D12. Rehearsal, rollout and the way back

*(Fifth text, 2026-12-31; steer 29, 30; steer 17 of `DE` and steer 21 of `RL`: rewritten. The rules of a controller rollout are [`../archive/2026-12-31-add-registry-complete-load/rollout-plan.md`](../archive/2026-12-31-add-registry-complete-load/rollout-plan.md), "the plan", and bind here by reference. The earlier texts cited `DE`'s D6 for them and said `RL` and `DE` deploy in either order; both are superseded.)*

**From the plan, without restating:** the certificate-store precondition and its second read; the registry precondition; the hold; the base line; the deploy command; the table "After the deploy"; "The end of a test step"; the way back and when it is credited. Nothing is deployed before the plan is accepted.

**Order.** After `RL` and `DE` are deployed and recorded, as the plan's "Order" has it; never in place of either.

**This change's test step.** A routed redeploy of the owner's test app. Its assertions: the result has no `route` field, the journal has `previous VM <id> stopped`, and that VM is gone from `mj list`. Recorded: the test app's row as it then is.

**A registry line in the journal** is two things (fifth text, 2026-12-31; round 3 point 6). As history of the invocation it is a finding of the plan and stops the rollout, also after a restart of the registry alone has loaded completely. As a current state it makes a decision that reaches step 6 keep with `registry`; after such a restart it no longer does.

**The way back.** Nothing on disk changes shape: the counters and the request live in memory, and this change writes no row. So the way back is the retained release, by the plan. This change adds one thing before any restart of a controller that holds it, the way back included:

- **The quiet interval** (steer 30). The five settings of D5 are read from the running controller. The interval is the end plus the cleanup bound plus one second, computed from them: 31 s with the defaults. No deploy runs, and the interval has passed since the last one returned or was lost (sixth text, 2026-12-31: a worker now outlives a lost deploy; its kill is scheduled at the end). It lies after the last possible acceptance and after the scheduled end of every worker. It does not prove that a worker is dead, that its lock is free or that a VM has finished ending.
- **After the restart** (steer 29). A restart ends workers and keepers; a request already accepted goes on in the VM or is cut by the restart. Nothing is counted in the journal. The displacement records of the deploys made since this change went live, or since the last such look, are read (`Deploy.Runtime: replaced '<app>' service VM <id> with <new>`, `runtime.ex:545–552`), and each displaced VM is looked at itself: its process, its guest, its row and what routes to it, before any `mj kill`.

**The rehearsal.** The previous VM of the rehearsal is a stand-in process, as in the `RP` rehearsal: the test VM has no KVM. A stand-in is a process of the node, so each restart of the controller ends it, and it is registered again before the next line that needs it. (Fourth text, 2026-12-31; steer 23.) A redeploy there is `Mjolnir.Deploy.Runtime.start/4` called in the running release with stand-in operations (`RP` `rehearsal.md`, "The stand-in"). It returns the `Runtime` result, a map, and produces no line of the deploy API. The rehearsal therefore reads the sentence and the three fields on that map. The orchestrator's result and the API's last line are shown by TB7 with test doubles, not by the rehearsal. The lines are in the tasks.

## Answers to what the draft owed

"Review n" is `../archive/2026-12-31-add-gateway-serving-query/reviews/2026-12-29-advise-n.md`.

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
| Review 3, note 3: message and lock semantics | D5, the keeper and the deploy's own wait; D7, the classification; D3: never `VM.stop/1` |

## Unverified

Read from the code and the reviews, not run. No suite, build or host was used for this text.

Settled by round 1 from the OTP sources, and no longer open: that the lock of a dead holder is released, eventually (D5); that an accepted call and `GenServer.stop/3` reach the same `terminate/2` for a running VM, with a different moment of the answer (D4); that no production path enters `transact/1` again from inside it (D6); that an adoption after an accepted stop fails for that process (D1, C6); the places of V1 to V6 (D8). The reviewer read OTP 26 and 29, not the target OTP 27.

Still open:

- (Fourth text, 2026-12-31.) Which existing test fails on each mutant of D8 was not established; the builder's report does that. That every line outside Q1 to Q5 and W1 to W3 can stay as it is was read from the code, not built: the note carried in `ops`, the three functions handed to the worker, and no warning for an unused private function after Q3. D8 says what the builder does when it is not so.
- (Fifth text, 2026-12-31.) That signals from one process to another keep their order, the `DOWN` of a monitor set at the spawn among them, is OTP's documented behaviour; round 3 read it in the reference manual of OTP 29 and the sources of 26 and 29, not on the target OTP 27, and nothing was run. The same for: a link to a dead process ends the linking process, and a process that does not trap exits ends when a process it is linked to ends abnormally.
- Whether production has a registry file that is skipped at every start. (Third text, 2026-12-31.) `RL`'s rollout finds that out first; R0 here reads the journal again.
- (Sixth text, 2026-12-31.) That nothing in `lib` kills a process it did not start, and so no code of the controller breaks the premise of C6, was searched for, not proved: `Process.exit(` occurs in seven files of `lib` at `0bf37fbb`, each time on a process the caller started itself.
- That `Process.send_after/4` with `abs: true`, or its equivalent, gives the keeper and the deploy each one timer for an absolute time of the monotonic clock was not looked up on the target OTP 27; D5 needs only that. (Eighth text, 2026-12-31.) Two limits are meant: that of a relative wait, 4 294 967 295 ms, which the worker's own waits must respect, and the range of an absolute timer, which is another (the review read OTP 29, `erlang.erl:6222–6234`). One hour per setting keeps every relative wait and the longest cutoff offset, 14 402 000 ms, below the first; that this is inside the second was not looked up on OTP 27.
- That the last line of the deploy API's answer carries whatever the orchestrator's result holds was read at `api/router.ex:2982–2993` (`Map.put(r, :ok, true)`), not run.
- The inventory of D10 comes from searches for `stop_if`, the stand-ins and the sentence in `test/`, and from the review.
- The quiet interval of D12 before a switch is the end of D5 plus the cleanup bound plus one second; that nothing else of this change outlives a deploy's return but the keeper and its worker was reasoned, not run (fifth text, 2026-12-31). The unlinked writer of the journal line does outlive it (steer 43; code review 1); it has no lock and stops nothing.

## Answers to advise rounds 1 and 2

(Fifth text, 2026-12-31.) They stood here point by point and are in the fourth text, commit `ff02ff03`; round 3 found every point of round 2 answered. Where they name the guard's classification, table T1, the deploy's acceptance bound, the delay before an `unknown` or the per-call processes, steer 27 to 31 have since removed the subject.

## Answers to advise rounds 3 and 4

(Seventh text, 2026-12-31.) They stood here point by point and are in the sixth text, commit `7793f0b3`; round 5 found each of round 4's points answered but its points 2 and 3, which are points 3 and 4 below. Two readings reported with them stand as confirmed: `kept` includes a refusal (steer 33), and the `DOWN` of the VM's process frees the lock and the premise names the keeper (steer 36).

## Answers to advise round 5

`reviews/2026-12-31-advise-5.md`; steer 36 to 40. Read again before the answers: `deploy/registry.ex:93–95`; `api/adopt.ex:44–49`. What the review confirmed is not reopened.

**Must change**

1. *Out of scope, with the premise stated (steer 37).* D1, C6, "Its premises"; D9, limit 13; the spec's fold. Bug `mjolnir-08hs.35`. No mechanism.
2. *Taken (steer 40).* The spec's adoption scenario speaks of the second read; TB3 lets the outer read finish first and forces the mutant's timeout before its probe.
3. *Taken (steer 39).* D5, "The deploy's own wait": one wake-up armed at *t0*, one blocking receive that matches it, no computed duration. "The settings as used": one hour at most. M14 says "no return at the wake-up". The keeper's timer is under the same cap. TB4.
4. *Taken (steer 39).* D5, "By the cutoff", defined once; D7 and the spec use it, so a valid report found at the look counts, as TB4 has it. T3 chooses its word without regard to a check.
5. *Taken (steer 38).* D8, "The list is a floor"; M19 and three more of M14, with their tests in TB1 and TB2; tasks B5.

**Should change**

- *"Scheduled at the end": taken.* D12.
- *Line numbers at `0bf37fbb`: taken.* D8 and D11.

**A reading, reported.** Steer 39 speaks of every blocking receive, "cleanup included". This text leaves the deploy one blocking receive: it no longer kills at the end and waits, because that needed a second wake-up or a duration. The keeper kills at the end, the `DOWN` reaches the deploy's one receive, and the deploy's own kill is at its wake-up, for a worker the keeper did not end. The results of T3 are the same.

## Answers to advise round 6

`reviews/2026-12-31-advise-6.md`; steer 41 to 43. Each is the smallest edit; no section is rewritten. Read again: `vm.ex:506–513` at `0bf37fbb`.

1. *Taken.* Tasks TB4, first case, and B3. T3 already says it: row 2 needs the `DOWN`, row 4 has none.
2. *Taken.* The spec's scenario "The deploy runs late"; tasks TB4, the suspended deploy.
3. *Taken (steer 43).* D7, "The decision line"; Q4 in D8; M14; the spec's requirement of the return; tasks B4 and TB4.
4. *Taken.* D7, "The reference".
5. *Taken.* D5, "No call is cut short".
6. *Taken.* D1, C6: the inference is deleted; steer 37's exclusion stands.

*Should change: taken.* "Its premises" in D5 and D9; one snapshot of the settings and the clamp values in D5 and TB4; the two limits in "Unverified".
