## ADDED Requirements

### Requirement: The running gateway answers what it serves
The gateway SHALL answer, on a local unix socket, with every route and alias declaration of the configuration it is serving: hostname, kind, source file, backend as written, the backend's address and port or socket path as the gateway parsed it, and a mark on the one declaration that is first choice for its hostname. Exactly one declaration of each hostname SHALL carry the mark, and it SHALL be a route whenever the hostname has a route. The answer SHALL describe the table the gateway is routing new connections with at one instant. When the request names a host, the answer SHALL also give that host's class as `config classify` words it and the declaration that serves it.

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

### Requirement: An answer names the load it comes from
Every answer SHALL carry an instance id chosen at random when the process started, the number of reload attempts that process has started and finished, and the generation, which is the number of the attempt whose configuration is being served, with 0 for the load at startup. The counts SHALL NOT go down, reset or wrap within a process. The gateway SHALL raise the count of started attempts before an attempt reads any configuration file. A reload that is refused SHALL leave the generation and the served table as they were. The answer SHALL name a refused attempt exactly when the most recent finished attempt was refused, with that attempt's number and the kind of refusal as one word from a fixed list, and SHALL NOT carry the loader's message. A reload that loads unchanged files SHALL still give a new generation.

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
- AND the answer holds no text from the configuration

#### Scenario: Unchanged reload
- GIVEN the gateway serves generation 3
- WHEN a reload reads the same files
- THEN the generation is 4, the digest is the same, and no attempt is named as refused

#### Scenario: Restart
- GIVEN an answer from a running gateway
- WHEN the gateway is restarted and asked again
- THEN the instance id differs and the generation is 0

### Requirement: The socket only reads, and only for root and the gateway's own user
No operation of the socket, in this change or added by a later one, SHALL change routing, certificates, configuration, a reload count, the generation or any file. A request for an operation the gateway does not know SHALL get the error `bad_request` and change nothing. The socket SHALL be owned by the gateway's user with mode 0600 from the moment its name exists, in a directory that other users cannot enter. The gateway SHALL read the peer's user id from the kernel before reading a request, and SHALL close the connection of a peer that is neither root nor its own user without reading or writing a byte. When neither a runtime directory nor an explicit socket path is given, the gateway SHALL serve no socket.

#### Scenario: Another local user
- GIVEN a process running as a user that is neither root nor the gateway's user, and a socket that the file system lets it reach
- WHEN it connects to the socket and sends a request
- THEN the connection is closed and it has received nothing

#### Scenario: An operation this gateway does not have
- GIVEN an allowed peer
- WHEN it sends a request with the operation `certificates` to a gateway of this change
- THEN the answer is the error `bad_request`
- AND the reload counts, the generation and the served table are unchanged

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

### Requirement: The gateway takes the socket path only when it is free or provably stale
The gateway SHALL bind the socket only when no entry exists at the path, or the entry is a socket owned by the gateway's user that refuses a connection, in a directory that is not a symbolic link, is owned by the gateway's user and is not writable by group or others. It SHALL remove nothing but such a refused socket. It SHALL NOT follow, replace or remove a symbolic link, a file of another kind, or a socket on which something accepts or which does not answer in time, and in each of those cases it SHALL serve its routes without a socket. It SHALL NOT change a mode by path.

#### Scenario: A stale socket
- GIVEN a socket file at the path, owned by the gateway's user, that no process listens on
- WHEN the gateway starts
- THEN it replaces that entry and answers on the path

#### Scenario: A live listener
- GIVEN another process is listening at the path
- WHEN the gateway starts
- THEN the other process still answers at the path
- AND the gateway serves its routes and no socket

#### Scenario: A symbolic link
- GIVEN the path is a symbolic link to a file outside the directory, or to nothing
- WHEN the gateway starts
- THEN the link and its target are unchanged, and nothing was created at the target
- AND the gateway serves its routes and no socket

#### Scenario: A regular file
- GIVEN the path is a regular file
- WHEN the gateway starts
- THEN the file is unchanged and the gateway serves its routes and no socket

### Requirement: The controller accepts an answer only from the gateway service
Before the controller uses any answer, for the unchanged check, for the count it notes after the rename, for a poll or for the stop, it SHALL read from the kernel the process id of the peer it is connected to and SHALL use the answer only when that process is a process of the gateway's service unit, both before the connection is made and after the answer is read. When it cannot establish this it SHALL treat the answer as no answer. No setting SHALL turn this check off. The controller SHALL NOT treat an answer from another instance as the application of its file; it SHALL note that instance's started count and require a later load from that same instance.

#### Scenario: Another process answers at the path
- GIVEN a process that is not part of the gateway's service listens at the socket path and answers that the wanted route is served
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
The controller SHALL read a reply under one time limit that covers connecting, reading and checking, SHALL stop reading at 8 MiB, SHALL decode nothing before a complete line has arrived, and SHALL decode and check it where a reply of any shape cannot exhaust the controller's memory. It SHALL treat as no answer any reply that is not version 1, lacks a field or has one of another type, has counts that contradict each other, names a refused attempt inconsistently with its counts, holds a route without exactly one parsed backend or an alias with one, or does not mark exactly one declaration per hostname, a route when the hostname has one. It SHALL pass on only the fields it checked. On this path it SHALL compare the addresses the gateway parsed and SHALL NOT parse backend text itself. A name counts as served at an address only when the marked declaration is a route and every route declaration of that name has that address and port. A route whose address the controller cannot compare SHALL count as pointing to the previous VM. Text from a reply that is shown to a person SHALL be cut to a fixed length and cleaned of bytes outside printable ASCII.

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

#### Scenario: A reply built to cost memory
- GIVEN a peer that sends 8 MiB of nested arrays, one that sends bytes slowly without a newline, and one that sends a valid answer with ten thousand unknown fields
- WHEN the controller asks each
- THEN the first two are no answer within the time limit and the controller keeps working
- AND from the third the callers receive the checked fields only

#### Scenario: A declaration with port 0
- GIVEN an operator's route to port 0 in another file, and a redeploy of an unrelated app
- WHEN the gateway applies the redeploy's file
- THEN the publication is confirmed and the previous VM of that app is stopped

### Requirement: The stop is decided and carried out in one step of the reconciler
A deploy SHALL NOT stop a previous VM itself when a route was published for it. The reconciler, which alone starts publications, SHALL decide and carry out that stop in one step during which it starts no publication, and SHALL run the step only when no publication is in flight. In that step it SHALL take the final statement of what is served: when the latest publication was confirmed by the gateway, by asking the gateway then, and accepting only an answer from that publication's instance with a generation not lower than it; when it was confirmed by inference, the body of that latest publication. It SHALL stop the VM only if in that statement the app's domain is served at the new VM's address and port alone and no route declaration points to the previous VM's address on any port, and if the registry count and epoch of the previous VM, read after it, equal those of the displacement. When the latest publication is not confirmed, when no such statement is obtained, or when any condition fails, the previous VM SHALL keep running and the deploy SHALL name it. The other conditions of the binding rule in `gateway-certs` SHALL still apply.

#### Scenario: A publication is asked for while the step runs
- GIVEN a confirmed publication for a deploy that replaced VM A with VM B, and the stop step paused after its final answer
- WHEN another registry write asks for a publication
- THEN no file is written and no reload is signalled until the step has returned
- AND that publication runs afterwards

#### Scenario: A later publication is already running
- GIVEN B replaced A and was confirmed, and C replaced B, with C's publication in flight when B's deploy asks for its stop
- WHEN C's publication ends confirmed and the name is served at C
- THEN A keeps running and B's deploy names it
- AND C's deploy stops B

#### Scenario: A later publication is only queued
- GIVEN B replaced A and was confirmed, and a further publication is queued and not started when B's deploy asks for its stop
- WHEN the step runs
- THEN A is stopped on an answer taken in the step
- AND the queued publication starts after that

#### Scenario: The latest publication is not confirmed
- GIVEN a deploy that holds a confirmation, and a later publication that ended unconfirmed
- WHEN the deploy asks for its stop
- THEN the previous VM keeps running

#### Scenario: A confirmation by inference that is no longer the latest
- GIVEN a publication confirmed by inference whose reply reaches the deploy late
- AND a later publication, also confirmed by inference, in which the app's domain is no longer routed
- WHEN the deploy asks for its stop
- THEN the previous VM keeps running

#### Scenario: A reference appears after the confirmation
- GIVEN a confirmed publication for a deploy that replaced VM A with VM B
- AND before the stop a reload makes another hostname point to A's address
- WHEN the step runs
- THEN A keeps running

#### Scenario: No answer at the stop
- GIVEN a publication confirmed by the gateway
- WHEN the gateway does not answer in the step, or the answer comes from another instance
- THEN the previous VM keeps running and the deploy names it

### Requirement: A domain edit changes the registry row as it is
Setting or removing an app's domain SHALL change only the domain of the app's registry row as that row is at the moment of the write, and SHALL keep the service VM and every other field the row then has. It SHALL NOT write back a service VM that it read earlier.

#### Scenario: A domain edit that began before a deploy
- GIVEN a domain edit for an app has read the app's row, which names VM A
- AND a deploy then replaces A with B, is confirmed, and has read the registry count of A for the last time
- WHEN the domain edit writes
- THEN the row names B with the new domain
- AND the count of A is unchanged and no route to A is rendered afterwards

#### Scenario: The other fields of the row
- GIVEN an app whose row holds a guest kind, a guest pin, an image digest and an image path
- WHEN its domain is set and then removed
- THEN those four fields are as they were

### Requirement: Nothing is written when the gateway already serves the routes
The controller SHALL NOT write the generated file and SHALL NOT signal a reload when all of these hold: the gateway answers and is at rest; its most recent reload was applied; the generated file on disk holds exactly the routes the controller would write; the gateway's declarations from that file are exactly those routes; and each of those routes is served alone at its address in the gateway's answer. When any of them does not hold it SHALL publish in the normal way.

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

### Requirement: Inference is used only when no entry exists at the socket path
While the gateway still writes `applied-config`, the controller SHALL confirm by the earlier inference (the marker, a fresh check and the publication id) only when its setting is `off`, or the setting is `auto` and no entry of any kind exists at the socket path when the controller asks after putting the file in place. It SHALL decide that without following a symbolic link. An entry that is not a socket, a socket that refuses or times out, a peer that is not the gateway service and a reply that fails its checks SHALL NOT lead to inference. With the setting `required` the controller SHALL NOT use inference. A publication SHALL use one path from that point to its end. The gateway SHALL keep writing `applied-config` as before, so that a controller without this change confirms against it.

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
- THEN the publication is confirmed by the marker, and the stop is decided on that publication's body

#### Scenario: The socket disappears after it answered
- GIVEN the gateway answered when the count was noted
- WHEN no entry exists at the path for the rest of the wait
- THEN the publication is unconfirmed and the marker was not read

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
