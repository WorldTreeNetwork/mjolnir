# gateway-serving-query

What is built. Folded from
[`add-gateway-serving-query`](../../changes/archive/2026-12-31-add-gateway-serving-query/proposal.md)
on 2026-12-31 (node `mjolnir-08hs.1`). Decisions: ADR
[`0025`](../../../docs/decisions/0025-controller-asks-running-gateway.md). Design:
archived [`design.md`](../../changes/archive/2026-12-31-add-gateway-serving-query/design.md).
"This change" in a requirement means
`add-gateway-serving-query`, except in "A stop needs every condition the
earlier controller needed". That requirement was rewritten on 2026-12-31 by
[`remove-elixir-gateway-parser`](../../changes/archive/2026-12-31-remove-elixir-gateway-parser/proposal.md)
(node `mjolnir-08hs.4`), and "this change" and "design D4, D5, D6" in its
text mean that change and its
[`design.md`](../../changes/archive/2026-12-31-remove-elixir-gateway-parser/design.md).
Its "Excluded" paragraph lost the domain edit on 2026-12-31, closed by
[`app-domain-edit`](../app-domain-edit/spec.md) (node `mjolnir-08hs.28`).
On 2027-01-01
[`add-serialised-vm-stop`](../../changes/archive/2027-01-01-add-serialised-vm-stop/proposal.md)
(node `mjolnir-08hs.9`) rebased every stop this spec promises: that
requirement, the sentence of "One more look before the stop can only keep
the VM" on the result it reports, and each scenario that ends in a stop now
name its [`design.md`](../../changes/archive/2027-01-01-add-serialised-vm-stop/design.md)
and [`registry-complete-load`](../registry-complete-load/spec.md), and the
Excluded paragraph lost what that change closed. Its own requirements:
[`serialised-vm-stop`](../serialised-vm-stop/spec.md).
The rule that a replaced VM is stopped only
after the gateway has applied the new route:
[`gateway-certs`](../gateway-certs/spec.md).

## Purpose

The running gateway says, on a local read-only unix socket, what it
serves and which load of its configuration that comes from. The
controller confirms a route publication with that answer instead of the
`applied-config` marker, asks once more just before it stops a previous
VM, and writes nothing when the gateway already serves the routes. The
question before the stop can only keep a VM. The marker stays as the
fallback for a gateway without the socket and for the setting `off`.

## Requirements

### Requirement: The running gateway answers what it serves
The gateway SHALL answer, on a local unix socket, with every route and alias declaration of the configuration it is serving: hostname, kind, source file, backend as written, the backend's address and port or socket path as the gateway parsed it, and a mark on the one declaration that is first choice for its hostname. Exactly one declaration of each hostname SHALL carry the mark: its first route declaration, or its first alias when it has no route. The answer SHALL list every apex with its fallthrough as the loader's word, one of `iroh`, `none`, `parked` and `sites`. The answer SHALL describe the table the gateway is routing new connections with at one instant. When the request names a host, the answer SHALL also give that host's class as `config classify` words it and the declaration that serves it.

#### Scenario: Two declarations of one name
- GIVEN `app.example.com` is declared as a route in `gateway.d/apps.toml` and as an alias in `gateway.toml`
- WHEN the gateway is asked what it serves
- THEN both declarations are listed with their source files
- AND only the route is marked as serving
- AND a request for `app.example.com` reaches that route's backend

#### Scenario: The same route declared twice
- GIVEN two route declarations of `app.example.com` with the same backend
- WHEN the gateway is asked what it serves
- THEN both are listed and only the first is marked as serving

#### Scenario: One address, two spellings
- GIVEN a route whose backend is written `[::ffff:10.0.0.2]:3000`
- WHEN the gateway is asked what it serves
- THEN that declaration's address is `10.0.0.2` and its port is `3000`

#### Scenario: A host served by fallthrough
- GIVEN an apex with `fallthrough = "parked"` and no route or alias for `x.example.com`
- WHEN the gateway is asked about the host `x.example.com`
- THEN the class is `parked` and no declaration is named as serving it

#### Scenario: An apex that falls through to sites
- GIVEN an apex with `fallthrough = "sites"` beside an apex with `fallthrough = "none"`
- WHEN the gateway is asked what it serves
- THEN both apexes are listed, the first with the word `sites`

### Requirement: An answer names the load it comes from
Every successful answer to the `serving` operation SHALL carry an instance id chosen at random when the process started, the number of reload attempts that process has started and finished, and the generation, which is the number of the attempt whose configuration is being served, with 0 for the load at startup. The counts SHALL NOT go down, reset or wrap within a process. The gateway SHALL raise the count of started attempts before an attempt reads any configuration file. A reload that is refused SHALL leave the generation and the served table as they were. The answer SHALL name a refused attempt exactly when the most recent finished attempt was refused, with that attempt's number and the kind of refusal as one of the words `io`, `parse`, `invalid`, `marker` and `internal`, and SHALL NOT carry the loader's message. The gateway SHALL NOT report an attempt as refused once its table has been swapped in. A reload that loads unchanged files SHALL still give a new generation.

#### Scenario: The count is raised before the files are read
- GIVEN a gateway at rest with a started count of `n`
- WHEN a reload is signalled and held before it has read any file
- THEN an answer shows a started count of `n + 1` and a finished count of `n`
- AND a file changed while the reload is held is the one that reload loads

#### Scenario: A reload that had already read the old file
- GIVEN a reload is in progress and has read the files
- AND a new route file is then put in place with a route that no table loaded so far holds, the started count is read as `s`, and a reload is signalled
- WHEN the gateway is asked repeatedly, and the reload in progress and the one after it both succeed
- THEN no answer with a generation of `s` or less shows the new route
- AND the answer at generation `s` shows the table of the files as they were before
- AND an answer with a generation above `s` follows and shows the new route

#### Scenario: The wanted route is live from an older load
- GIVEN the gateway serves `app.example.com` from VM A at generation `g`
- AND a reload that has read a file routing the name to VM B is in progress
- AND a file routing the name to A is then put in place, the started count is read as `s`, and a reload is signalled
- WHEN the gateway is asked repeatedly
- THEN an answer with generation `g` shows the name at A
- AND an answer with generation `s` shows the name at B
- AND an answer with a generation above `s` shows the name at A

#### Scenario: Refused reload
- GIVEN the gateway serves a route at generation 3 and has finished 3 attempts
- WHEN a reload reads a configuration the gateway refuses
- THEN the generation is still 3 and the route is still served
- AND the answer names attempt 4 as refused, with a kind, and the finished count is 4
- AND the answer holds no text of the loader's message

#### Scenario: A reload that changes a listener address and a route
- GIVEN a gateway that serves generation 3
- WHEN a reload reads files in which a listener address and a route have changed
- THEN the changed route is served, the generation is 4 and no attempt is named as refused
- AND the listeners are as they were, and `applied-config` holds the digest of the new files, as before this change

#### Scenario: Unchanged reload
- GIVEN the gateway serves generation 3
- WHEN a reload reads the same files
- THEN the generation is 4, the digest is the same, and no attempt is named as refused

#### Scenario: Restart
- GIVEN an answer from a running gateway
- WHEN the gateway is restarted and asked again
- THEN the instance id differs and the generation is 0

### Requirement: The socket only reads, and only for root and the gateway's own user
No operation of the socket, in this change or added by a later one, SHALL change routing, certificates, configuration, a reload count, the generation or any file. A request for an operation the gateway does not know SHALL get the error `bad_request` and change nothing. On Linux the socket SHALL have mode 0600 and the gateway's user as owner from the moment its name exists. The gateway SHALL read the peer's user id from the kernel before reading a request, and SHALL close the connection of a peer that is neither root nor its own user without reading or writing a byte. When neither a runtime directory nor an explicit socket path is given, the gateway SHALL serve no socket. This requirement does not promise that other users cannot enter the socket's directory; the mode of the socket and the check of the peer are what is relied on.

#### Scenario: Another local user
- GIVEN a process running as a user that is neither root nor the gateway's user, and a socket that the file system lets it reach
- WHEN it connects to the socket and sends a request
- THEN the connection is closed and it has received nothing

#### Scenario: A member of the gateway's group
- GIVEN a user in the gateway's group, who can enter the directory
- WHEN it tries to connect to the socket
- THEN the mode of the socket refuses the connection

#### Scenario: An operation this gateway does not have
- GIVEN an allowed peer
- WHEN it sends a request with the operation `certificates` to a gateway of this change
- THEN the answer is the error `bad_request`
- AND the reload counts, the generation, the served table and the certificates are unchanged

#### Scenario: A certificate is stored
- GIVEN the gateway serves generation 3
- WHEN a certificate is stored and served without a reload
- THEN the generation is still 3 and the reload counts are unchanged

### Requirement: The socket cannot stall or stop the gateway
Serving the socket SHALL NOT take a lock that the proxy path takes, and SHALL NOT hold the publisher's lock across file or network work. The gateway SHALL serve at most four socket connections at a time, SHALL drop a connection whose request does not arrive within one second or exceeds 512 bytes, and SHALL drop a connection whose answer is not taken within two seconds. A socket that cannot be created, or that fails later, SHALL NOT stop the gateway or delay its start.

#### Scenario: Clients that hang
- GIVEN one client that connects and sends nothing, and one that sends a request and never reads an answer too large for the socket's buffer
- WHEN proxied requests arrive and a reload is signalled
- THEN the proxied requests are answered and the reload is applied
- AND both clients are dropped inside their limits

#### Scenario: No runtime directory
- GIVEN the gateway is started without a runtime directory and without a socket path
- WHEN it starts
- THEN it serves its routes
- AND no socket exists

#### Scenario: The path cannot be examined in time
- GIVEN a socket of the gateway's user at the path whose listener accepts no connection and does not refuse one
- WHEN the gateway starts
- THEN proxied requests are answered while the path is still being examined
- AND the gateway serves no socket and leaves the entry in place

### Requirement: One copy of the gateway manages the socket path
Before it examines, removes or binds anything at the socket path, the gateway SHALL take an exclusive lock on a lock file in the same directory, without following a symbolic link, and SHALL keep it until the process ends. A copy that cannot take the lock SHALL serve its routes without a socket and SHALL NOT touch the path. The copy that holds the lock SHALL bind the socket only when no entry exists at the path, or the entry is a socket owned by the gateway's user that refuses a connection, in a directory that is not a symbolic link, is owned by the gateway's user and is not writable by group or others. It SHALL remove nothing but such a refused socket, and at shutdown the socket it bound. It SHALL NOT follow, replace or remove a symbolic link, a file of another kind, or a socket on which something accepts or which does not answer in time, and in each of those cases it SHALL serve its routes without a socket. It SHALL NOT change a mode by path. This requirement holds among copies of the gateway and against processes that cannot write the directory; it promises nothing against a process that writes in the directory without taking the lock.

#### Scenario: A stale socket
- GIVEN a socket file at the path, owned by the gateway's user, that no process listens on
- WHEN the gateway starts
- THEN it replaces that entry and answers on the path

#### Scenario: Two copies start on one stale socket
- GIVEN a stale socket at the path
- AND one copy of the gateway that holds the lock and has not yet removed the entry
- WHEN a second copy starts with the same path
- THEN the second copy serves its routes and no socket, and does not examine or remove anything at the path
- AND the first copy then binds and answers, and its socket stays in place

#### Scenario: A copy starts while another is shutting down
- GIVEN a copy of the gateway that is shutting down and has not yet removed its socket
- WHEN a second copy starts with the same path
- THEN the second copy takes no socket
- AND nothing it created is removed by the first

#### Scenario: A live listener
- GIVEN another process is listening at the path and the lock is free
- WHEN the gateway starts
- THEN the other process still answers at the path
- AND the gateway serves its routes and no socket

#### Scenario: A symbolic link
- GIVEN the path, or the lock file's path, is a symbolic link to a file outside the directory, or to nothing
- WHEN the gateway starts
- THEN the link and its target are unchanged, and nothing was created at the target
- AND the gateway serves its routes and no socket

#### Scenario: A regular file
- GIVEN the path is a regular file
- WHEN the gateway starts
- THEN the file is unchanged and the gateway serves its routes and no socket

### Requirement: The controller accepts an answer only from the gateway unit's control group
Before the controller uses any answer, for the unchanged check, for the count it notes after the rename, while it waits for a reload or before a stop, it SHALL read from the kernel the process id of the peer it is connected to and SHALL use the answer only when that number is among the processes of the gateway unit's control group, both before the connection is made and after the answer is read. When it cannot establish this it SHALL treat the answer as no answer, and SHALL NOT treat it as a missing socket. No setting SHALL turn this check off. The controller SHALL NOT treat an answer from another instance as the application of its file; it SHALL note that instance's started count and require a later load from that same instance. The gateway SHALL start no process while it serves, and SHALL keep its listening socket and its lock file closed across any program start. This requirement identifies the gateway process only while the effective unit runs one start command, a reload command that does not listen, no other command, the default kill mode and no delegation; it does not cover a listener inherited from a process that has died and whose number a process of the unit has since received.

#### Scenario: Another process answers at the path
- GIVEN a process that is not in the gateway unit's control group listens at the socket path and answers that the wanted route is served
- WHEN a redeploy publishes its route
- THEN the publication is unconfirmed and the previous VM keeps running
- AND the marker was not read

#### Scenario: A second copy of the gateway
- GIVEN a second copy of the gateway, started by hand with the same socket path, answers there with the table it loaded
- WHEN the controller asks
- THEN the answer is not used

#### Scenario: A copy that read the files early and answers late
- GIVEN a gateway process that read the configuration before a route file was put in place
- AND it begins to answer at the socket path after the controller has noted the count of the process that answered first
- WHEN the controller polls
- THEN no VM is stopped on the table that process loaded at its start
- AND the publication is confirmed only on a load that this process began after the controller noted its count, or not at all

#### Scenario: The gateway restarts while the controller waits
- GIVEN a publication waiting for its reload
- WHEN the gateway service restarts and its new process answers
- THEN the controller notes the new instance's count and signals a reload again
- AND the publication is confirmed on a generation of that instance above the noted count

#### Scenario: The unit holds one process
- GIVEN the gateway running under its unit
- WHEN it has reloaded, stored a certificate and answered requests
- THEN, once the reload commands have ended, the unit's control group holds exactly one process
- AND its listening socket and its lock file are marked to be closed when a program is started

### Requirement: The controller confirms a publication by asking the gateway
After it has put a generated route file in place, the controller SHALL ask the gateway and note its instance and its count of started reloads, then signal the reload. It SHALL judge an answer only when the gateway is at rest. It SHALL treat the gateway as having applied the files only on an answer from the noted instance, at rest, whose most recent attempt was applied and whose generation is greater than the noted count. It SHALL then confirm the publication only when, in addition, the generated file carries this publication's id or a later one and the digest of a fresh `config check` of the files on disk equals the digest in that answer, and it SHALL hand on the body of that check, as it does when it confirms by `applied-config`. When the gateway, at rest, names a refused attempt above the noted count, the controller SHALL end the publication as unconfirmed without waiting for the deadline. On this path the controller SHALL NOT read `applied-config`. A publication that is not confirmed SHALL be retried, and SHALL NOT cause any VM to be stopped. The result of a publication SHALL say by which path it was confirmed.

#### Scenario: The count is noted after the file is in place
- GIVEN a publication that writes a new route file
- WHEN the controller asks for the count it will compare against
- THEN the generated file on disk is already the new file
- AND the reload is signalled only after that answer

#### Scenario: The gateway never reloads
- GIVEN a redeploy of an app with a custom domain, and a gateway whose generation does not change
- WHEN the publication's deadline passes
- THEN the previous VM keeps running
- AND the deploy reports the route as unconfirmed and names the previous VM

#### Scenario: A marker that says more than is true
- GIVEN a gateway whose generation does not change, and an `applied-config` that holds the digest of the files now on disk
- WHEN a redeploy publishes its route
- THEN the publication is unconfirmed and the previous VM keeps running
- AND `applied-config` was not read

#### Scenario: The live table already looks right
- GIVEN the gateway serves `app.example.com` from VM A, while a reload that has read a file routing it to VM B is still in progress
- AND a deploy replaces B with A and puts a file in place that routes the name to A
- WHEN the controller asks before that reload and the one after it have finished
- THEN the publication is not confirmed on that answer
- AND it is confirmed only after an answer at rest with a generation above the noted count

#### Scenario: The body is the check's
- GIVEN a redeploy whose publication is confirmed by the gateway
- WHEN the deploy receives the result
- THEN the body it judges is the body of the `config check` run after the reload
- AND the same case with the setting `off` hands on a body with the same hosts

#### Scenario: The files change after the gateway applied them
- GIVEN the gateway has applied a load above the noted count
- AND another configuration file is saved, without a signal, before the controller's fresh check
- WHEN the controller compares the digests
- THEN the publication is not confirmed in that round
- AND it is confirmed after a later reload whose digest equals a fresh check, or ends unconfirmed at the deadline

#### Scenario: The gateway refuses the reload
- GIVEN a publication whose file is in place
- WHEN the gateway refuses the reload because another file is invalid
- THEN the publication ends unconfirmed as soon as the gateway reports the refusal at rest
- AND the controller log names the attempt and the kind of refusal, and holds no text of the configuration

#### Scenario: Applied, then refused, before the next poll
- GIVEN the controller noted a started count of 5
- AND the gateway applied attempt 6 and then refused attempt 7
- WHEN the controller's next answer shows generation 6, seven attempts started and finished, and attempt 7 refused
- THEN the publication ends unconfirmed

#### Scenario: Refused, then applied
- GIVEN the controller noted a started count of 5
- AND the gateway refused attempt 6 and then applied attempt 7
- WHEN the controller's next answer shows generation 7 and no refused attempt, and the fresh check's digest equals the answer's
- THEN the publication is confirmed

#### Scenario: A refusal while another reload runs
- GIVEN the controller noted a started count of 5 and the gateway refused attempt 6
- WHEN an answer shows attempt 7 in flight
- THEN the controller decides nothing on that answer and asks again

#### Scenario: Applied, with a name left out
- GIVEN a publication for a redeploy of `app.example.com`
- WHEN the gateway applies the files and the fresh check shows another route declaration of that name at another address
- THEN the publication is confirmed and names `app.example.com` as left out
- AND the deploy is pending and its previous VM keeps running

#### Scenario: The socket stops answering
- GIVEN the gateway answered when the count was noted
- WHEN it gives no further answer until the deadline
- THEN the publication is unconfirmed
- AND `applied-config` was not read

### Requirement: An answer is used whole or not at all
The controller SHALL read a reply under one time limit that covers connecting, reading, checking and questioning, SHALL stop reading at 8 MiB, SHALL decode nothing before a complete line has arrived, and SHALL decode, check and question it in a process whose memory is capped, so that a reply of any shape cannot exhaust the controller's memory. Nothing whose size depends on the reply SHALL leave that process: the caller receives the instance, the counts, the generation, the refusal, the digest and the answers to its questions. The controller SHALL accept every answer that a gateway serving a configuration its loader accepts can give, when that answer fits the frame of 8 MiB, the memory cap and the time limit; this includes an apex with the `sites` fallthrough, a hostname of up to 507 bytes, a route to port 0 and a backend written in any number of bytes. The gateway SHALL NOT leave out a declaration to make an answer fit, and SHALL answer `too_large` when the whole line would pass 8 MiB. An answer that does not fit SHALL be no answer, SHALL NOT be treated as a missing socket, and SHALL be logged with the limit it passed. The controller SHALL treat as no answer any reply that is not version 1; lacks a field or has one of another type; writes a key twice in an object it checks; has counts that contradict each other or lie outside 0 to 2^63 − 1; names a refused attempt inconsistently with its counts or with a kind outside the five words; has no apex, an apex twice, or a declaration under no apex; has an empty backend or source; holds a route without exactly one parsed backend, an alias with one, an address it cannot parse or a scope outside 1 to 2^32 − 1; gives a hostname that has a unix route another declaration; marks as serving, for any hostname, anything but its first route declaration, or its first alias when it has no route; or differs in its digest from an earlier answer of the same instance and generation. On an answer the controller SHALL compare the addresses the gateway parsed and SHALL NOT parse backend text. A name counts as served at an address only when the marked declaration is a route and every route declaration of that name has that address and port. A route whose address the controller cannot compare SHALL count as pointing to the previous VM.

#### Scenario: A configuration with everything the loader accepts
- GIVEN a gateway whose configuration holds an apex with `fallthrough = "sites"`, a hostname longer than 253 bytes, an alias behind a route, two identical routes of one name, a unix route, a route to port 0, a route whose port is written with 1,025 leading zeroes, and an address written as IPv4-mapped IPv6
- WHEN an app under another apex of that gateway is redeployed
- THEN the unchanged check, the count noted after the rename and the confirming round each use the gateway's answer, and the publication is confirmed by the gateway
- AND the deploy ends as the same deploy ends with the setting `off`

#### Scenario: A backend spelled in a thousand bytes
- GIVEN a route whose backend is `10.0.0.9:` followed by 1,025 zeroes and `80`
- WHEN the gateway is asked, and an app of that gateway is redeployed
- THEN the answer lists that route with port 80 and its backend as written
- AND the controller uses the answer, and the publication is confirmed by the gateway

#### Scenario: An answer beyond the frame
- GIVEN a configuration that the loader accepts and whose answer would pass 8 MiB, and the setting `auto`
- WHEN an app is redeployed
- THEN the gateway answers `too_large` and no declaration is left out of any answer
- AND the publication is unconfirmed, the previous VM keeps running, the marker was not read, and the log names the limit
- AND with the setting `off` the same deploy is confirmed by the marker

#### Scenario: A host without a backend
- GIVEN an answer in which one route declaration has neither an address nor a socket path
- WHEN the controller reads it
- THEN the publication is not confirmed on it

#### Scenario: Counts that contradict each other
- GIVEN a reply with eight attempts started and finished, generation 7 and no refused attempt, and another that names attempt 9 as refused
- WHEN the controller reads either
- THEN it is no answer

#### Scenario: No route wins
- GIVEN a reply in which the route for `app.example.com` at the new address is not marked as serving and an alias of that name is, and another in which no declaration of that name is marked
- WHEN the controller reads either
- THEN it is no answer

#### Scenario: The mark on the second of two identical routes
- GIVEN a reply that lists two identical route declarations of one name and marks the second
- WHEN the controller reads it
- THEN it is no answer

#### Scenario: A key written twice
- GIVEN a reply whose `applied` object holds `hosts` twice, the first list with a route to the previous VM and the second without
- WHEN the controller reads it
- THEN it is no answer

#### Scenario: No apex
- GIVEN a reply with an empty list of apexes and a route that serves the wanted name
- WHEN the controller reads it
- THEN it is no answer

#### Scenario: A unix route with a rival
- GIVEN a reply in which one hostname has a unix route marked as serving and a TCP route to the previous VM's address
- WHEN the controller reads it
- THEN it is no answer

#### Scenario: Two answers that contradict each other
- GIVEN an answer the controller used, and a later reply with the same instance and generation and another digest
- WHEN the controller reads the later one
- THEN it is no answer

#### Scenario: A reply built to cost memory
- GIVEN a peer that sends 8 MiB of nested arrays, one that sends a complete line of deeply nested arrays, one that sends bytes slowly without a newline, and one that sends a valid answer with ten thousand unknown fields
- WHEN the controller asks each, with three deploys waiting for the result
- THEN the first three are no answer within the time limit and the controller keeps working
- AND from the fourth the caller receives the head of the answer and the answers to its questions, and nothing else

### Requirement: A stop needs every condition the earlier controller needed
The controller SHALL decide the stop of a deploy's previous VM where the controller of commit `87eec25f` decides it, in a process the deploy starts for that decision, under the same lock, and SHALL evaluate every condition of that controller on the same input: the body of the publication's `config check`, the registry count and epoch read last, and the registered process compared at step 7 of design D3 of `add-serialised-vm-stop`, after which the stop goes to that process and to no other. Where supplied, the endpoint of a route in that body SHALL be the one the gateway's loader parsed, compared as design D4 and D5 say; a route without one is judged by design D4. A stop SHALL NOT be sent unless every one of those conditions holds. For a check whose routes all carry an endpoint, three things SHALL differ from that controller, and besides them only what design D3 to D7 of `add-serialised-vm-stop` and the requirement of `registry-complete-load` add: the evidence on which a publication counts as applied by the gateway, one added condition before the stop, and a route whose address is written with the scope id zero, which is compared as the address it is; and with the setting `off`, and whenever a publication is confirmed by inference, only the third and those additions SHALL differ. For a check whose routes carry no endpoint, which is the check of a gateway binary older than this change, the previous VM of an app with a routed domain SHALL be kept, however the publication was confirmed and under every value of the setting (design D6). Where this requirement or its scenarios promise that a previous VM is stopped, the promise is subject to the conditions that design D3 to D7 of `add-serialised-vm-stop` and the requirement of `registry-complete-load` add.

Excluded. This requirement and the next do not promise that no sequence of events can stop a VM that is still routed. They do not cover: any change of the gateway's table after the instant that the answer to the question before the stop describes, and any other change after the step of design D3 of `add-serialised-vm-stop` that observed it (limit 7 of its design D9); when a deciding process dies and when its lock is free (limit 8); a registry `delete` whose file could not be removed (limit 9); a render that gives another VM the previous VM's address by the allocator's fallback (bug `mjolnir-08hs.34`); a VM that an operator adopts before the deploy that created it has committed (bead `mjolnir-k9rm`); a kept VM, which nothing stops later (bead `mjolnir-migo`); who wrote `applied-config` when a publication is confirmed by inference (node `mjolnir-08hs.7`); a listener inherited from a process that has died; an app without a domain, whose previous VM is stopped at once as before; the health of the new VM, connections opened under an earlier table, and the reuse of an address.

#### Scenario: Every keep of the earlier controller
- GIVEN each case of the earlier controller's cutover tests in which a deploy that displaced a VM of an app with a routed domain keeps that VM, other than the case of a marker that is late
- WHEN the same case runs with the publication confirmed by inference, and again with it confirmed by the gateway
- THEN the previous VM is kept in both

#### Scenario: A route to port 0 keeps the previous VM, as before
- GIVEN a gateway configuration that holds a route of another name to another address on port 0
- WHEN an app is redeployed and its publication is confirmed, by the gateway and again by inference
- THEN the previous VM keeps running in both, as it does with the controller of `87eec25f`

#### Scenario: The registered process changes just before the stop
- GIVEN a deploy whose every other condition holds and whose question to the gateway was answered in its favour
- AND the VM registry has restarted, so that the previous VM's process is no longer the registered one
- WHEN the decision looks the previous VM's process up for the last time
- THEN nothing is sent and the previous VM keeps running

#### Scenario: Confirmed by the gateway where the marker would have been late
- GIVEN a gateway that applies the file at once and writes `applied-config` only after the publication's deadline
- WHEN a redeploy publishes its route and the gateway answers
- THEN the publication is confirmed and the previous VM is stopped when the conditions that design D3 to D7 of `add-serialised-vm-stop` and the requirement of `registry-complete-load` add hold as well
- AND with the setting `off` the same case keeps the previous VM

#### Scenario: A scope id written as zero
- GIVEN a gateway configuration that holds a route of another name to `[fe80::1%0]:80`
- WHEN an app is redeployed and its publication is confirmed
- THEN the previous VM is stopped when every other condition holds, the conditions that design D3 to D7 of `add-serialised-vm-stop` and the requirement of `registry-complete-load` add among them
- AND with a scope id that is not zero in that route the previous VM keeps running

#### Scenario: An earlier gateway binary, under every setting
- GIVEN a gateway binary whose check prints no endpoint, and a deploy whose every condition would hold with the controller of `87eec25f`
- WHEN the app is redeployed with the setting unset, and again with the setting `off`
- THEN the publication is confirmed in both
- AND the previous VM keeps running in both

### Requirement: One more look before the stop can only keep the VM
When a publication was confirmed by the gateway, the deploy SHALL ask the gateway once more after every earlier condition has held and before it reads the registry count. It SHALL send the stop only when that answer passes every check; comes from the instance that confirmed the publication, with a generation not lower; shows the gateway at rest with its most recent reload applied; shows the app's domain served at the new VM's address and port alone; and shows no route declaration that points to the previous VM's address. In every other case, which includes no entry at the socket path, no answer in time and a reload in flight, the deploy SHALL keep the previous VM and SHALL report it by name as possibly still running, with the result of design D7 of `add-serialised-vm-stop`. This condition SHALL NOT replace or relax any other condition, and SHALL NOT be asked when the publication was confirmed by inference. It does not exclude a change of the gateway's table after the instant that the answer describes; that is under "Excluded" in the requirement before this one.

#### Scenario: Nothing changed
- GIVEN a redeploy that replaced VM A with VM B, confirmed by the gateway, and a gateway whose table has not changed since
- WHEN the deploy comes to its stop
- THEN it asks the gateway once, reads the registry count after the answer, and A is stopped when the conditions that design D3 to D7 of `add-serialised-vm-stop` and the requirement of `registry-complete-load` add hold as well

#### Scenario: A route to the previous VM is live just before the stop
- GIVEN a redeploy that replaced VM A with VM B, confirmed by the gateway
- AND a reload that has finished since then has made another hostname point to A's address
- WHEN the deploy comes to its stop
- THEN A keeps running and the deploy names it
- AND with the setting `off` the same case stops A when the conditions that design D3 to D7 of `add-serialised-vm-stop` and the requirement of `registry-complete-load` add hold as well

#### Scenario: A route to the previous VM's address on port 0 is live
- GIVEN the same deploy, and a reload since then that added a route of another name to A's address on port 0
- WHEN the deploy comes to its stop
- THEN A keeps running

#### Scenario: The domain is served elsewhere just before the stop
- GIVEN the same deploy, and a reload since then after which the app's domain is served at another address
- WHEN the deploy comes to its stop
- THEN A keeps running

#### Scenario: A reload is in flight just before the stop
- GIVEN the same deploy, and a gateway that reports a reload in flight when it is asked
- WHEN the deploy comes to its stop
- THEN A keeps running, and the gateway was asked once

#### Scenario: The socket is gone just before the stop
- GIVEN a publication confirmed by the gateway
- WHEN no entry exists at the socket path, or nothing answers within the time limit, when the deploy comes to its stop
- THEN the previous VM keeps running and `applied-config` was not read

#### Scenario: Another instance answers just before the stop
- GIVEN a publication confirmed by the gateway, and a gateway that has restarted since
- WHEN the deploy comes to its stop
- THEN the previous VM keeps running

#### Scenario: The answer is clean and another condition fails
- GIVEN a publication confirmed by the gateway whose table is unchanged, and a registry count of the previous VM that differs from the displacement
- WHEN the deploy comes to its stop
- THEN the previous VM keeps running

#### Scenario: A publication confirmed by inference
- GIVEN a publication confirmed by inference, and a socket that has appeared since
- WHEN the deploy comes to its stop
- THEN the gateway is not asked, and the stop is decided without a question to the gateway, on the body of the publication's own check, and by design D3 to D7 of `add-serialised-vm-stop` and the requirement of `registry-complete-load`

### Requirement: Nothing is written when the gateway already serves the routes
The controller SHALL NOT write the generated file and SHALL NOT signal a reload when all of these hold: the gateway answers and is at rest; its most recent reload was applied; the generated file on disk holds exactly the routes the controller would write; the gateway's declarations from that file are exactly those routes; each of those routes is served alone at its address in the gateway's answer; and a fresh `config check` of the files on disk, which the controller SHALL run after it has that answer and under the publication's deadline, has the digest that is in the answer. The controller SHALL read the generated file for this comparison after it has the answer as well. When any of them does not hold it SHALL publish in the normal way. A publication that ends without a write SHALL hand on the body of that later check, whether or not a deploy is waiting for it, and is a confirmation and nothing more: a stop after it is decided by the same conditions as after any other confirmation.

#### Scenario: An app that can never be published
- GIVEN fifteen published domains and one registry domain under an undeclared apex
- WHEN the reconciler retries twice
- THEN the generated file is not rewritten and the gateway is not reloaded
- AND the gateway's generation is the same after both passes

#### Scenario: A reload is in flight
- GIVEN the file and the live table both hold the routes the controller would write
- AND the gateway reports a reload in flight
- WHEN the controller publishes
- THEN it writes the file and signals a reload

#### Scenario: A shadow that is gone from disk
- GIVEN the gateway has loaded a hand-written drop-in that routes `app.example.com` elsewhere ahead of the generated file
- AND that drop-in has since been deleted without a signal, so the file on disk and the gateway's declarations from the generated file both hold the routes the controller would write
- WHEN the reconciler runs again, with no other event
- THEN it writes the file and signals a reload
- AND the gateway serves `app.example.com` from the generated route

#### Scenario: The gateway's last reload was refused
- GIVEN the file and the live table both hold the routes the controller would write, and the gateway's most recent reload was refused
- WHEN the controller publishes
- THEN it writes the file and signals a reload

#### Scenario: Nothing changed, and a deploy waits
- GIVEN a deploy that replaced VM A with VM B, whose route an earlier pass has already published, and files and a live table that have not changed since
- WHEN the pass that the deploy waits for runs
- THEN nothing is written and no reload is signalled
- AND the body the deploy judges is the body of a `config check` that was run after the gateway's answer
- AND A is stopped when the conditions that design D3 to D7 of `add-serialised-vm-stop` and the requirement of `registry-complete-load` add hold as well

#### Scenario: The disk was clean before the table was
- GIVEN a deploy that replaced VM A with VM B, whose route an earlier pass has already published, and a hand-written drop-in, loaded by the gateway, that routes another name to A's address
- AND the drop-in is removed and a reload that has read the files without it is held before its swap
- AND the controller's pass reads the files, the drop-in is then put back without a signal, and the held reload swaps its table in before the controller asks the gateway
- WHEN the pass continues, and nothing else happens
- THEN the pass writes the file and signals a reload, because the check it runs after the answer has another digest
- AND A keeps running

#### Scenario: A route to the previous VM waits on disk
- GIVEN a deploy that replaced VM A with VM B, and a generated file and a live table that both hold the routes the controller would write
- AND a hand-written drop-in that routes another name to A's address, saved without a signal and not loaded
- WHEN the controller publishes
- THEN it writes the file and signals a reload, because the digests differ
- AND A keeps running, because the check body then shows a route to A

#### Scenario: An edit saved and not applied
- GIVEN an operator has saved a change of a comment in the base file without a signal, and the generated file and the live table both hold the routes the controller would write
- WHEN the reconciler runs twice
- THEN the first pass writes the file and signals a reload
- AND the second pass writes nothing

#### Scenario: A name that is deliberately left out
- GIVEN a registry domain whose name a hand-written drop-in reserves for good, and every other generated route served alone
- WHEN the reconciler retries
- THEN nothing is written, and the publication names that domain as left out

### Requirement: Inference is used only when no entry exists at the socket path
While the gateway still writes `applied-config`, the controller SHALL confirm by the earlier inference (the marker, a fresh check and the publication id) only when its setting is `off`, or the setting is `auto` and no entry of any kind exists at the socket path when the controller asks after putting the file in place. It SHALL decide that without following a symbolic link. An entry that is not a socket, a socket that refuses or times out, a peer outside the gateway unit's control group and a reply that fails its checks SHALL NOT lead to inference. With the setting `required` the controller SHALL NOT use inference. A publication SHALL use one path from that point to its end, and the question before a stop SHALL be asked only for a publication that the gateway confirmed. The setting SHALL govern only how a publication is confirmed and whether that question is asked; another read-only operation of the socket SHALL still be asked when the setting is `off`. A publication confirmed by inference rests, as before this change, on the assumption that only the gateway writes `applied-config`. The gateway SHALL keep writing `applied-config` as before, so that a controller without this change confirms against it.

#### Scenario: A gateway without the socket
- GIVEN a gateway that serves no socket and writes `applied-config`, and the setting `auto`
- WHEN a redeploy publishes its route and the gateway applies it
- THEN the publication is confirmed by the marker
- AND the controller logs that it used inference

#### Scenario: A socket that does not answer
- GIVEN the socket path exists and connections to it time out, and the setting `auto`
- WHEN a redeploy publishes its route
- THEN the publication is unconfirmed and the previous VM keeps running
- AND the marker was not read

#### Scenario: A dangling link at the path
- GIVEN the socket path is a symbolic link to nothing, and the setting `auto`
- WHEN a redeploy publishes its route
- THEN the publication is unconfirmed
- AND the marker was not read

#### Scenario: The socket appears after inference was chosen
- GIVEN no entry at the socket path when the controller asked after the rename, and the setting `auto`
- WHEN a socket appears and answers before the publication and its stop have ended
- THEN the publication is confirmed by the marker
- AND the stop is decided without a question to the gateway, on the body of the publication's own check, and by design D3 to D7 of `add-serialised-vm-stop` and the requirement of `registry-complete-load`, and the socket is not asked

#### Scenario: The socket disappears after it answered
- GIVEN the gateway answered when the count was noted
- WHEN no entry exists at the path for the rest of the wait
- THEN the publication is unconfirmed and the marker was not read

#### Scenario: A socket left behind
- GIVEN a gateway without the socket that writes `applied-config`, the setting `auto`, and at the socket path a socket of the gateway's user on which nobody listens
- WHEN a redeploy publishes its route and the gateway applies it
- THEN the publication is unconfirmed, the marker was not read, and the previous VM keeps running
- AND after that entry is removed the next publication is confirmed by the marker

#### Scenario: The setting off and another operation
- GIVEN the setting `off` and a gateway that serves the socket
- WHEN a publication is confirmed, and a caller then asks another read-only operation through the controller
- THEN the publication was confirmed by the marker, and the socket was asked neither for it nor before its stop
- AND the other operation asked the socket, with the same check of the peer

#### Scenario: The setting required
- GIVEN no socket and the setting `required`
- WHEN a redeploy publishes its route
- THEN the publication is unconfirmed and the previous VM keeps running

#### Scenario: The previous controller against this gateway
- GIVEN a controller that knows only `applied-config`
- WHEN it publishes against a gateway of this change
- THEN `applied-config` holds the digest of the applied configuration, as before

#### Scenario: The gateway is rolled back
- GIVEN a gateway of this change under its unit, and the controller on `auto`
- WHEN the gateway is stopped, the runtime directory is seen to be gone, the previous unit and binary are put back and started
- THEN the next publication is confirmed by the marker
