# serialised-vm-stop (delta)

First text, 2026-12-31. The rules, their order, their numbers and their reasons are in [`design.md`](../../design.md); a requirement here names the decision it comes from and does not restate it. Written on the recommended option of every fork of the design.

**Rebased at the fold.** Three sentences of requirements that are still pending in other changes are changed by this one. They are edited where they then stand, not here:

- `gateway-serving-query`, "A stop needs every condition the earlier controller needed": "in the deploy's process and under the same lock" becomes "in a process the deploy starts for that decision, under the same lock" (D3); and its "Excluded" paragraph loses the domain edit, the older base file, and the stop that takes effect later, and keeps the rest with the owners of D9.
- `gateway-serving-query`, "One more look before the stop can only keep the VM": "with the result it gives today for a route that is not confirmed" becomes "with the result of design D7 of `add-serialised-vm-stop`".

## ADDED Requirements

### Requirement: A domain edit changes the registry row as it is, for whoever may change it then
Setting or removing an app's domain SHALL change only the domain and the time of the update of the app's registry row, as that row is at the moment of the write, and SHALL keep the service VM and every other field the row then has. It SHALL NOT write a service VM that it read earlier. The write SHALL be made only when the app policy allows the requesting actor that action on the row as it is at that moment; when it does not, or the row does not exist, the request SHALL fail as an app that is not found, and no row SHALL be created. A write that fails SHALL leave the row and the VM's count as they were. (Design D2.)

#### Scenario: A domain edit that began before a deploy
- GIVEN a domain edit has read the app's row, which names VM A
- AND a deploy then replaces A with B, is confirmed, and stops A
- WHEN the domain edit writes
- THEN the row names B with the new domain
- AND the count of A is unchanged and the next publication has no route to A

#### Scenario: The app changed owner
- GIVEN a domain edit, and a domain removal, each authorised for the app's owner
- AND an operator's forced adoption gives the app another owner before either writes
- WHEN they write
- THEN each fails with the answer of an app that does not exist, and the row is unchanged

#### Scenario: The app is gone
- GIVEN a domain edit authorised for the app's owner, and the row is deleted before the edit writes
- WHEN it writes
- THEN it fails as not found and no row exists afterwards

#### Scenario: The operator and the two spellings of an owner
- GIVEN the operator on the unix socket, and an owner whose stored id is spelled in the other of its two forms
- WHEN each sets the domain of that owner's app
- THEN both succeed

#### Scenario: The other fields of the row
- GIVEN an app whose row holds a guest kind, a guest pin, an image digest and an image path
- WHEN its domain is set and then removed
- THEN those four fields, the service VM, the owner, the port, the release and the URL are as they were
- AND the count of the service VM was raised once by each edit

### Requirement: The stop of a previous VM is decided in one place and in one order
For an app with a routed domain, the controller SHALL decide the stop of a deploy's previous VM in one process that the deploy starts for that decision, under that VM's lock, and SHALL evaluate the conditions in the order of design D3. It SHALL send a stop only when every one of them holds, and only to the one process whose state it read. It SHALL send at most one stop request per decision and SHALL NOT use the stop that kills the hypervisor by id. The route reconciler SHALL NOT wait for a decision, and a decision SHALL NOT delay a publication.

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

#### Scenario: A successor swaps during the decision
- GIVEN B replaced A and is confirmed, and C replaces B and is served after the gateway answered B's decision and before that decision reads the registry
- WHEN B's decision ends
- THEN A is stopped and the name is served at C

#### Scenario: The registered process changed during the decision
- GIVEN a decision that has read A's state and the registry count
- WHEN the VM registry is restarted before the stop is sent, and A's old process lives on
- THEN nothing is sent to that process

### Requirement: A stop request expires
A stop request of a decision SHALL carry an expiry, and the VM SHALL act on it only when it takes the request from its mailbox no later than that expiry and is running; otherwise it SHALL answer that it refused and SHALL go on running. The expiry SHALL be computed from the same reading of the clock that allowed the send. (Design D4, D5.)

#### Scenario: The VM is busy past the expiry
- GIVEN a previous VM that answers its state read and then is busy in a long call
- WHEN a stop request is sent and the VM becomes free after the expiry
- THEN the VM refuses the request and keeps running
- AND no second request is sent

#### Scenario: The VM is free in time
- GIVEN the same VM, free before the expiry
- WHEN it takes the request
- THEN it stops once

#### Scenario: The sender stalls after the clock was read
- GIVEN a decision that has read the clock for its send and is then held past the expiry
- WHEN the request arrives
- THEN the VM refuses it

### Requirement: A decision ends by a deadline
A decision SHALL have one deadline that the deploy enforces. Past the send limit of design D5 no stop SHALL be sent, and past the end of design D5 the deploy SHALL end the deciding process, which frees the VM's lock, and SHALL report. No stalled lock, read or call SHALL extend either limit. Evidence older than the window of design D5 at the moment of the send SHALL keep the VM.

#### Scenario: The lock is held by someone else
- GIVEN another process holds the previous VM's lock for longer than the deadline
- WHEN the deploy's wait ends
- THEN the deploy reports the VM as kept, nothing was sent, and the lock is free once that process lets go

#### Scenario: The deciding process dies
- GIVEN a decision whose process is killed
- WHEN it had not announced a send
- THEN the deploy reports the VM as kept
- AND when it had announced one, the deploy reports the result as unknown

### Requirement: A base-file edit in flight keeps the previous VM
The controller SHALL count its edits of the base gateway configuration when they begin and when they end. A deploy SHALL note the counts before it asks for its publication, and its decision SHALL send a stop only when no edit was in flight at the note and none has begun since. This SHALL hold however the publication was confirmed and under every value of the serving setting. (Design D6.)

#### Scenario: An install that read the base file before the deploy's check
- GIVEN a route from another name to VM A's address in the base file, and a certificate install that has read the file
- AND the route is then removed from the file, and a deploy that replaced A with B is confirmed
- WHEN the deploy decides while the install has not finished
- THEN A is kept
- AND when the install writes the older file back and reloads, A still runs

#### Scenario: An edit that began after the conditions were read
- GIVEN a confirmed redeploy whose decision has compared the counts
- WHEN a certificate install begins
- THEN A is stopped, and the file the install writes has no route to A

#### Scenario: No counts
- GIVEN a controller in which the counts do not exist
- WHEN a deploy decides
- THEN the previous VM is kept

### Requirement: A cutover ends as stopped, kept or unknown, and the deployer is told which
The cutover of an app with a routed domain SHALL end in exactly one of the three results of design D7, with one word from its closed list. The deploy SHALL report a result other than stopped by naming the previous VM, with the fields and the sentence of design D7, and the controller SHALL log one line with the result and the word. The sentence SHALL say that the route is not confirmed only when it is not. A previous VM SHALL be reported as kept only when no stop was sent or the VM refused it.

#### Scenario: Kept after a confirmed route
- GIVEN a redeploy whose route is confirmed and whose previous VM is kept because a route in the check points to it
- WHEN the deploy reports
- THEN the sentence says that the route is confirmed and that the previous VM was kept, with the word `points`

#### Scenario: Kept under an earlier gateway binary
- GIVEN a gateway binary whose check prints no endpoints
- WHEN a redeploy of an app with a routed domain is confirmed
- THEN the previous VM is kept and the deployer reads that the route is confirmed, with the word `untyped`

#### Scenario: The route is not confirmed
- GIVEN a redeploy whose publication is not confirmed
- WHEN the deploy reports
- THEN the sentence is the one of today, and names the previous VM

#### Scenario: A stop sent and not seen to end
- GIVEN a previous VM that does not answer a stop request in time
- WHEN the deploy reports
- THEN the result is unknown, and the sentence says a stop was sent and was not seen to end
