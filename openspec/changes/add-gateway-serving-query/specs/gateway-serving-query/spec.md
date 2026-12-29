## ADDED Requirements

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
No operation of the socket, in this change or added by a later one, SHALL change routing, certificates, configuration, a reload count, the generation or any file. A request for an operation the gateway does not know SHALL get the error `bad_request` and change nothing. The socket SHALL have mode 0600 and the gateway's user as owner from the moment its name exists. The gateway SHALL read the peer's user id from the kernel before reading a request, and SHALL close the connection of a peer that is neither root nor its own user without reading or writing a byte. When neither a runtime directory nor an explicit socket path is given, the gateway SHALL serve no socket. This requirement does not promise that other users cannot enter the socket's directory; the mode of the socket and the check of the peer are what is relied on.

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
Before the controller uses any answer, for the unchanged check, for the count it notes after the rename, for a poll or in the stop step, it SHALL read from the kernel the process id of the peer it is connected to and SHALL use the answer only when that number is among the processes of the gateway unit's control group, both before the connection is made and after the answer is read. When it cannot establish this it SHALL treat the answer as no answer, and SHALL NOT treat it as a missing socket. No setting SHALL turn this check off. The controller SHALL NOT treat an answer from another instance as the application of its file; it SHALL note that instance's started count and require a later load from that same instance. The gateway SHALL start no process while it serves, and SHALL keep its listening socket and its lock file closed across any program start. This requirement identifies the gateway process only while the unit runs one start command, a reload command that does not listen, the default kill mode and no delegation; it does not cover a listener inherited from a process that has died and whose number a process of the unit has since received.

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
- THEN the unit's control group holds exactly one process
- AND its listening socket and its lock file are marked to be closed when a program is started

### Requirement: The controller confirms a publication by asking the gateway
After it has put a generated route file in place, the controller SHALL ask the gateway and note its instance and its count of started reloads, then signal the reload. It SHALL judge an answer only when the gateway is at rest. It SHALL treat the file as applied only on an answer from the noted instance, at rest, whose most recent attempt was applied and whose generation is greater than the noted count. When the gateway, at rest, names a refused attempt above the noted count, the controller SHALL end the publication as unconfirmed without waiting for the deadline. It SHALL judge which names are served on the answer that showed the file applied. On this path, after the rename, the controller SHALL NOT read `applied-config` or the publication id, and SHALL NOT run a second `config check`. A publication that is not confirmed SHALL be retried, and SHALL NOT cause any VM to be stopped. The result of a publication SHALL say by which path it was confirmed.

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

#### Scenario: The live table already looks right
- GIVEN the gateway serves `app.example.com` from VM A, while a reload that has read a file routing it to VM B is still in progress
- AND a deploy replaces B with A and puts a file in place that routes the name to A
- WHEN the controller asks before that reload and the one after it have finished
- THEN the publication is not confirmed on that answer
- AND B is not stopped until an answer with a generation above the noted count shows the name at A and nothing at B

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
- WHEN the controller's next answer shows generation 7 and no refused attempt
- THEN the file counts as applied

#### Scenario: A refusal while another reload runs
- GIVEN the controller noted a started count of 5 and the gateway refused attempt 6
- WHEN an answer shows attempt 7 in flight
- THEN the controller decides nothing on that answer and asks again

#### Scenario: Applied, with a name left out
- GIVEN a publication for a redeploy of `app.example.com`
- WHEN the gateway applies the file and its answer shows another route declaration of that name at another address
- THEN the publication is confirmed and names `app.example.com` as left out
- AND the deploy is pending and its previous VM keeps running

#### Scenario: The socket stops answering
- GIVEN the gateway answered when the count was noted
- WHEN it gives no further answer until the deadline
- THEN the publication is unconfirmed
- AND `applied-config` was not read

### Requirement: An answer is used whole or not at all
The controller SHALL read a reply under one time limit that covers connecting, reading and checking, SHALL stop reading at 8 MiB, SHALL decode nothing before a complete line has arrived, and SHALL decode and check it where a reply of any shape cannot exhaust the controller's memory. It SHALL accept every answer that a gateway serving a configuration its loader accepts can give, including an apex with the `sites` fallthrough, a hostname of up to 507 bytes and a route to port 0. It SHALL treat as no answer any reply that is not version 1; lacks a field or has one of another type; writes a key twice in an object it checks; has counts that contradict each other or lie outside 0 to 2^63 − 1; names a refused attempt inconsistently with its counts or with a kind outside the five words; has no apex, an apex twice, or a declaration under no apex; has an empty backend; holds a route without exactly one parsed backend or an alias with one; or marks as serving, for any hostname, anything but its first route declaration, or its first alias when it has no route. It SHALL pass on only the fields it checked. On this path it SHALL compare the addresses the gateway parsed and SHALL NOT parse the backend text of an answer. A name counts as served at an address only when the marked declaration is a route and every route declaration of that name has that address and port. A route whose address the controller cannot compare SHALL count as pointing to the previous VM. Text from a reply that is shown to a person SHALL be cut to a fixed length and cleaned of bytes outside printable ASCII.

#### Scenario: A configuration with everything the loader accepts
- GIVEN a gateway whose configuration holds an apex with `fallthrough = "sites"`, a hostname longer than 253 bytes, an alias behind a route, two identical routes of one name, a unix route, a route to port 0 and an address written as IPv4-mapped IPv6
- WHEN an app under another apex of that gateway is redeployed
- THEN the unchanged check, the count noted after the rename, the confirmation and the stop each use the gateway's answer
- AND the previous VM is stopped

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
- WHEN a deploy of that name is decided on either
- THEN the previous VM keeps running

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

#### Scenario: A reply built to cost memory
- GIVEN a peer that sends 8 MiB of nested arrays, one that sends a complete line of deeply nested arrays, one that sends bytes slowly without a newline, and one that sends a valid answer with ten thousand unknown fields
- WHEN the controller asks each, with three deploys waiting for the result
- THEN the first three are no answer within the time limit and the controller keeps working
- AND from the fourth the callers receive the checked fields only

#### Scenario: A source that is too long, and one that is unclean
- GIVEN an answer in which one source is 2,000 bytes, and another answer in which a conflicting declaration's source is 600 bytes with control characters
- WHEN the controller reads them
- THEN the first is no answer
- AND from the second a deploy's output shows that source cut to 255 bytes with the control characters replaced

### Requirement: A stop needs every condition the earlier controller needed
A deploy SHALL keep its previous VM whenever one of the conditions fails on which the controller of commit `87eec25f` keeps it: the publication after the deploy's registry write is not confirmed, or left the domain out; the new VM's address is not known; in that publication's own result the domain is not served at the new VM's address and port by every route declaration of the name, or a route declaration points to the previous VM's address, or a host entry is incomplete; the previous VM was named by another entry at the write; the process registered for the previous VM is not the one whose state was read, or is not running; or the registry count or epoch of the previous VM, read last, differs from the displacement. With the setting `off`, and whenever a publication is confirmed by inference, these SHALL be the same checks on the same kind of evidence as in that controller. When a publication is confirmed by the gateway, the evidence that the files were applied SHALL be the gateway's answer in place of the marker, and every other condition SHALL stand.

Excluded. This requirement and the next two do not promise that no sequence of events can stop a VM that is still routed. They do not cover: a route to the previous VM saved into the gateway's configuration, by an operator or a tool outside the controller, after the stop step has checked the files; a VM that an operator adopts before the deploy that created it has committed, and that another deploy then displaces (bead `mjolnir-k9rm`); a stop that was sent and not seen to finish, which may take effect at any later time; who wrote `applied-config` when a publication is confirmed by inference; a kept VM, which nothing stops later (bead `mjolnir-migo`); an app without a domain, whose previous VM is stopped at once as before; the health of the new VM, connections opened under an earlier table, and the reuse of an address.

#### Scenario: Every keep of the earlier controller
- GIVEN each case of the earlier controller's cutover tests in which the previous VM is kept
- WHEN the same case runs with the publication confirmed by inference, and again with it confirmed by the gateway
- THEN the previous VM is kept in both

#### Scenario: The publication's own result shows a route to the previous VM
- GIVEN a publication confirmed by the gateway whose answer holds a route of another name to the previous VM's address
- AND that route is gone from the gateway and from disk a moment later
- WHEN the deploy decides
- THEN the previous VM keeps running

#### Scenario: Confirmed by the gateway where the marker would have been late
- GIVEN a gateway that applies the file at once and writes `applied-config` only after the publication's deadline
- WHEN a redeploy publishes its route and the gateway answers
- THEN the publication is confirmed and the previous VM is stopped
- AND with the setting `off` the same case keeps the previous VM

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

### Requirement: Nothing is written when the gateway already serves the routes
The controller SHALL NOT write the generated file and SHALL NOT signal a reload when all of these hold: the gateway answers and is at rest; its most recent reload was applied; the generated file on disk holds exactly the routes the controller would write; the gateway's declarations from that file are exactly those routes; and each of those routes is served alone at its address in the gateway's answer. When any of them does not hold it SHALL publish in the normal way. A publication that ends without a write is confirmed and nothing more: it SHALL NOT by itself permit a stop, which is decided in the stop step on the files and the answer of that step.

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

#### Scenario: Nothing was written, and a route to the previous VM waits on disk
- GIVEN a deploy that replaced VM A with VM B and whose publication ended without a write, because the gateway already served the routes
- AND a hand-written drop-in that routes another name to A's address, saved without a signal and not loaded
- WHEN the deploy asks for its stop
- THEN A keeps running

#### Scenario: A name that is deliberately left out
- GIVEN a registry domain whose name a hand-written drop-in reserves for good, and every other generated route served alone
- WHEN the reconciler retries
- THEN nothing is written, and the publication names that domain as left out

### Requirement: Inference is used only when no entry exists at the socket path
While the gateway still writes `applied-config`, the controller SHALL confirm by the earlier inference (the marker, a fresh check and the publication id) only when its setting is `off`, or the setting is `auto` and no entry of any kind exists at the socket path when the controller asks after putting the file in place. It SHALL decide that without following a symbolic link. An entry that is not a socket, a socket that refuses or times out, a peer outside the gateway unit's control group and a reply that fails its checks SHALL NOT lead to inference. With the setting `required` the controller SHALL NOT use inference. A publication SHALL use one path from that point to its end, and its stop step SHALL use the same path. The setting SHALL govern only how a publication is confirmed and how its stop is decided; another read-only operation of the socket SHALL still be asked when the setting is `off`. A publication confirmed by inference rests, as before this change, on the assumption that only the gateway writes `applied-config`. The gateway SHALL keep writing `applied-config` as before, so that a controller without this change confirms against it.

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
- AND the stop step reads the marker again and does not ask the socket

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
- THEN the publication was confirmed by the marker and the socket was not asked for it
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
