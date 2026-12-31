# serialised-vm-stop (delta)

Second text after its review, 2026-12-31. The rules, their order, their numbers and their reasons are in [`design.md`](../../design.md); a requirement here names the decision it comes from and does not restate it. The requirement about a domain edit is in `add-domain-edit-on-current-row` (capability `app-domain-edit`). Third text, 2026-12-31 (steer 15): the requirement "A registry that did not load completely stops no routed previous VM" moved to `add-registry-complete-load` (capability `registry-complete-load`); one scenario here names the word for it. Fifth text, 2026-12-31 (advise round 3, steer 26 to 32): the delta promises the four things of design, "What this change promises", and a SHALL stands only where one of them needs it; what the earlier texts required of a guarding process, of the journal line and of the moment a deciding process ends is description in the design or is gone. Fourth text, 2026-12-31 (advise round 2, steer 19 to 22): the fold covers every inherited stop scenario; the death and lock scenarios are scoped; `stopped` carries no word; the deploy holds a bound itself; the decision line has one writer. Sixth text, 2026-12-31 (advise round 4, steer 33 to 35): the lock is held while a request can be accepted; the deploy has one cutoff; the scenarios of loss are scoped to what the deploy observed by it. Seventh text, 2026-12-31 (advise round 5, steer 37 to 40): the deploy returns at one wake-up; "by the cutoff" is defined in design D5; a registry write that commits after its lock is excluded.

**Rebased at the fold.** Sentences of requirements that are still pending in other changes are changed by this one. They are edited where they then stand, not here. The requirement "A stop needs every condition the earlier controller needed" stands today in the delta of `remove-elixir-gateway-parser` (its line 21) and in the delta of `add-gateway-serving-query` (its line 343).

- In that requirement, "in the deploy's process and under the same lock" becomes "in a process the deploy starts for that decision, under the same lock" (D3).
- (Second text, 2026-12-31; round 1 point 7.) In that requirement, both clauses that say what may differ from the controller of `87eec25f` gain the same addition. "three things SHALL differ from that controller and nothing else" becomes "three things SHALL differ from that controller, and besides them only what design D3 to D7 of `add-serialised-vm-stop` and the requirement of `registry-complete-load` add" (third text, 2026-12-31: the second text said "design D1 and D3 to D7", when the load rule was D1's). "with the setting `off`, and whenever a publication is confirmed by inference, only the third SHALL differ" becomes "… only the third and those additions SHALL differ". What stays as it is there: the conditions are evaluated on the body of the publication's own check, which is not read again, and nothing is asked of the gateway when the publication was confirmed by inference or the setting is `off`. Where that requirement or its scenarios promise that a previous VM is stopped, the promise is now subject to the conditions this change adds.
- Its "Excluded" paragraph loses the older base file and the stop that takes effect later, which this change closes; it loses "a later publication of the controller that changes what is served while a stop is decided", which design D1 shows to stop no routed VM on a registry that loaded completely (the requirement of `registry-complete-load`) and under the premises that design D1 states, about addresses and about a write made under the lock (seventh text, 2026-12-31; steer 37); it gains, as excluded, a render that gives another VM the previous VM's address by the allocator's fallback (bug `mjolnir-08hs.34`; fifth text, 2026-12-31; steer 26); it gains the limits 7 to 9 of design D9; and it keeps the rest with the owners of D9. The domain edit is struck there by `add-domain-edit-on-current-row`.
- `gateway-serving-query`, "One more look before the stop can only keep the VM" (line 370 of that delta): "with the result it gives today for a route that is not confirmed" becomes "with the result of design D7 of `add-serialised-vm-stop`".
- (Fourth text, 2026-12-31; steer 21.) **Every inherited scenario that ends in a stop**, under whatever requirement it stands, not only those of the requirement named above. In the delta of `add-gateway-serving-query`: "Nothing changed" (lines 372–375), "A route to the previous VM is live just before the stop" (377–382, its last line on the setting `off`), "A publication confirmed by inference" (414–417), "Nothing changed, and a deploy waits" (446–451) and "The socket appears after inference was chosen" (500–504). In the delta of `remove-elixir-gateway-parser`: "The registered process changes just before the stop" (35–39). And any other scenario of those two deltas that promises a stop. In each:
  - "A is stopped" and "stops A" become "A is stopped when the conditions that design D3 to D7 of `add-serialised-vm-stop` and the requirement of `registry-complete-load` add hold as well";
  - "the stop is decided as before this change" becomes "the stop is decided without a question to the gateway, on the body of the publication's own check, and by design D3 to D7 of `add-serialised-vm-stop` and the requirement of `registry-complete-load`". Nothing is asked of the gateway on inference, also when a socket has appeared since;
  - in the parser change's requirement, "the registered process compared immediately before the stop is sent" becomes "the registered process compared at step 7 of design D3 of `add-serialised-vm-stop`, after which the stop goes to that process and to no other"; and in its scenario "WHEN the deploy comes to send the stop" becomes "WHEN the decision looks the previous VM's process up for the last time". A loss after that lookup is limit 7 of design D9.

## ADDED Requirements

### Requirement: The stop of a previous VM is decided in one place and in one order
For a routed deploy that displaced a distinct VM, the controller SHALL decide the stop of that VM in one process started for that decision, under that VM's lock, and SHALL evaluate the conditions in the order of design D3, on the inputs design D3 names: the VM the successful registry write displaced, the domain and port that write stored, and the body of the publication's own check. It SHALL take that VM's lock before it reads anything of the VM. It SHALL send a stop only when every one of them holds, and only to the one process whose state it read, which it SHALL NOT look up again for the send (fourth text, 2026-12-31). It SHALL send at most one stop request per decision, SHALL NOT send again after an uncertain result, and SHALL NOT use the stop that kills the hypervisor by id. Once it has sent, it SHALL hold that VM's lock until the VM has answered the request, the VM's process is seen to have ended, or the request's expiry has passed, and nothing of the decision SHALL end the deciding process before the end of design D5, which lies after every expiry (sixth text, 2026-12-31; steer 34; on the premise of design D1, C6). (Fifth text, 2026-12-31: that no publication waits behind a decision is how design D1 builds it, and is no requirement.)

Each observation holds for the step of design D3 that made it: a change after that step is not seen by that decision (design D9, limit 7).

Not covered, each with its owner in design D9: a VM that an operator adopts before the deploy that created it has committed; a render that gives another VM the previous VM's address by the allocator's fallback; a deciding process killed from outside the decision between its send and the VM's answer (sixth text, 2026-12-31); a registry write that times out and commits after its lock is released (bug `mjolnir-08hs.35`; seventh text, 2026-12-31); a kept VM, which nothing stops later; a reload in flight when the publication was confirmed by inference; a file saved by someone outside the controller after the publication's check; the health of the new VM; an app without a routed domain.

#### Scenario: A clean stop
- GIVEN a redeploy that replaced VM A with VM B, confirmed, with nothing else changed
- WHEN the deploy comes to its decision
- THEN the conditions are read in the order of design D3, the registry count after the gateway's answer and the registered process after the count
- AND A is stopped

#### Scenario: Each condition alone
- GIVEN the same redeploy, and one condition of design D3 that does not hold
- WHEN the decision runs
- THEN no stop is sent by this decision (fourth text, 2026-12-31: this said "and A runs", which a decision about a VM that is not running cannot promise)
- AND when the deciding process's report is observed by the deploy by the cutoff of design D5, the word is that of the first condition that failed, in the order of design D7 (sixth text, 2026-12-31)

#### Scenario: An adoption waits while a request can be accepted
- GIVEN (sixth text, 2026-12-31) a decision that has sent its request to a previous VM that has not yet taken it, and an adoption of that VM waiting for its lock
- WHEN the expiry has not passed, whether or not the deploy still lives
- THEN the adoption has not begun its second read of the VM, the one it makes under the lock, and has written no row (seventh text, 2026-12-31: every adoption has read the VM once before it waits)
- AND when the VM then accepts, the adoption fails

#### Scenario: The previous VM is the one the write displaced
- GIVEN a deploy that read the app's row naming VM X, and whose registry write then displaced VM A
- WHEN the deploy decides
- THEN the decision is about A, with the domain the write stored, and nothing is sent to X

#### Scenario: A successor swaps during the decision
- GIVEN B replaced A and is confirmed, and C replaces B and is served after the gateway answered B's decision and before that decision reads the registry
- WHEN B's decision ends
- THEN A is stopped, no registry row names A, and the name is served at C

#### Scenario: The registered process is lost before the last lookup
- GIVEN a decision that has read A's state and the registry count
- WHEN the VM registry is restarted before the decision looks A's process up for the last time, and A's old process lives on
- THEN nothing is sent to that process

### Requirement: A stop request expires
A stop request of a decision SHALL carry an expiry. The VM SHALL act on it only when its own reading of the clock, taken when it takes the request from its mailbox, is no later than that expiry, and it is running; a reading equal to the expiry SHALL count as in time. Otherwise it SHALL answer that it refused and SHALL go on running. When it acts, it answers that it accepted before it begins to stop, and then ends normally (fifth text, 2026-12-31: a description, design D4). The expiry SHALL be computed from the same reading of the clock that allowed the decision. (Design D4, D5.)

#### Scenario: The VM is busy past the expiry
- GIVEN a previous VM that answers its state read and then is busy in a long call
- WHEN a stop request is sent and the VM becomes free after the expiry
- THEN the VM refuses the request and keeps running
- AND no second request is sent

#### Scenario: The VM is free in time
- GIVEN the same VM, free before the expiry
- WHEN it takes the request
- THEN it answers that it accepted, and stops once

#### Scenario: Exactly at the expiry
- GIVEN a request whose expiry equals the VM's reading of the clock
- WHEN the VM takes it
- THEN it accepts
- AND with a reading one millisecond later it refuses

#### Scenario: The sender stalls after the clock was read
- GIVEN a decision that has read the clock for its send and is then held past the expiry
- WHEN the request arrives
- THEN the VM refuses it

#### Scenario: The sender stalls inside the accept window
- GIVEN a decision that has read the clock for its send shortly before the decide limit, and is then held until after that limit and before the expiry
- WHEN the request arrives
- THEN the VM accepts it

### Requirement: A decision is bounded, and the deploy returns
No stop request of a decision SHALL be accepted by the VM later than the expiry of design D5, which lies within the bounds design D5 gives from the start of the decision and from its evidence. A decision that reads the clock at or after the decide limit, or on evidence older than the window of design D5, SHALL send nothing. No stalled lock, read or call SHALL extend the expiry. The deploy SHALL arm one wake-up for the cutoff at the start of a decision, SHALL match it in every wait of the decision, and SHALL return when it handles it, if not before, whatever became of the deciding process; it SHALL then report by the next requirement. No clock time of the return is promised (seventh text, 2026-12-31; steer 39). It SHALL NOT wait for its journal line to be written (eighth text, 2026-12-31; steer 43). (Fifth text, 2026-12-31; steer 27, 30: when the deciding process ends and when its lock is free are not promised; design D5 says what is scheduled.)

#### Scenario: The lock is held by someone else
- GIVEN another process holds the previous VM's lock for longer than the cutoff
- WHEN the deploy handles its wake-up, or the end of the deciding process before it
- THEN the deploy returns, and nothing was sent

#### Scenario: The decision is late
- GIVEN a decision whose reads together take longer than the decide limit
- WHEN it reads the clock for its send
- THEN it sends nothing
- AND when its report is observed by the cutoff, the previous VM is reported as kept (sixth text, 2026-12-31)

#### Scenario: The deploy runs late
- GIVEN (eighth text, 2026-12-31) a deploy that does not run from before the cutoff until its wake-up lies in its mailbox
- WHEN it runs again
- THEN it returns without a further wait
- AND a valid report that reached it after the wake-up and before it ran is counted

#### Scenario: The release of the lock stalls
- GIVEN a decision that has reported and whose release of the lock does not return
- WHEN the deploy has its report
- THEN the deploy returns without waiting

### Requirement: A base-file edit in flight keeps the previous VM
The controller SHALL count its edits of the base gateway configuration when they begin and when they end. A deploy SHALL note the counts immediately before it asks for its publication, and its decision SHALL send a stop only when no edit was in flight at the note and none has begun between the note and the decision's own read of the counts, whether or not it has ended by then. Both reads SHALL be of the same counters. This SHALL hold however the publication was confirmed and under every value of the serving setting. (Design D6.)

#### Scenario: An install that read the base file before the deploy's check
- GIVEN a route from another name to VM A's address in the base file, and a certificate install that has read the file
- AND the route is then removed from the file, and a deploy that replaced A with B is confirmed
- WHEN the deploy decides while the install has not finished
- THEN A is kept
- AND when the install writes the older file back and reloads, A still runs

#### Scenario: An install that begins and ends between the two reads
- GIVEN no edit in flight when the deploy notes the counts
- AND an install that then reads a base file with a route to A, and finishes after the gateway answered the decision and before the decision reads the counts
- WHEN the decision reads the counts
- THEN A is kept, and nothing is sent

#### Scenario: An edit in flight at the note that has ended
- GIVEN an edit in flight when the deploy notes the counts, which ends before the decision reads them
- WHEN the decision reads the counts
- THEN A is kept

#### Scenario: An edit that began after the decision read the counts
- GIVEN a confirmed redeploy whose decision has compared the counts
- WHEN a certificate install begins
- THEN A is stopped, and the file the install writes has no route to A

#### Scenario: No counts
- GIVEN a controller in which the counts do not exist
- WHEN a deploy decides
- THEN the previous VM is kept

### Requirement: A cutover that displaced a VM ends as stopped, kept or unknown, and the deployer is told which
The cutover of a routed deploy that displaced a distinct VM SHALL end in exactly one of the three results of design D7, decided by the deploy from what it observed. A previous VM SHALL be reported as stopped only when it accepted the request and its process was then seen to end normally. It SHALL be reported as kept only when the deploy knows that no request of this decision was sent, or that the VM refused it. Every other case SHALL be unknown. A result other than stopped SHALL name the previous VM with the fields and the sentence of design D7 and one word from its closed list, that of the row of design D7's tables that won; stopped carries none. The deploy classifies by what it has observed by the cutoff, in the meaning design D5 gives those words: taken before its wake-up, or found in its mailbox when it handles it. A report or an end of the deciding process that is not so observed counts for nothing, and table T3 of design D7 gives the result. Every scenario below that names a word of the deciding process is for a report observed by then (sixth text, 2026-12-31; steer 35). The sentence SHALL say that the route is not confirmed only when it is not. A deploy that displaced no distinct VM SHALL report as the earlier controller does. (Fifth text, 2026-12-31; steer 27 to 29: the journal line is the deploy's, is best effort and is no requirement.)

#### Scenario: Stopped
- GIVEN a previous VM that accepts the request and whose process is then seen to end normally
- WHEN that report reaches the deploy
- THEN the result is stopped, without a word and without a sentence

#### Scenario: Kept after a confirmed route
- GIVEN a redeploy whose route is confirmed and whose previous VM is kept because a route in the check points to it
- WHEN the deploy reports
- THEN the sentence says that the route is confirmed and that the previous VM was not stopped, with the word `points`

#### Scenario: Kept because the registry did not load completely
- GIVEN a registry that answers no write count because its load was incomplete, and a redeploy whose every earlier check passes
- WHEN the decision reaches its read of the count (fifth text, 2026-12-31)
- THEN the previous VM is kept with the word `registry`

#### Scenario: Kept under an earlier gateway binary
- GIVEN a gateway binary whose check prints no endpoints, and a redeploy of an app with a routed domain that is confirmed
- WHEN the decision reaches its check of the publication's body (fifth text, 2026-12-31)
- THEN the previous VM is kept with the word `untyped`, also when the registry did not load completely

#### Scenario: The route is not confirmed
- GIVEN a redeploy that displaced a VM and whose publication is not confirmed
- WHEN the deploy reports
- THEN the sentence is the one of today, and names the previous VM

#### Scenario: The publication is confirmed and the name is not at the new VM
- GIVEN a redeploy that displaced a VM, whose publication is confirmed and whose check does not show the name served alone at the new VM
- WHEN the deploy reports
- THEN the sentence says that the publication is confirmed and the name is not verified at the new VM, and names the previous VM

#### Scenario: A first deploy that is not confirmed
- GIVEN a first deploy of an app, or a redeploy onto the same VM, on either guest path, whose publication or whose check of the new VM fails
- WHEN the deploy reports
- THEN the result is `pending` with the detail of today and names no previous VM

#### Scenario: What the VM did, when the report arrives
- GIVEN (fifth text, 2026-12-31) a previous VM that accepts a request and ends with a reason other than normal, or ends without answering, or does not answer in time
- WHEN the deciding process's report of that reaches the deploy
- THEN the result is unknown, with the word of that observation, and the sentence says a stop may have been sent and was not seen to end cleanly

#### Scenario: The deciding process ends without a report
- GIVEN (sixth text, 2026-12-31) a deciding process that ends without a valid report, and whose end the deploy observes by the cutoff
- WHEN it had not announced a send
- THEN the result is kept, with the word table T3 gives, chosen without regard to any check it had failed; both can be `deadline` (seventh text, 2026-12-31)
- AND when it had announced one, the result is unknown, whatever the previous VM then does

#### Scenario: Neither a report nor the end is observed
- GIVEN (sixth text, 2026-12-31) a deciding process of which the deploy has observed neither a valid report nor the end by the cutoff
- WHEN the deploy classifies
- THEN the result is unknown with the word `unproven`, whatever that process had done

#### Scenario: Two failures at once
- GIVEN a decision that reads its clock after the decide limit, on evidence older than the window
- WHEN its report is observed by the cutoff (sixth text, 2026-12-31)
- THEN the word is `deadline`

#### Scenario: A report and the end of the deciding process together
- GIVEN a deciding process that reports its result and ends at once
- WHEN the deploy observes that end by the cutoff (sixth text, 2026-12-31: the report then lies before it)
- THEN the result is the one reported
