# Design (provisional draft)

**PROVISIONAL. Not reviewed.** This is text moved out of revision 3 of [`add-gateway-serving-query`](../add-gateway-serving-query/design.md) (commit `47784ee3`) on 2026-12-29. D14 and D15 are as they stood there, word for word. They were written inside that change, so they refer to its other decisions. Read those references against commit `47784ee3`, not against the current text of that change:

- "D6, step 13" and "step 14" are the deploy's steps, copied below under "Context from revision 3".
- "D9" is the decision "The stop is decided on evidence taken in the step", copied below as well. The current D9 of the parent change is a different decision (one more question before the stop, which can only keep the VM).
- "D7" and "D16" are the client's checks of an answer and of who gave it. They stay in the parent change, and this change uses them through its `Serving` client. In the parent's current revision the client answers questions inside its own bounded process and hands on no host list, and a confirmed publication carries the body of a `config check`, as it does at `87eec25f`. D14's `latest`, which holds a "checked answer", was written before that.
- "Excluded" is the parent's list of what its claim does not cover.
- `S1` to `S6` are the sequences this draft was meant to close; the rows are copied below.
- Line numbers refer to commit `0b0029e3`, whose `lib/` is the same as at `87eec25f`.

The section "Owed from the reviews" at the end lists what three reviews found wrong or missing here. None of it is solved in this draft.

## D14. One decision point: the stop is a step of the reconciler, and sending it is the decision

The reconciler is the only process that starts a publication (`route_reconciler.ex:204–215`), and a publication is the only thing in the controller that changes the generated file. Today the stop is decided in the deploy's process, under a lock that excludes neither the reconciler's next worker nor another deploy (`vm_lock.ex:5–13`, `runtime.ex:578–616`). The reconciler replies to a waiting deploy and can start the next publication in the same turn (`route_reconciler.ex:217–238`). So between the last look at the gateway and the stop, the controller itself can change the table. This is true today on the inference path as well.

The decision moves into the reconciler. It is one step that the reconciler runs itself, and while it runs it starts no publication. It runs only when no publication is in flight.

**What is irreversible.** The stop is a termination request sent to the VM's process (`GenServer.stop`, `vm.ex:505–526`). Once sent it cannot be taken back: if the wait for it times out, the request stays in that process's mailbox and is acted on when the process is free again, for example after a snapshot (`vm.ex:1905–1907`). The round-2 reviewer reproduced this. So the decision is the *sending*, called dispatch here, and the step has three results, not two.

- **kept**: something failed before dispatch. Nothing was sent. The VM runs.
- **stopped**: the process was seen to end inside the wait.
- **unknown**: the request was sent and the process was not seen to end. It may end at any later time.

"Kept" and "unknown" give the deploy the same output as today, the line that names the previous VM and says it may still be running, which is true of both. A stop is never sent a second time, by anyone, for the same request.

**State.** The reconciler keeps `latest`: the result of the most recent publication that ended, which is either not confirmed, or confirmed with its path, instance, generation, publication id and checked answer. A reconciler that has just started has none.

**A request** is a message to one reconciler process, not to its name. The deploy looks the process up, monitors it, and sends the request with a fresh reference and with: the app, its domain, the new VM's address and port, the previous VM's id, the process it read that VM's state from and the address that process reported, the count and epoch of the displacement, and an expiry on the monotonic clock. The deploy then waits for a reply with that reference, for the end of that reconciler process, or for 45 seconds (`publish_timeout_ms`), whichever comes first. The end of the reconciler and the timeout both give the deploy the result "pending" with the previous VM named, at once and without an exit: the deploy does not crash when the reconciler does. A reconciler that starts afterwards has an empty mailbox and has never heard of the request, so a request can be acted on by one incarnation only. The expiry is set 16 seconds before the deploy stops waiting, which is the bound of one step (below), so a step that starts can report while its caller still listens. There is no message that withdraws a request; expiry does that work.

**When requests run.** A request that arrives while no publication is in flight runs at once. One that arrives during a publication waits in the reconciler's state. When a publication ends, the reconciler takes the requests that are waiting at that moment, a finite set, and runs them one after another; then it starts the publication that is queued, if one is (`again`). Requests that arrive during that batch wait for the next opportunity. Before each step the reconciler checks that the caller is alive and that the expiry has not passed. A request that fails either check is never started; an expired one is answered "kept".

**The step.**

1. `latest` is not a confirmed publication: kept. Earlier work is unresolved, and the gateway may be about to load a file nobody has confirmed.
2. Take the lock on the previous VM, trying for at most one second by an explicit loop of single attempts (`:global.set_lock` with no retries; today's `:global.trans/3` waits without limit, `vm_lock.ex:10–13`). Not obtained: kept. The reconciler holds the lock to the end of the step, so an adoption of that VM cannot write between the count and the dispatch, whatever happens to the deploy's process.
3. The process registered for the previous VM must still be the one the deploy read. Otherwise kept.
4. **The files.** Run one `config check` over the files on disk, with a limit of two seconds. It must succeed, every host entry in it must be complete, and no route declaration in it may point to the previous VM's address, judged as the earlier controller judges a check (`runtime.ex:685–701`: a backend that cannot be read counts as pointing). Otherwise kept.
5. **What is served.** On the path of `latest`:
   - `socket` or `unchanged`: ask the gateway (D7, D16), again every 100 ms for at most one second in all, until an answer shows it at rest. That answer must come from the instance of `latest`, with a generation not lower and its most recent attempt applied. In it the domain must be served alone at the new VM's address and port, and no route declaration may point to the previous VM's address.
   - `inference`: read `applied-config` again. It must equal the digest of the check of step 4, and the generated file must still carry the publication id of `latest`. In the body of that check the domain must be served at the new VM's address and port by every route declaration of the name.
   Otherwise kept.
6. Read the registry count and epoch of the previous VM, last, with a limit of two seconds. They must equal those of the displacement. Otherwise kept.
7. **Dispatch.** Send the stop to that one process.
8. Wait for the process to end, at most `:vm_stop_timeout_ms`. Ended: stopped. Not ended: unknown.

The reconciler releases the lock and answers. Any result but "stopped" names its reason in the controller log.

Why step 4 is on both paths, and why it comes before step 5, is in D9. Step 4 is also the one place where the socket path reads backend text: it judges a `config check` body with the earlier controller's own function. It cannot be the gateway's parsed values, because the gateway has not loaded those files.

**What the step guarantees, and up to where.** From the check of the files in step 4 to the dispatch in step 7, no publication of the controller starts and none is in flight. A publication that is asked for in that time waits and runs afterwards. That is the whole of the exclusion: it ends at dispatch. After an "unknown" result the reconciler goes on, the next publication may run, and the VM may still stop later; D14 does not claim that such a VM is not routed again in between, only that this request never stops it twice and that nothing was sent before every check had passed. What can change the gateway's table between step 4 and step 7 without the controller is a file saved in that time by someone else (see "Excluded").

**If the reconciler dies.** Before dispatch: nothing was sent, the VM runs, the deploy reports pending. After dispatch: the request is in the VM's mailbox, the lock is gone with the process that held it, the deploy reports pending, which is the "unknown" case, and nobody sends the stop again. A publication that was queued in the dead process is lost with it; the new reconciler renders once when it starts (`route_reconciler.ex:125–126`). Requests for a stop made to the new one are kept until it has confirmed a publication.

**How long the reconciler is held by one step:** one second for the lock, two for the check, one for the gateway, two for the registry, and the wait for the stop, which for a VM that has just answered a state request is normally well under a second and is bounded by ten. Sixteen seconds at most. The state request itself, the call that can take ten seconds on a wedged VM, stays in the deploy's process (D6, step 13) so that it never holds publications. Several slow stops in one batch can use up the 45 seconds of the later ones; those expire and are kept.

Two consequences, stated so nobody is surprised by them.

- A deploy whose route was changed again before its stop step keeps its previous VM. Example: B replaces A and is confirmed; C replaces B, and C's publication is already running when B asks. B's step runs after C's publication and finds the domain at C, not at B, so A is kept and named, and C's own step stops B. When C's publication is only queued, B's step runs first and stops A. Nothing later stops a kept VM by itself (bead `mjolnir-migo`).
- A deploy that asks before the reconciler has confirmed any publication, for example in the seconds after a controller restart, waits for the publication in flight or is kept.

*Rejected: an authorisation that the reconciler hands to the deploy and cancels when a publication starts.* The deploy would still stop the VM in its own process, a moment after the reconciler said yes, and the next publication could start in that moment unless the reconciler waited for the deploy to report back. That is a lock held across two processes, with a timeout that decides who is right.
*Rejected: a second lock taken by the worker and by the deploy.* It adds an ordering between two locks, and the reconciler already is the one place where publications begin.
*Rejected: keeping the VM whenever a publication is in flight.* A deploy starts a VM, the VM's events ask for a render, and so a second publication is often in flight when the first one's deploy comes to its stop. Nearly every deploy would keep its previous VM.
*Rejected: running the whole of today's `VM.stop_if` in the reconciler.* It begins with the state request, and a wedged VM would hold every publication for ten seconds.
*Rejected: a stop that the VM accepts first and that can be cancelled or expires.* It would make "kept" true after a timeout. It is a new protocol inside every VM process, for a case that today has the same outcome and the same output.
*Rejected: a synchronous call to the reconciler's name.* When the reconciler dies, such a call exits in the caller and would take the deploy down with it; and a call that reaches the name after a restart would be answered by a process that never saw the publication.
*Rejected: a message that withdraws a request.* It can sit in the mailbox behind the batch it was meant to stop. An expiry needs no message.

## D15. A domain edit changes the row as it is, for whoever may change it then

The cutover rule forbids stopping a VM that any app entry named after the replacement. The deploy learns of such an entry from a count that the registry raises on every write naming a VM (`deploy/registry.ex:147–163`, `249–254`), and the count is read last. An adoption takes the VM lock before it reads and writes (`api/adopt.ex:48–71`). Setting or removing an app's domain does not: it reads the row, and later writes back a complete row built from what it read, the VM id included (`api/domains.ex:84–90`, `126–133`, `257–270`). A domain edit that read the row before a deploy and writes after the deploy's last count read puts the displaced VM's id back into the registry, raises its count too late, and the next render routes the domain to a VM that is being stopped.

The registry gains one operation, `Registry.set_domain(app, domain_or_nil, action, actor)`. It runs inside the registry process, on the row as it is at that moment, and does two things in that order.

1. *Is this actor allowed, now?* It applies the existing policy, `Mjolnir.Policy.App.authorize(action, actor, row)` with the action `:set_domain` or `:remove_domain` (`policy/app.ex:51–76`), to that row. The policy is the same function the request was authorised with, so the two spellings of one owner still match (`Owner.same?`), the operator on the unix socket is still allowed, and a row without an owner is still closed to users. A refusal, and a row that no longer exists, both return `not_found`, which the API turns into the same 404 it gives for an app the caller may not see (`api/authz.ex:109–135`).
2. *The write.* It replaces the domain and the time of the update, keeps every other field, the VM id among them, writes the row and raises the count of the VM that row names.

`Domains.set_domain` and `Domains.remove_domain` take the actor and call this in place of their read and write. The router passes the user it authorised (`api/router.ex:1722–1725`, `1770–1771`; these are the only two callers). Their validation and their other errors are unchanged, and the row they read first is used only to say `not_found` early.

Why the actor is needed. The router authorises against a row and then discards it. With the edit applied to the current row, the row that is changed can be one the caller could no longer touch: an operator's forced adoption stamps a new owner (`api/adopt.ex:57–66`). Checking in the registry, on the row being written, closes that.

So a domain edit can never name a VM that the row no longer names, and never changes a row its caller may not change at that moment.

What D15 does not establish. Revision 2 said here that the other writers of the registry cannot name a displaced VM, because a deploy names a VM it has just created. That is wrong, and the round-2 review gave the sequence: a deploy creates its VM and commits its row later (`runtime.ex:235–244`, `498–509`); in between, an operator can force-adopt that VM into another app, a deploy of that other app can displace it, and the first deploy's commit then names a displaced VM after the count was read. Closing it means making every write that introduces a VM exclude the stop, or making a VM that has not been committed impossible to adopt. That is not done here. It is a stated limit under "Excluded", owned by bead `mjolnir-k9rm`.

What the row's `url` means after an edit. The edit keeps the URL the row has. For a Linux app that is the ticket URL and does not depend on the domain. For a microkernel app a deploy stores `https://<domain>` when it has a domain (`runtime.ex:256–276`, `registry.ex:234–247`), so after the domain is changed or removed the row still shows the URL of the deployment, beside the new domain in listings (`api/domains.ex:167–174`). That is today's behaviour and is kept: `url` is the URL at the time of the deploy.

One more thing this repairs, read from the code and confirmed by the round-2 reviewer: the row that a domain edit writes today is built from seven fields (`domains.ex:260–271`), and `Registry.put` takes every other field from what it is given (`registry.ex:211–236`), so a domain edit erases `guest_kind`, `guest_pin`, `image_digest` and `image_path` of the app. With the new operation they stay.

*Rejected: a version on the row, and refusing a write that carries an old one.* It works, but every caller then needs a retry, and the only stale writer is this one, which has no reason to carry a row at all.
*Rejected: taking the VM lock in the domain edit.* The lock names a VM, and the edit would have to read the row to learn which, which is the race again.
*Rejected: passing a function for the registry to call.* The registry would run caller code in its own process. The policy is one pure function; naming the action and the actor is enough.

## Context from revision 3

Copied from the parent change at `47784ee3` so that D14 and D15 can be read. These are not decisions of this draft.

### The sequences

| | Sequence | Earlier controller | This change | Decision | Test |
|---|---|---|---|---|---|
| S1 | B replaced A and is confirmed. A later publication of the controller (for C) is running when B's stop is decided. | Stops A on B's body, which is no longer what is served. | The stop waits for that publication and is decided on evidence taken in the step. | D14 | C5d |
| S2 | A domain edit read the app's row before a deploy and writes after the deploy's last look at the registry. | Writes the displaced VM back; the VM is stopped while named and routed again. | The edit changes the row as it is. | D15 | C5e |
| S3 | A file that routes another name to the previous VM was saved without a signal. After the confirmation a reload that nobody asked for on purpose, a certificate install, loads it before the stop. | Stops A on the confirmation's body. | The step's check of the files on disk finds the route. A is kept. | D14, step 4 | C5d |
| S4 | The same file, saved before the stop is decided and loaded by a reload that begins just after the gateway was asked. | Stops A when the file was saved after its own check. | Kept when the file was saved before the step's check. | D14, steps 4 and 5 | C5d |
| S5 | On the inference path, a reload after the confirmation changes what is live. | Never reads the marker again. | The step reads the marker again and compares it with a check made in the step. | D14, step 5 | C5d |
| S6 | An app changed owner between the authorisation of a domain edit and its write. | The former owner's edit is applied. | The policy is applied to the row as it is; the edit is refused as not found. | D15 | C5e |

S7 and S8 of that table are about confirmation and the unchanged pass. They stay in the parent change.

### The deploy's steps (from D6)

The deploy, after its registry write:

10. Wait for a publication that started after the write, within the caller's limit. *(as today)* Not confirmed, or the domain is among the names left out: keep the previous VM. These are two different results of the publication and one result of the deploy. A publication can be confirmed and leave a name out; the deploy of that name is then pending.
11. In the publication's answer the domain must be served alone at the new VM's address and port. Otherwise keep. *(as today, on the answer)*
12. No previous VM, or it is the new one: done. A reference to the previous VM existed at the write: keep. *(as today)*
13. Read the state of the previous VM's process for its address *(as today; this can take up to ten seconds and happens in the deploy's process)*. In the publication's answer no route declaration may point to that address. Otherwise keep. *(as today, on the answer. With step 11 these are the earlier controller's two checks of the publication's own body; they stay so that nothing it refused is accepted here.)*
14. Ask the reconciler to stop the previous VM (D14). The reconciler decides and sends the stop in one step, on evidence taken in that step (D9). The reply is "stopped", "kept" or "unknown". For anything but "stopped" the deploy reports the previous VM by name as possibly still running, as it does today.

### D9. The stop is decided on evidence taken in the step

A confirmation is a statement about one instant. Today it is produced in the reconciler's worker, sent to the reconciler, sent to the deploy's process, and used after the deploy has taken a lock and waited for the previous VM to report its state, a call that may take up to ten seconds. Four of the findings of the controller rounds are about that distance: a confirmation finished after the deadline, the clock read before the last scan, a reply delivered late by a busy mailbox, and what the fresh check could no longer see. The present answer is deadline accounting: every late path must end unconfirmed.

Here the evidence for a stop is taken inside the stop step of D14, immediately before the stop is sent, and it has two parts on both paths.

- *What the files on disk would load.* One `config check` over the files, run in the step. No route in it may point to the previous VM.
- *What the gateway serves.* On the socket path the gateway is asked in the step and must answer at rest. On the inference path the marker is read again in the step and must equal the digest of that same check.

The publication's answer still has a job. It establishes that a load that began after the rename is live, and the step requires an answer from the same instance with a generation not lower. The deploy also still checks its own publication's body as the earlier controller does (D6, steps 11 and 13), so that nothing the earlier controller refused is accepted.

The disk part answers round 2 of the review. Asking the gateway shows what is live at one instant; a reload that begins a moment later reads the files, and the certificate reconciler signals such reloads on its own (`lib/mjolnir/gateway/certs.ex:942–948`). With the check of the files taken first and the gateway asked second, at rest: every reload that ended before the question is in the answer; a reload in flight makes the answer unusable; and every reload that begins after the question reads the files after the check. So a route to the previous VM can become live after the step only from a file that was saved after the step's check. That is the stated exclusion, and it needs someone outside the controller: the controller's two writers of gateway configuration are the route worker, which cannot run during the step (D14), and the certificate reconciler, which edits `[[cert]]` and `[[domain]]` blocks of the base file and writes no route (`certs.ex:27–31`).

The deadline then bounds how long anyone waits, and nothing else.

*Rejected: asking the gateway only.* That is revision 2. It accepts an answer with a reload in flight and misses a file that is saved and not yet loaded.
*Rejected: requiring that the whole list of declarations on disk equals the live one.* The review offered it. It would keep a previous VM for any unrelated edit an operator has saved and not applied. The stop needs to know one thing about the files, whether they route anything to that VM.
*Rejected: using the body of the latest publication on the inference path.* That is revision 2 as well. The body is as old as the publication, and a reload since then is not in it.

## Owed from the reviews

In substance, with the place in the review. "Round 3" is `../add-gateway-serving-query/reviews/2026-12-29-advise-3.md`, "round 2" is `2026-12-29-advise-2.md` beside it. Nothing here is answered.

**Round 3, must-fix items 1 to 4.**

1. *The final check of the registered process is missing, and the step changes which body the earlier conditions judge.* The deployed code compares the registered process once more after its decision callback, immediately before it sends the stop (`lib/mjolnir/vm.ex:518`). D14 checks the process in step 3 and then does up to five more seconds of work; with `VMRegistry` restarted in that time while the old process lives, D14 sends to a process that is no longer registered. The step must compare again after the count, immediately before sending, on both paths; require that the state read showed a running VM and a normalised address; and say why a state read taken before queueing and before the lock is still valid at dispatch, or read it again under exclusion. The same item: on the socket path the draft judged "no route to the previous VM" on the gateway's typed answer where the deployed code judges the publication's own check body, which drops conservative keeps (an unrelated route to port 0, an IPv6 scope). The parent change has returned those conditions to the check body; a design here must not move them again without saying so. The existing test of replacement during the read (`cutover_test.exs:915–980`) does not cover replacement during the step.
2. *The controller can restore a route after the step's check of the files.* D9 and D14 claim that only someone outside the controller can save a route to the previous VM after step 4. A certificate edit reads the whole base file and can write it back much later (`lib/mjolnir/gateway/certs.ex:115–128`, `321–349`, `387–402`, `435–444`, `473–478`, `649–664`, `942–948`); neither the route worker nor the stop takes the lock of `lib/mjolnir/gateway/base_file.ex:5–14`. Schedule: B confirmed; `J → A` put into the base without a signal; a certificate install paused after its read; the clean base restored before the step; the install resumes after the step's answer, writes the older base and reloads; A is stopped while routed. Owed: serialise base-file replacement with the check through dispatch, with bounded contention and a defined lock order, or invalidate the decision on such a write, and test the real read, modify and write. This writer disappears with `mjolnir-08hs.8`. Separately, the inference path has no observation at rest: a reload holding `J → A` at `reload:built`, the confirmed files restored before the step, released after the marker read, leaves the old marker matching (`src/main.rs:1886–1899`, `src/publish.rs:131–146`). Narrow what D9, D14 and S5 affirm to the mismatch that is actually sampled and to files that persist, or add a barrier for inference.
3. *Whose confirmation path and marker govern a delayed stop is undecided.* B confirmed by socket, its stop delayed, a successor confirms the same target by inference during a gateway restart, the socket stays absent: D14 uses the successor's marker and can stop, while the rule "one path per publication" would keep. With the paths reversed the step asks a socket that the original publication was forbidden to use. The request carries neither the original path nor its generation. Decide: a change of path keeps, or the step belongs to `latest` alone with its own trust assumptions; align the no-fallback rule and the tests; run both transitions with unchanged targets, also with a new reconciler that has confirmed again. Within inference: a certificate-only change advances the marker and the digest on disk together without changing the generated id; the draft's spec says keep ("has changed") and D14 step 5 allows the stop ("equals"). Choose "changed since the confirmation" or "mismatch at the check" and test the difference.
4. *The sixteen-second bound and the expiry rest on operations that have no bound.* `:global.set_lock` uses `gen_server:multi_call/3` with no timeout even for one attempt and for the release; the check collector adds 500 ms before decoding (`lib/mjolnir/gateway/config.ex:424`, `431–464`); the marker read and the read of the generated id on the inference path have no limit (`lib/mjolnir/gateway/publisher.ex:241–253`, `386–391`). A step started just before its expiry, with one of these stalled past the caller's timeout, can still dispatch after the deploy has reported pending, and holds publications past sixteen seconds. Owed: an enforceable overall deadline that covers acquisition, evidence, cleanup and a capped wait for the stop; who owns the lock and the dispatch when slow work is isolated; how late work is prevented from sending; that a timeout after dispatch stays "unknown"; tests with a stalled primitive, a stalled marker read, and recovery of the queued publication.

**Round 2, must-fix items 1 to 4.**

1. *Serialising route workers does not serialise every reload the controller causes.* The certificate reconciler signals reloads on its own (`certs.ex:942–948`). The draft answers with the check of the files inside the step, before the gateway is asked; round 3 item 2 shows that this is not enough for the base file.
2. *"Keep" cannot be promised for every failed stop.* A stop whose wait times out stays in the VM's mailbox (`lib/mjolnir/vm.ex:505–526`, `1905–1907`). The draft answers with dispatch as the decision and the results kept, stopped and unknown, never replayed; round 3 item 4 shows the time bound under it is unsupported.
3. *A deploy can write an already displaced VM after the count was read* (a VM adopted by an operator before its deploy committed). Decided as a limit for the parent change; bead `mjolnir-k9rm`. A design that claims exclusion here has to say whether it takes that bead in or leaves it out.
4. *A domain edit applied to the current row must be authorised on that row.* The draft's D15 carries the action and the actor and applies `Mjolnir.Policy.App.authorize/3` inside the registry; round 3 found this sound, with these conditions to keep: restrict the action to the two domain operations, require a present row also for the operator, persist before changing ETS and the count, keep the concealed 404.

**Round 3, "Builder must watch", the parts that concern this draft.**

- *Wording (note 1).* The scenario for S2 in the spec delta says the previous VM is kept. With D15 the edit after the count changes the row that names B, so there is no reason to keep A; task C5e expects A stopped. Replace that keep with the invariant "the row is changed as it is". Where the spec says no file is written and no reload signalled during the step, it means no *route publication*; certificate reloads still happen.
- *Tests of the step that cannot be reached or do not discriminate (note 2).* Keep the dirty-disk case and assert an early return without a socket request or a count read. Busy case: a reload has read `J → A`, the disk is cleaned before the step, the reload is held. Live-only veto: load `J`, remove it from disk without a signal. Clean reload after the answer: dispatch is verified. Disk-only veto: no dispatch although the live table is clean. Removing the check of the files must fail that case; removing the at-rest check must fail the busy case. In the test of the waiting set, inject a shorter expiry or advance the clock: four three-second steps and a ten-second publication do not use up 29 seconds.
- *Message and lock semantics (note 3).* Resolve the reconciler once, monitor that process, handle a missing process at once, match the reference and the `DOWN`, demonitor with flush, discard late replies, never retry by name. The expiry is a cutoff for starting. The loss of a reply alone cannot tell "kept" from "unknown". A VM process that ends by itself does not mean this request stopped it. Keep the existing pending line (`lib/mjolnir/deploy/runtime.ex:706–730`, `781–789`). Use the canonical lock key and release on every return. Keep the VM helper free of the force-kill fallback of `lib/mjolnir/vm.ex:470–495`. Adapt every pattern that matches a publication result (`lib/mjolnir/gateway/route_reconciler.ex:224–229`, `247–258`, `272–299`).
- *Hostile input through use (note 6).* Expired waiters and a worker that timed out, in the reconciler's waiting set. If the reconciler ever again hands an answer to several callers, measure the callers' decoding and not only the shared binary.

**From the parent change's history.**

- The parent's veto (its current D9) asks the gateway once just before the stop and keeps on any doubt. Its answer can be superseded right after it is read. Closing that is this change's job.
- The four guest fields that a domain edit erases today (`lib/mjolnir/api/domains.ex:260–271`, `lib/mjolnir/deploy/registry.ex:211–236`) are repaired by D15 as a side effect. If D15 does not survive review, that defect needs its own fix.
