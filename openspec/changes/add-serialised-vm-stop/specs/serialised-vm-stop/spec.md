## ADDED Requirements

### Requirement: The stop is decided in one step of the reconciler, and sending it is the decision
A deploy SHALL NOT stop a previous VM itself when a route was published for it. The reconciler, which alone starts publications, SHALL decide that stop and send it in one step during which it starts no publication, and SHALL run the step only when no publication is in flight. In that step it SHALL, in this order: check the files on disk with one `config check`, and continue only when no route declaration in it points to the previous VM's address; establish what is served, by asking the gateway and accepting only an answer at rest from the latest publication's instance with a generation not lower and its most recent reload applied, when that publication was confirmed by the gateway, or by reading `applied-config` again and requiring it to equal the digest of that check, when it was confirmed by inference; require that the app's domain is served at the new VM's address and port alone and that no route declaration points to the previous VM's address; read the registry count and epoch of the previous VM and require them to equal those of the displacement; and send the stop to the one process whose state the deploy read. When the latest publication is not confirmed, or any of these fails, nothing SHALL be sent and the previous VM keeps running. Once the stop has been sent it SHALL NOT be sent again, and when the VM is not seen to end the deploy SHALL report it by name as possibly still running. A request for the step SHALL be acted on only by the reconciler process it was sent to, SHALL NOT be started after its expiry or when its caller has ended, and a deploy whose reconciler ends or does not reply SHALL report the previous VM by name as possibly still running and SHALL NOT fail.

#### Scenario: A publication is asked for while the step runs
- GIVEN a confirmed publication for a deploy that replaced VM A with VM B, and the stop step paused after it has checked the files
- WHEN another registry write asks for a publication
- THEN no file is written and no reload is signalled until the stop has been sent
- AND that publication runs afterwards

#### Scenario: A later publication is only queued
- GIVEN B replaced A and was confirmed, and a further publication is queued and not started when B's deploy asks for its stop
- WHEN the step runs
- THEN A is stopped on evidence taken in the step
- AND the queued publication starts after that

#### Scenario: The latest publication is not confirmed
- GIVEN a deploy that holds a confirmation, and a later publication that ended unconfirmed
- WHEN the deploy asks for its stop
- THEN nothing is sent and the previous VM keeps running

#### Scenario: A reload is in flight when the gateway is asked
- GIVEN a publication confirmed by the gateway
- WHEN every answer within the step's second shows a reload in flight
- THEN nothing is sent and the previous VM keeps running

#### Scenario: A route to the previous VM is live in the step
- GIVEN a publication confirmed by the gateway for a deploy that replaced VM A with VM B
- AND a reload before the step has made another hostname point to A's address
- WHEN the step asks the gateway
- THEN nothing is sent and A keeps running

#### Scenario: No answer in the step
- GIVEN a publication confirmed by the gateway
- WHEN the gateway does not answer in the step, or the answer comes from another instance
- THEN nothing is sent, and the deploy names the previous VM

#### Scenario: The stop is sent and the VM does not end in time
- GIVEN a previous VM that answers its state request and then blocks
- WHEN the step sends the stop and the wait for it ends
- THEN the deploy reports the previous VM by name as possibly still running
- AND the stop is not sent again, by the reconciler or by the deploy
- AND when the VM is released later it ends once

#### Scenario: The reconciler dies before the stop is sent
- GIVEN a step paused before it sends the stop, a publication queued, and a deploy waiting
- WHEN the reconciler process is killed
- THEN the previous VM keeps running and the deploy reports it by name without failing
- AND the reconciler that starts next publishes, and never acts on that request

#### Scenario: The reconciler dies after the stop is sent
- GIVEN a step that has sent the stop to a VM that has not yet ended, and a deploy waiting
- WHEN the reconciler process is killed
- THEN the deploy reports the previous VM by name as possibly still running, without failing
- AND no second stop is sent

#### Scenario: A request that waited too long
- GIVEN several stop requests waiting behind a publication, of which the first ones take long enough for the last to pass its expiry
- WHEN the publication ends
- THEN the expired request is never started and its deploy names the previous VM
- AND the queued publication starts after the requests that were waiting, not after ones that arrive later

### Requirement: A domain edit changes the registry row as it is, for whoever may change it then
Setting or removing an app's domain SHALL change only the domain and the time of the update of the app's registry row, as that row is at the moment of the write, and SHALL keep the service VM and every other field the row then has. It SHALL NOT write back a service VM that it read earlier. The write SHALL be made only when the existing app policy allows the requesting actor that action on the row as it is at that moment; when it does not, or the row no longer exists, the request SHALL fail as an app that is not found, as a request for another tenant's app does.

#### Scenario: A domain edit that began before a deploy
- GIVEN a domain edit for an app has read the app's row, which names VM A
- AND a deploy then replaces A with B, is confirmed, and has read the registry count of A for the last time
- WHEN the domain edit writes
- THEN the row names B with the new domain
- AND the count of A is unchanged and no route to A is rendered afterwards

#### Scenario: The same owner, another VM
- GIVEN a domain edit authorised for the app's owner, and a deploy by that owner that replaces the app's VM before the edit writes
- WHEN the edit writes
- THEN it succeeds on the row that names the new VM

#### Scenario: The app changed owner
- GIVEN a domain edit, and a domain removal, each authorised for the app's owner
- AND an operator's forced adoption gives the app another owner before either writes
- WHEN they write
- THEN each fails with the same answer as for an app that does not exist, and the row is unchanged

#### Scenario: The app is gone
- GIVEN a domain edit authorised for the app's owner, and the app's row is deleted before the edit writes
- WHEN it writes
- THEN it fails as not found and no row is created

#### Scenario: The operator
- GIVEN a domain edit made by the operator on the unix socket, and an owner whose stored id is spelled in the other of its two forms
- WHEN each sets the domain of that owner's app
- THEN both succeed

#### Scenario: The other fields of the row
- GIVEN an app whose row holds a guest kind, a guest pin, an image digest and an image path
- WHEN its domain is set and then removed
- THEN those four fields, the owner, the port, the release and the URL are as they were

### Requirement: The sequences this change closes
The controller SHALL keep the previous VM in each of these sequences: a later publication of the controller is running when the stop is decided and the domain is then served elsewhere; a domain edit that read the app's row before the deploy writes after the deploy's last look at the registry; a file that routes another name to the previous VM was saved before the stop step and is loaded by a reload the route reconciler did not ask for, before or just after the gateway is asked; and, when the publication was confirmed by inference, a reload after the confirmation has changed what `applied-config` holds.

#### Scenario: A later publication is already running
- GIVEN B replaced A and was confirmed, and C replaced B, with C's publication in flight when B's deploy asks for its stop
- WHEN C's publication ends confirmed and the name is served at C
- THEN A keeps running and B's deploy names it
- AND C's deploy stops B

#### Scenario: A route to the previous VM is on disk and loaded by a certificate install
- GIVEN B replaced A and was confirmed, and delivery of the confirmation to the deploy is delayed
- AND a drop-in that routes another name to A's address was saved without a signal, and no route publication and no operator action follows
- WHEN a certificate install reloads the gateway before the stop step
- THEN A keeps running, with the publication confirmed by the gateway and with it confirmed by inference

#### Scenario: A route to the previous VM is on disk and not loaded
- GIVEN the same drop-in, saved before the stop step, and a certificate install whose reload has read the files and not yet swapped when the gateway is asked
- WHEN the step runs
- THEN A keeps running, whether the reload swaps before or after the registry is read

#### Scenario: On inference, a reload after the confirmation
- GIVEN a publication confirmed by inference
- AND a reload since then, after which `applied-config` no longer equals the digest of the files on disk
- WHEN the stop step runs
- THEN the previous VM keeps running
