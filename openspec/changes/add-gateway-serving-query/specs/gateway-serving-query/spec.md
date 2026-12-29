## ADDED Requirements

### Requirement: The running gateway answers what it serves
The gateway SHALL answer, on a local unix socket, with every route and alias declaration of the configuration it is serving: hostname, kind, source file, backend as written, the backend's address and port or socket path as the gateway parsed it, and a mark on the one declaration that is first choice for its hostname. The answer SHALL describe the table the gateway is routing with at one instant. When the request names a host, the answer SHALL also give that host's class as `config classify` words it and the declaration that serves it.

#### Scenario: Two declarations of one name
- GIVEN `app.example.com` is declared as a route in `gateway.d/apps.toml` and as an alias in `gateway.toml`
- WHEN the gateway is asked what it serves
- THEN both declarations are listed with their source files
- AND only the route is marked as serving
- AND a request for `app.example.com` reaches that route's backend

#### Scenario: One address, two spellings
- GIVEN a route whose backend is written `[::ffff:10.0.0.2]:3000`
- WHEN the gateway is asked what it serves
- THEN that declaration's address is `10.0.0.2` and its port is `3000`

#### Scenario: A host served by fallthrough
- GIVEN an apex with `fallthrough = "parked"` and no route or alias for `x.example.com`
- WHEN the gateway is asked about the host `x.example.com`
- THEN the class is `parked` and no declaration is named as serving it

### Requirement: An answer names the load it comes from
Every answer SHALL carry an instance id chosen when the process started, the number of reload attempts that process has started and finished, and the generation, which is the number of the attempt whose configuration is being served, with 0 for the load at startup. The gateway SHALL raise the count of started attempts before an attempt reads any configuration file. A reload that is refused SHALL leave the generation and the served table as they were, and the answer SHALL name the refused attempt and its reason. A reload that loads unchanged files SHALL still give a new generation.

#### Scenario: A reload that had already read the old file
- GIVEN a reload is in progress and has read the files
- AND a new route file is then put in place, the started count is read as `s`, and a reload is signalled
- WHEN the gateway is asked repeatedly
- THEN no answer with a generation of `s` or less shows the new route
- AND an answer with a generation above `s` follows and shows it

#### Scenario: Refused reload
- GIVEN the gateway serves a route at generation 3
- WHEN a reload reads a configuration the gateway refuses
- THEN the generation is still 3 and the route is still served
- AND the answer names attempt 4 as refused, with the reason

#### Scenario: Unchanged reload
- GIVEN the gateway serves generation 3
- WHEN a reload reads the same files
- THEN the generation is 4 and the digest is the same

#### Scenario: Restart
- GIVEN an answer from a running gateway
- WHEN the gateway is restarted and asked again
- THEN the instance id differs and the generation is 0

### Requirement: The socket only reads, and only for root and the gateway's own user
The socket SHALL offer no request that changes routing, certificates, configuration or any file. It SHALL be owned by the gateway's user with mode 0600, in a directory that other users cannot enter. The gateway SHALL read the peer's user id from the kernel before reading a request, and SHALL close the connection of a peer that is neither root nor its own user without reading or writing a byte. When neither a runtime directory nor an explicit socket path is given, the gateway SHALL serve no socket.

#### Scenario: Another local user
- GIVEN a process running as a user that is neither root nor the gateway's user
- WHEN it connects to the socket and sends a request
- THEN the connection is closed and it has received nothing

#### Scenario: A request that is not the reading request
- GIVEN an allowed peer
- WHEN it sends a request with an unknown operation
- THEN the answer is an error
- AND the generation and the served table are unchanged

### Requirement: The socket cannot stall or stop the gateway
Serving the socket SHALL NOT take a lock that the proxy path takes, and SHALL NOT hold the publisher's lock across file or network work. The gateway SHALL serve at most four socket connections at a time, SHALL drop a connection whose request does not arrive within one second or exceeds 512 bytes, and SHALL drop a connection whose answer is not taken within two seconds. A socket that cannot be created, or that fails later, SHALL NOT stop the gateway or delay its start.

#### Scenario: Clients that hang
- GIVEN one client that connects and sends nothing, and one that sends a request and never reads
- WHEN proxied requests arrive and a reload is signalled
- THEN the proxied requests are answered and the reload is applied
- AND both clients are dropped inside their limits

#### Scenario: No runtime directory
- GIVEN the gateway is started without a runtime directory and without a socket path
- WHEN it starts
- THEN it serves its routes
- AND no socket exists

### Requirement: The controller confirms a publication by asking the gateway
After it has put a generated route file in place, the controller SHALL ask the gateway and note its instance and its count of started reloads, then signal the reload. It SHALL treat the file as applied only on an answer from that instance whose generation is greater than the noted count, or on an answer from another instance. It SHALL judge which names are served on that answer. On this path the controller SHALL NOT read `applied-config`, the publication id, or a second `config check`. When the gateway reports that a reload started after the noted count was refused and no reload is in flight, the controller SHALL end the publication as unconfirmed without waiting for the deadline. A publication that is not confirmed SHALL be retried, and SHALL NOT cause any VM to be stopped.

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
- THEN the publication ends unconfirmed as soon as the gateway reports the refusal
- AND the controller log carries the gateway's reason

#### Scenario: The gateway restarts while the controller waits
- GIVEN a publication waiting for its reload
- WHEN the gateway restarts and its new instance serves the new route
- THEN the publication is confirmed on the new instance's answer

#### Scenario: The socket stops answering
- GIVEN the gateway answered when the counter was noted
- WHEN it gives no further answer until the deadline
- THEN the publication is unconfirmed
- AND `applied-config` was not read

### Requirement: An answer is used whole or not at all
The controller SHALL treat as no answer any reply that is larger than 8 MiB, is not version 1, lacks a field, has counters that contradict each other, or holds a route declaration without exactly one parsed backend. On this path it SHALL compare the addresses the gateway parsed and SHALL NOT parse backend text itself. A declaration whose address it cannot compare SHALL count as pointing to the previous VM.

#### Scenario: A host without a backend
- GIVEN an answer in which one route declaration has neither an address nor a socket path
- WHEN the controller reads it
- THEN the publication is not confirmed on it

### Requirement: A previous VM is stopped on an answer taken at the stop
When confirmation came from the gateway, a deploy SHALL ask the gateway again while it holds the lock on the previous VM, immediately before stopping it. It SHALL stop the VM only if that answer comes from the confirming instance with a generation not lower than the confirmed one, or from another instance, and in it the app's domain is served at the new VM's address and port alone and no route declaration points to the previous VM's address on any port. Without such an answer the previous VM SHALL keep running. The other conditions of the binding rule in `gateway-certs` SHALL still apply.

#### Scenario: A reference appears after the confirmation
- GIVEN a confirmed publication for a deploy that replaced VM A with VM B
- AND before the stop a reload makes another hostname point to A's address
- WHEN the deploy decides
- THEN A keeps running

#### Scenario: No answer at the stop
- GIVEN a confirmed publication
- WHEN the gateway does not answer at the stop
- THEN the previous VM keeps running and the deploy names it

### Requirement: Nothing is written when the gateway already serves the routes
When the gateway answers, reports no reload in flight, the generated file on disk holds exactly the routes the controller would write, and the gateway's declarations from that file are exactly those routes, the controller SHALL NOT write the file and SHALL NOT signal a reload.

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

### Requirement: Inference is used only when the socket does not exist
While the gateway still writes `applied-config`, the controller SHALL confirm by the earlier inference (the marker, a fresh check and the publication id) only when its setting is `off`, or the setting is `auto` and the socket path does not exist when the controller asks after putting the file in place. A socket that exists and refuses, times out or answers badly SHALL NOT lead to inference. With the setting `required` the controller SHALL NOT use inference. A publication SHALL use one path from that point to its end. The gateway SHALL keep writing `applied-config` as before, so that a controller without this change confirms against it.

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

#### Scenario: The setting required
- GIVEN no socket and the setting `required`
- WHEN a redeploy publishes its route
- THEN the publication is unconfirmed and the previous VM keeps running

#### Scenario: The previous controller against this gateway
- GIVEN a controller that knows only `applied-config`
- WHEN it publishes against a gateway of this change
- THEN `applied-config` holds the digest of the applied configuration, as before
