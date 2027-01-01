# serialised-vm-stop

What is built. Folded from
[`add-serialised-vm-stop`](../../changes/archive/2027-01-01-add-serialised-vm-stop/proposal.md)
on 2027-01-01 (node `mjolnir-08hs.9`). "Design" means its
[`design.md`](../../changes/archive/2027-01-01-add-serialised-vm-stop/design.md),
which holds the rules, their order, their numbers and their reasons; a
requirement here names the decision it comes from and does not restate it.
The conditions a stop needs besides these, and the question to the gateway
before it: [`gateway-serving-query`](../gateway-serving-query/spec.md),
whose stop requirements this change rebased. The word `registry` for an
incomplete load: [`registry-complete-load`](../registry-complete-load/spec.md).
A domain edit on the current row: [`app-domain-edit`](../app-domain-edit/spec.md).

## Purpose

When a routed deploy displaced a distinct VM, one process started for that
decision takes the previous VM's lock, reads every condition in a fixed
order, and sends at most one stop request to the one process whose state it
read. The request carries an expiry, and the VM refuses it when it takes it
late. A base-file edit in flight keeps the VM. The deploy arms one wake-up
for its cutoff, returns when it handles it if not before, and reports the
previous VM as `stopped`, `kept` or `unknown` by what it observed. It
promises four things and no more: no wrong stop, no false `stopped`, no
false `kept`, and that the deploy returns.

## Requirements

### Requirement: The stop of a previous VM is decided in one place and in one order
For a routed deploy that displaced a distinct VM, the controller SHALL decide the stop of that VM in one process started for that decision, under that VM's lock, and SHALL evaluate the conditions in the order of design D3, on the inputs design D3 names: the VM the successful registry write displaced, the domain and port that write stored, and the body of the publication's own check. It SHALL take that VM's lock before it reads anything of the VM. It SHALL send a stop only when every one of them holds, and only to the one process whose state it read, which it SHALL NOT look up again for the send. It SHALL send at most one stop request per decision, SHALL NOT send again after an uncertain result, and SHALL NOT use the stop that kills the hypervisor by id. Once it has sent, it SHALL hold that VM's lock until the VM has answered the request, the VM's process is seen to have ended, or the request's expiry has passed, and nothing of the decision SHALL end the deciding process before the end of design D5, which lies after every expiry (on the premise of design D1, C6). That no publication waits behind a decision is how design D1 builds it, and is no requirement.

Each observation holds for the step of design D3 that made it: a change after that step is not seen by that decision (design D9, limit 7).

Not covered, each with its owner in design D9: a VM that an operator adopts before the deploy that created it has committed; a render that gives another VM the previous VM's address by the allocator's fallback; a deciding process killed from outside the decision between its send and the VM's answer; a registry write that times out and commits after its lock is released (bug `mjolnir-08hs.35`); a kept VM, which nothing stops later; a reload in flight when the publication was confirmed by inference; a file saved by someone outside the controller after the publication's check; the health of the new VM; an app without a routed domain.

#### Scenario: A clean stop
- GIVEN a redeploy that replaced VM A with VM B, confirmed, with nothing else changed
- WHEN the deploy comes to its decision
- THEN the conditions are read in the order of design D3, the registry count after the gateway's answer and the registered process after the count
- AND A is stopped

#### Scenario: Each condition alone
- GIVEN the same redeploy, and one condition of design D3 that does not hold
- WHEN the decision runs
- THEN no stop is sent by this decision
- AND when the deciding process's report is observed by the deploy by the cutoff of design D5, the word is that of the first condition that failed, in the order of design D7

#### Scenario: An adoption waits while a request can be accepted
- GIVEN a decision that has sent its request to a previous VM that has not yet taken it, and an adoption of that VM waiting for its lock
- WHEN the expiry has not passed, whether or not the deploy still lives
- THEN the adoption has not begun its second read of the VM, the one it makes under the lock, and has written no row (every adoption has read the VM once before it waits)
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
A stop request of a decision SHALL carry an expiry. The VM SHALL act on it only when its own reading of the clock, taken when it takes the request from its mailbox, is no later than that expiry, and it is running; a reading equal to the expiry SHALL count as in time. Otherwise it SHALL answer that it refused and SHALL go on running. When it acts, it answers that it accepted before it begins to stop, and then ends normally (a description, design D4). The expiry SHALL be computed from the same reading of the clock that allowed the decision. (Design D4, D5.)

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
No stop request of a decision SHALL be accepted by the VM later than the expiry of design D5, which lies within the bounds design D5 gives from the start of the decision and from its evidence. A decision that reads the clock at or after the decide limit, or on evidence older than the window of design D5, SHALL send nothing. No stalled lock, read or call SHALL extend the expiry. The deploy SHALL arm one wake-up for the cutoff at the start of a decision, SHALL match it in every wait of the decision, and SHALL return when it handles it, if not before, whatever became of the deciding process; it SHALL then report by the next requirement. No clock time of the return is promised. It SHALL NOT wait for its journal line to be written. When the deciding process ends and when its lock is free are not promised; design D5 says what is scheduled.

#### Scenario: The lock is held by someone else
- GIVEN another process holds the previous VM's lock for longer than the cutoff
- WHEN the deploy handles its wake-up, or the end of the deciding process before it
- THEN the deploy returns, and nothing was sent

#### Scenario: The decision is late
- GIVEN a decision whose reads together take longer than the decide limit
- WHEN it reads the clock for its send
- THEN it sends nothing
- AND when its report is observed by the cutoff, the previous VM is reported as kept

#### Scenario: The deploy runs late
- GIVEN a deploy that does not run from before the cutoff until its wake-up lies in its mailbox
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
The cutover of a routed deploy that displaced a distinct VM SHALL end in exactly one of the three results of design D7, decided by the deploy from what it observed. A previous VM SHALL be reported as stopped only when it accepted the request and its process was then seen to end normally. It SHALL be reported as kept only when the deploy knows that no request of this decision was sent, or that the VM refused it. Every other case SHALL be unknown. A result other than stopped SHALL name the previous VM with the fields and the sentence of design D7 and one word from its closed list, that of the row of design D7's tables that won; stopped carries none. The deploy classifies by what it has observed by the cutoff, in the meaning design D5 gives those words: taken before its wake-up, or found in its mailbox when it handles it. A report or an end of the deciding process that is not so observed counts for nothing, and table T3 of design D7 gives the result. Every scenario below that names a word of the deciding process is for a report observed by then. The sentence SHALL say that the route is not confirmed only when it is not. A deploy that displaced no distinct VM SHALL report as the earlier controller does. The journal line is the deploy's, is best effort and is no requirement.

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
- WHEN the decision reaches its read of the count
- THEN the previous VM is kept with the word `registry`

#### Scenario: Kept under an earlier gateway binary
- GIVEN a gateway binary whose check prints no endpoints, and a redeploy of an app with a routed domain that is confirmed
- WHEN the decision reaches its check of the publication's body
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
- GIVEN a previous VM that accepts a request and ends with a reason other than normal, or ends without answering, or does not answer in time
- WHEN the deciding process's report of that reaches the deploy
- THEN the result is unknown, with the word of that observation, and the sentence says a stop may have been sent and was not seen to end cleanly

#### Scenario: The deciding process ends without a report
- GIVEN a deciding process that ends without a valid report, and whose end the deploy observes by the cutoff
- WHEN it had not announced a send
- THEN the result is kept, with the word table T3 gives, chosen without regard to any check it had failed; both can be `deadline`
- AND when it had announced one, the result is unknown, whatever the previous VM then does

#### Scenario: Neither a report nor the end is observed
- GIVEN a deciding process of which the deploy has observed neither a valid report nor the end by the cutoff
- WHEN the deploy classifies
- THEN the result is unknown with the word `unproven`, whatever that process had done

#### Scenario: Two failures at once
- GIVEN a decision that reads its clock after the decide limit, on evidence older than the window
- WHEN its report is observed by the cutoff
- THEN the word is `deadline`

#### Scenario: A report and the end of the deciding process together
- GIVEN a deciding process that reports its result and ends at once
- WHEN the deploy observes that end by the cutoff (the report then lies before it)
- THEN the result is the one reported
