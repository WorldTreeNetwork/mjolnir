# serialised-vm-stop (delta)

Second text after its review, 2026-12-31. The rules, their order, their numbers and their reasons are in [`design.md`](../../design.md); a requirement here names the decision it comes from and does not restate it. The requirement about a domain edit is in `add-domain-edit-on-current-row` (capability `app-domain-edit`).

**Rebased at the fold.** Sentences of requirements that are still pending in other changes are changed by this one. They are edited where they then stand, not here. The requirement "A stop needs every condition the earlier controller needed" stands today in the delta of `remove-elixir-gateway-parser` (its line 21) and in the delta of `add-gateway-serving-query` (its line 343).

- In that requirement, "in the deploy's process and under the same lock" becomes "in a process the deploy starts for that decision, under the same lock" (D3).
- (Second text, 2026-12-31; round 1 point 7.) In that requirement, both clauses that say what may differ from the controller of `87eec25f` gain the same addition. "three things SHALL differ from that controller and nothing else" becomes "three things SHALL differ from that controller, and besides them only what design D1 and D3 to D7 of `add-serialised-vm-stop` add". "with the setting `off`, and whenever a publication is confirmed by inference, only the third SHALL differ" becomes "… only the third and those additions SHALL differ". What stays as it is there: the conditions are evaluated on the body of the publication's own check, which is not read again, and nothing is asked of the gateway when the publication was confirmed by inference or the setting is `off`. Where that requirement or its scenarios promise that a previous VM is stopped, the promise is now subject to the conditions this change adds.
- Its "Excluded" paragraph loses the older base file and the stop that takes effect later, which this change closes; it loses "a later publication of the controller that changes what is served while a stop is decided", which design D1 shows to stop no routed VM on a registry that loaded completely; it gains the limits 7 to 9 of design D9; and it keeps the rest with the owners of D9. The domain edit is struck there by `add-domain-edit-on-current-row`.
- `gateway-serving-query`, "One more look before the stop can only keep the VM" (line 370 of that delta): "with the result it gives today for a route that is not confirmed" becomes "with the result of design D7 of `add-serialised-vm-stop`".

## ADDED Requirements

### Requirement: The stop of a previous VM is decided in one place and in one order
For a routed deploy that displaced a distinct VM, the controller SHALL decide the stop of that VM in one process started for that decision, under that VM's lock, and SHALL evaluate the conditions in the order of design D3, on the inputs design D3 names: the VM the successful registry write displaced, the domain and port that write stored, and the body of the publication's own check. It SHALL send a stop only when every one of them holds, and only to the one process whose state it read. It SHALL send at most one stop request per decision, SHALL NOT send again after an uncertain result, and SHALL NOT use the stop that kills the hypervisor by id. No publication SHALL be queued behind a decision, and no decision behind a publication it did not ask for. (Second text, 2026-12-31: this said that a decision does not delay a publication; a publication can still wait, as today, for a VM that is ending to answer its probe.)

Each observation holds for the step of design D3 that made it: a change after that step is not seen by that decision (design D9, limit 7).

Not covered, each with its owner in design D9: a VM that an operator adopts before the deploy that created it has committed; a kept VM, which nothing stops later; a reload in flight when the publication was confirmed by inference; a file saved by someone outside the controller after the publication's check; the health of the new VM; an app without a routed domain.

#### Scenario: A clean stop
- GIVEN a redeploy that replaced VM A with VM B, confirmed, with nothing else changed
- WHEN the deploy comes to its decision
- THEN the conditions are read in the order of design D3, the registry count after the gateway's answer and the registered process after the count
- AND A is stopped

#### Scenario: Each condition alone
- GIVEN the same redeploy, and one condition of design D3 that does not hold
- WHEN the decision runs
- THEN nothing is sent to A, and A runs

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

### Requirement: A registry that did not load completely stops no routed previous VM
A deploy registry SHALL record at its start whether every stored record was loaded. While its load was incomplete it SHALL answer no write count, and every routed deploy SHALL keep its previous VM and say so by name. This SHALL last until a start of the registry that loads completely. (Design D1; second text, 2026-12-31.)

#### Scenario: A record that was skipped and comes back
- GIVEN apps J and H that share VM A, and a registry start that could not read J's record
- AND H is redeployed to VM B
- WHEN the deploy decides
- THEN A is kept, with the word `registry`
- AND when the registry restarts and reads J's record, and a publication routes J to A, A still runs

#### Scenario: A complete load after the repair
- GIVEN the same host, and a registry start that loads every record
- WHEN a routed redeploy of an app whose previous VM nothing else names is confirmed
- THEN that VM is stopped

### Requirement: A stop request expires
A stop request of a decision SHALL carry an expiry. The VM SHALL act on it only when its own reading of the clock, taken when it takes the request from its mailbox, is no later than that expiry, and it is running; a reading equal to the expiry SHALL count as in time. Otherwise it SHALL answer that it refused and SHALL go on running. When it acts, it SHALL answer that it accepted before it begins to stop. The expiry SHALL be computed from the same reading of the clock that allowed the decision. (Design D4, D5.)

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

### Requirement: A decision ends by a deadline
A decision SHALL have one deadline, kept by a process that neither the end of the deciding process nor the loss of the deploy ends. (Second text, 2026-12-31: the two sentences on the send are replaced.) No stop request of a decision SHALL be accepted by the VM later than the expiry of design D5, which lies within the bounds design D5 gives from the start of the decision and from its evidence. A decision that reads the clock at or after the decide limit, or on evidence older than the window of design D5, SHALL send nothing. At the end of design D5 the deciding process SHALL be ended if it still lives, and its lock SHALL become free without any further action; no time is promised for that. No stalled lock, read or call SHALL extend the expiry.

#### Scenario: The lock is held by someone else
- GIVEN another process holds the previous VM's lock for longer than the deadline
- WHEN the deadline passes
- THEN the deploy reports the VM as kept, nothing was sent, and the lock becomes free once that process lets go

#### Scenario: The deciding process dies
- GIVEN a decision whose process dies
- WHEN it had not announced a send
- THEN the deploy reports the VM as kept
- AND when it had announced one, the deploy reports the result as unknown, and not before the request's expiry has passed

#### Scenario: The deploy is lost
- GIVEN a decision that waits for the previous VM's lock, and the deploy's process ends
- WHEN the deciding process is ended
- THEN nothing is sent, the lock becomes free, and the journal has the result

#### Scenario: The release of the lock stalls
- GIVEN a decision that has reported and whose release of the lock does not return
- WHEN the deploy has its report
- THEN the deploy returns without waiting, and the deciding process is ended at the deadline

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
The cutover of a routed deploy that displaced a distinct VM SHALL end in exactly one of the three results of design D7, with one word from its closed list, decided by what the deploy observed in the precedence design D7 gives. The deploy SHALL report a result other than stopped by naming the previous VM, with the fields and the sentence of design D7, in its result and in the last line of the deploy API's answer, and the controller SHALL log one line with the result and the word. The sentence SHALL say that the route is not confirmed only when it is not. A previous VM SHALL be reported as stopped only when it accepted the request and its process was then seen to end normally, and as kept only when it is proven that no request was sent or the VM refused it. Every other case SHALL be unknown. A deploy that displaced no distinct VM SHALL report as the earlier controller does. (Second text, 2026-12-31.)

#### Scenario: Kept after a confirmed route
- GIVEN a redeploy whose route is confirmed and whose previous VM is kept because a route in the check points to it
- WHEN the deploy reports
- THEN the sentence says that the route is confirmed and that the previous VM was not stopped, with the word `points`

#### Scenario: Kept under an earlier gateway binary
- GIVEN a gateway binary whose check prints no endpoints
- WHEN a redeploy of an app with a routed domain is confirmed
- THEN the previous VM is kept and the deployer reads that the route is confirmed, with the word `untyped`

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

#### Scenario: Accepted and ended abnormally
- GIVEN a previous VM that accepts a stop request and whose process then ends with a reason other than normal
- WHEN the deploy reports
- THEN the result is unknown

#### Scenario: A stop that may have been sent and was not seen to end
- GIVEN a previous VM that does not answer a stop request in time
- WHEN the deploy reports
- THEN the result is unknown, and the sentence says a stop may have been sent and was not seen to end cleanly

#### Scenario: A report and the end of the deciding process together
- GIVEN a deciding process that reports its result and ends at once
- WHEN the deploy classifies
- THEN the result is the one reported
