# Design

Revision 1. Line numbers refer to commit `0b0029e3`. "The cutover rule" means design D8 of the archived change [`add-gateway-apex-certs`](../archive/2026-12-29-add-gateway-apex-certs/design.md): a deploy stops the VM it replaced only when the gateway has applied a configuration in which the app's domain points to the new VM and no host points to the previous one. That rule and its registry conditions ("fact 1" and "fact 2" there) are not changed here. This change replaces how the controller learns that the gateway has applied the configuration.

## What exists

The gateway has one task that owns every change of the live route table, `run_publisher` (`native/mjolnir_gateway/src/main.rs:1795`). A SIGHUP is received in the accept loop, which calls `reload.notify_one()` (`main.rs:2484`, `2544`). The publisher wakes on `reload.notified()` and runs `reload_from_disk` to its end before it looks for the next wake-up (`main.rs:1812–1815`). `reload_from_disk` reads the files (`main.rs:1860–1863`), builds a table, and swaps it in (`main.rs:1898`). A load that fails keeps the previous table (`main.rs:1870–1879`). After a swap the gateway writes the digest of the loaded files to `applied-config` (`src/publish.rs:131`).

The controller writes `gateway.d/apps.toml` with a new publication id in a comment (`lib/mjolnir/gateway/routes.ex:186–191`), validates the candidate with `config check --replace` (`lib/mjolnir/gateway/publisher.ex:135–154`), renames it, runs `systemctl reload`, and then polls: it reads `applied-config`, runs `config check` again over the files on disk, and treats the publication as confirmed when the marker equals the digest of that fresh check and the file still carries its id or a later one (`publisher.ex:241–274`). The deploy then decides the stop on the host list of that fresh check (`lib/mjolnir/deploy/runtime.ex:578–616`).

The fresh check is a second process reading the files at a later moment. Everything it says about the running gateway is an inference joined by a digest.

## Spike q1: can a query after SIGHUP be tied to the reload it caused?

**Verdict: go, with a counter of reload attempts. The digest alone is not enough, and the counter alone is not enough. An answer carries both.**

The controller does not need the reload that *its* signal caused. It needs a weaker and exact fact: the table now live was loaded by a reload that began after the route file was put in place. Three properties of the present code give that.

1. *Loads are strictly one after another.* Only the publisher task swaps the table, and it awaits one `reload_from_disk` to its end inside the `select!` arm (`main.rs:1812–1815`). There is no second writer of `routes` (`main.rs:1898` is the only `routes.store`).
2. *A signal is never lost and never joins a load already running.* `Notify::notify_one` stores one permit when nobody is waiting, and nobody is waiting while a load runs, because the `Notified` future is created anew at each turn of the loop. So a signal that arrives during a load starts one more load after it. Tokio's signal stream may merge several signals into one event, but an event is always delivered after the last signal it stands for. The handler is registered before the first load (`main.rs:2235–2239`), so the same holds from the first instant of the process.
3. *A load reads the files after it begins.* The read is the first thing `reload_from_disk` does (`main.rs:1854–1863`).

From these: let the gateway count reload attempts, raising the counter before the attempt reads any file, and report with each answer the number of attempts started and the number of the attempt whose table is live. If the controller reads `started = s` after it renamed the file, then every attempt numbered above `s` began after that read, so after the rename, so it read the new file or a later one. Because of property 2 the controller's SIGHUP is followed by such an attempt. An answer whose live table comes from an attempt numbered above `s` is therefore the fact the controller needs.

Why not the digest alone. Loading the same bytes twice gives the same digest, so a digest cannot tell an earlier load from a later one. That is the reason the present design writes a publication id into the file. It also cannot show a load in flight. Example, which the content of the table cannot rule out either: the live table routes H to VM A; the file on disk routes H to B and a reload that has already read it is stalled; a deploy now moves H back to A and renames a file that routes H to A. The live table already shows "H to A, nothing to B", yet the stalled reload will put "H to B" live a moment later. Only the counter shows that the live table is older than the rename.

Why not the counter alone. It says when, not what. The answer must also carry the table.

Evidence that was run: the existing tests of properties 1 and 2 pass at `0b0029e3` (`cargo test -p mjolnir-gateway --test live_gateway`, five selected tests, 6.4 s): `t04_a_signal_during_a_reload_is_applied_afterwards`, `t05_marker_after_a_burst_of_forty_signals`, `t05_marker_keeps_the_live_digest_after_a_rejected_reload`, `t13_reload_signal_during_startup_is_applied_once_the_gateway_is_ready`, `t13_two_reload_signals_100_ms_apart_order_one_certificate`. No prototype of the counter was built: it is two integers written by the one task that already orders the loads. The first gateway task (G2) is the test that would prove the verdict wrong, and if it cannot be made to pass the build stops there.

One limit, stated so nobody relies on more: a signal that has been delivered but whose attempt has not begun is invisible. The answer says "no reload in flight" although one is about to start. That attempt reads the files after the answer, so it cannot bring back older content. D10 depends on exactly this.

## D1. What an answer says

An answer is one JSON object:

```json
{"v": 1,
 "instance": "5f0c9a1e7b3d4c2a9e8f7a6b5c4d3e2f",
 "reload": {"started": 7, "finished": 7, "rejected": null},
 "applied": {
   "generation": 7,
   "digest": "<64 lowercase hex>",
   "apexes": [{"suffix": "example.com", "fallthrough": "none"}],
   "hosts": [
     {"fqdn": "app.example.com", "kind": "route", "source": "gateway.d/apps.toml",
      "backend": "10.0.0.2:3000", "serving": true, "tcp": {"ip": "10.0.0.2", "port": 3000}},
     {"fqdn": "call.example.com", "kind": "route", "source": "gateway.d/call.toml",
      "backend": "unix:/run/mjolnir-call/ingress.sock", "serving": true,
      "unix": "/run/mjolnir-call/ingress.sock"},
     {"fqdn": "app.example.com", "kind": "alias", "source": "gateway.toml",
      "backend": "<node id>", "serving": false}]},
 "host": {"name": "app.example.com", "class": "local", "apex": "example.com",
          "serving": {"fqdn": "app.example.com", "kind": "route", "source": "gateway.d/apps.toml"}}}
```

- `instance`: 32 hex characters from the system random source, chosen once when the process starts. Two processes never share one.
- `reload.started`, `reload.finished`: how many reload attempts this process has begun and ended. `started` is raised before the attempt opens any configuration file. `finished` is raised when the attempt has either swapped its table in or been refused. `finished` is `started` or `started - 1`. "No reload in flight" means they are equal.
- `applied.generation`: the number of the attempt whose configuration is being served. `0` is the load at startup. A refused reload leaves it as it was. A reload that loads the same bytes still gives a new generation, because what the number means is "these files were read after that attempt began". Generations therefore grow but are not consecutive.
- `reload.rejected`: `{"attempt": n, "reason": "<at most 512 bytes>"}` for the most recent refused attempt when `n` is greater than `applied.generation`, otherwise `null`. The reason is the loader's own message, the one it logs today.
- `applied.digest`: the same digest that `config check --json` prints and that `applied-config` holds. It lets an operator see whether the files on disk are the ones loaded.
- `applied.hosts`: every accepted `[[route]]` and `[[alias]]`, in the order and with the four fields that `config check --json` prints (`fqdn`, `kind`, `source`, `backend` as written). Two things are added by the gateway. `serving` is true on the one declaration that is first choice for its hostname, which is the route that `RouteTable::classify_host` returns, or the alias when no route has that name. An alias behind a route has `serving: false`; it stays the route's fallback when the backend cannot be dialled, as today. The endpoint is given as the gateway parsed it: `tcp` with the canonical address (an IPv4-mapped IPv6 address is given as dotted IPv4, and `scope` is present only when an IPv6 scope id is not zero) and the port, or `unix` with the path. An alias has neither.
- `applied.apexes`: suffix and fallthrough of each `[[domain]]`.
- `host`: present only when the request named a host. `class` is the word `config classify` prints (`local`, `iroh`, `parked`, `reject`), computed with `classify_host` on the same table. `serving` identifies the declaration that serves it, or is `null` when the name is served by an apex fallthrough or rejected. `apex` is the matched suffix or `null`.

Across a process restart the instance changes, the counters start at zero and the generation is `0`. The table of a new instance was loaded when that process started.

*Rejected: reporting the digest only, over a socket instead of a file.* It keeps the publication id and the second check, for the reasons in the spike.
*Rejected: a single number that counts successful swaps.* The controller could not tell "not reloaded yet" from "reloaded and refused", and would wait ten seconds for a refusal the gateway already knows about.

## D2. Transport, framing and version

A unix stream socket. One request and one answer per connection. The request is one line of JSON ending in a newline, at most 512 bytes: `{"v":1,"op":"serving"}` or `{"v":1,"op":"serving","host":"app.example.com"}`. The answer is one line of JSON ending in a newline, after which the gateway closes the connection.

There is one operation. It reads. A request that is not valid JSON, has another `op`, or has a `host` that is not a string of at most 253 bytes gets `{"v":1,"error":"bad_request"}`. A request with a `v` other than 1 gets `{"v":1,"error":"unsupported_version"}`. An answer that would be larger than 8 MiB is replaced by `{"v":1,"error":"too_large"}`.

Version 1 may gain fields. A reader ignores keys it does not know. A field is never removed or given another meaning without a new `v`. The controller treats an answer with another `v` as no answer.

*Rejected: HTTP on the socket.* It would put a second HTTP server, with its parser, into the process that faces the internet, to carry one message.
*Rejected: a file with the table, written by the gateway.* That is the marker again: a file can be out of date, and writing it safely is the crash-consistency work this campaign is removing.
*Rejected: a TCP port on loopback, or an abstract socket.* Any local user could connect, and nothing in the file system would say who owns it.
*Rejected: asking for one host at a time only.* The cutover rule needs "no declaration points to the previous VM", which is a statement about the whole table, and several requests would not be one instant.

## D3. One instant per answer, and the same table the proxy uses

The publisher keeps a small status: the two counters, the last refusal, and a prepared copy of `applied` for the live table. It changes the status in two places only: where an attempt begins (raise `started`), and where it ends. At the end of a successful attempt the publisher, holding the status lock, stores the new route table and the new catalog, replaces the prepared `applied` and raises `finished`. A refused attempt records the refusal and raises `finished` under the same lock. The lock is held for a few memory writes and never across file or network work. In this release the `applied-config` steps of `publish::publish` stay around that critical section as they are.

A request takes the same lock, copies the counters and takes a reference to the prepared `applied`, and releases it. Everything else, including classifying a named host and writing to the socket, happens after the lock is released. So an answer is one instant: its table is the table that every request arriving after it is routed with, until the next swap, and its counters are the counters of that instant.

The `applied` part is built once per load, in the blocking section that already builds the table, from the same `LoadedConfig`. `serving` is computed by asking the built table, not by repeating its rule.

The proxy path does not take this lock. It keeps reading the route table through `ArcSwap` as it does today (`main.rs:1083`).

*Rejected: answering from a fresh load of the files.* That is `config check` again.
*Rejected: reading two separate atomics and the table without a lock.* The "no reload in flight" test of D10 would then need a rule about read order that the next person to touch it could break without a test failing.

## D4. Where the socket is, and who may ask

The gateway runs as `User=mjolnir`. The controller runs as root.

- Path: `$RUNTIME_DIRECTORY/serving.sock`. The unit gains `RuntimeDirectory=mjolnir-gateway` and `RuntimeDirectoryMode=0750`, so in production the path is `/run/mjolnir-gateway/serving.sock`, in a directory `mjolnir:mjolnir 0750` that systemd creates empty at each start and removes at stop. `MJOLNIR_GATEWAY_SERVING_SOCKET` overrides the path (tests, development). With neither variable set the gateway serves no socket. A copy of the binary started by hand therefore never takes the production path by accident.
- The socket is owned by the gateway's user with mode `0600`. Its directory is not readable or searchable by others, so there is no moment between bind and mode change at which another user can reach it.
- On every connection, before reading anything, the gateway reads the peer's credentials from the kernel (`SO_PEERCRED`, `getpeereid` on macOS). It serves a peer whose user id is 0 or equal to its own. Any other peer is closed with nothing read and nothing written. Its own user id is allowed so that tests, which do not run as root, and `sudo -u mjolnir mjolnir-gateway serving` work. A process with the gateway's user id could already read the gateway's files and memory.
- What a wrong peer learns: nothing from the socket. If a mistake in the modes let it connect, it would still get no byte. What an allowed peer learns is hostnames, backend addresses and ports, source file names, the digest and the loader's message for a refused reload. The first three are in `gateway.d/apps.toml`, which is mode 0644 today.
- The controller connects to the configured path (`:gateway_serving_socket`, `MJOLNIR_GATEWAY_SERVING_SOCKET`, default `/run/mjolnir-gateway/serving.sock`), sends the fixed request line and reads. It never sends anything that depends on what it read.

What the controller trusts, said plainly. Today the gateway user contributes one fact to the stop decision, the 64 characters in `applied-config`; the host list comes from a root-run check of root-owned files. With the socket the host list comes from the gateway process. A gateway that is compromised could claim a table it does not serve. What that buys an attacker is bounded by the cutover rule: at most, a deploy stops the one VM it displaced, and only when the registry conditions hold. The same attacker already controls where every request goes. The controller reads at most 8 MiB, decodes it with string keys, checks every field before use (D7), compares values and never uses one as a path, a command or an atom.

*Rejected: a group that both services share.* It adds a group to maintain, and root needs none.
*Rejected: root-only.* The gateway's own tests could not connect.

## D5. The socket cannot stall or stop the gateway

- The listener runs in its own task. It is not in the accept loop's `select!`.
- At most four connections are served at a time. A connection accepted beyond that is closed at once. File descriptors and tasks are bounded whatever a local peer does.
- The request line must arrive within 1 second and fit in 512 bytes. The answer must be written within 2 seconds. Otherwise the connection is dropped. The prepared `applied` bytes are shared, not copied per connection.
- The socket is bound after the TCP and QUIC listeners are bound and before the issuer starts. A second copy of the gateway that cannot bind its ports exits before it touches the socket. If the path already exists and something answers on it, the gateway leaves it alone and runs without a socket; if nothing answers, it removes the stale file and binds.
- If the socket cannot be created or the listener fails, the gateway logs it once and keeps serving. The controller then gets no answer, which never stops a VM.
- A panic in a request handler ends that task only.
- There is no request that changes anything. The socket code holds no handle that can: it gets the status and a read handle on the table, and nothing that can store.

## D6. Confirmation, in one order

One publication runs at a time in the reconciler's worker, with one absolute deadline of 10 seconds, as today. Steps marked *(as today)* are not changed.

1. Read the registry and the running VMs. Run `config check` on the files on disk for apexes and reserved hosts. Build the routes R that would be written, and the list W of names that should be reachable, each with the controller's address for it. *(as today)*
2. **Ask** (answer A0). If A0 is an answer, no reload is in flight in it, the generated file on disk holds exactly R, and the declarations in A0 whose source is the generated file are exactly R, go to step 8 with A0. Nothing is written and nothing is reloaded (D10).
3. Write the candidate and check it with `config check --replace` until it holds no contested name. *(as today)*
4. Rename the candidate over the generated file. *(as today)*
5. **Ask** (answer A1) and note its `instance` and `reload.started`. What happens here decides the rest of this publication, and a publication never changes path later:
   - A1 is an answer: the **socket path**.
   - The setting is `off`, or it is `auto` and connecting failed because the socket path does not exist: the **inference path** (D11).
   - Anything else, which is a timeout, a refused connection, an error answer, an answer that fails D7, or a missing path under `required`: run step 6 and end **unconfirmed**.
6. `systemctl reload mjolnir-gateway`, under the deadline. *(as today)*
7. Socket path: ask every 100 ms until one of these.
   - An answer from the noted instance with `applied.generation` greater than the noted `started`, or an answer from another instance: the configuration was **applied** by a load that began after step 5. Continue with that answer.
   - An answer from the noted instance with `reload.rejected.attempt` greater than the noted `started` and no reload in flight: a load that began after step 5 was **refused**. End unconfirmed now, and log the gateway's reason.
   - The deadline passes: end unconfirmed.
   A poll that gets no answer is not an outcome. The gateway may be restarting. Polling continues.
   Inference path: the present wait for the marker, the fresh check and the publication id. *(as today)*
8. Work out the names left out: registry domains that are not in R, and names in W that the answer does not show at the controller's address alone (on the inference path, that the fresh check does not show). Then read the clock. Past the deadline: end unconfirmed. Otherwise end **confirmed**, with the answer and the names left out.
9. The reconciler retries in 30 seconds unless the result is confirmed with no name left out. *(as today)*

On the socket path, after the rename, the controller runs no process except `systemctl reload`, reads no file, and does not look at `applied-config` or the publication id.

Why step 5 is after the rename and not before: an attempt that began between an earlier reading of the counter and the rename has read the old file, and its number would be above that reading.

Why another instance counts as applied: the noted instance answered after the rename. A different instance is a process that started after that one ended, so it loaded the files after the rename.

The deploy, after its registry write:

10. Wait for a publication that started after the write, within the caller's limit. *(as today)* Not confirmed, or the domain is among the names left out: keep the previous VM.
11. In the publication's answer the domain must be served at the new VM's address and port by every route declaration of that name. Otherwise keep. *(as today, on the answer)*
12. No previous VM, or it is the new one: done. A reference to the previous VM existed at the write: keep. *(as today)*
13. Under the VM lock, with the address the previous VM's own process reports:
    - Socket path: **ask once more** (answer As, D9). As must be an answer, from the publication's instance with a generation not lower than the publication's, or from another instance. In As the domain is served at the new address and port alone, and no route declaration points to the previous address on any port.
    - Inference path: the same two conditions on the body the publication returned. *(as today)*
    - Then the registry count and epoch, read last. *(as today)*
    All true: stop that one process. Anything else: keep the previous VM and name it.

What holds on each path when a VM is stopped:

| | Socket path | Unchanged (step 2) | Inference path |
|---|---|---|---|
| The file on disk passed `config check` | Step 3 | Step 3 of the publication that wrote it | Step 3 |
| The live table is not older than the file | Generation above the counter noted after the rename, or another instance | No reload in flight, and the live declarations of the generated file equal the file | Marker equals the digest of a fresh check, and the file carries the id |
| Who says what is served | The running gateway | The running gateway | A second process reading the files |
| Age of that statement at the stop | One request, at most 1 s | One request, at most 1 s | Up to the caller's wait, 45 s |
| Registry conditions of the cutover rule | Unchanged | Unchanged | Unchanged |
| A reload that never happens | Unconfirmed at the deadline | Not reached | Unconfirmed at the deadline |
| A reload the gateway refuses | Unconfirmed at once, with the reason | Not reached | Unconfirmed at the deadline |

## D7. An answer is used whole or not at all

`Mjolnir.Gateway.Serving.fetch/1` is the only place that talks to the socket. It allows 250 ms to connect and 1 second in all, never more than what is left of the publication. It returns an answer, or `:absent` when the path does not exist, or `:unavailable` for everything else.

It is `:unavailable` unless all of this is true: at most 8 MiB; valid JSON; `v` is 1; no `error`; `instance` is 32 hex characters; the counters are non-negative integers with `finished` equal to `started` or one less; `applied.generation` is not above `finished`; the digest is 64 hex characters; every host has `fqdn`, `kind` of `route` or `alias`, `source`, `backend` and a boolean `serving`; every route has exactly one of `tcp` (an address the controller can read and a port from 1 to 65535) and `unix`; at most one declaration per hostname is serving.

On the socket path the controller compares the `tcp` values the gateway gave. It does not parse `backend` text. A `tcp` with a `scope` is not an address it compares, and counts as pointing to the previous VM, as an unreadable backend does today.

*Rejected: tolerating a missing field with a default.* Review 10 of the controller rounds found the version 1 reader of `config check` accepting a body without `names` or a host without `source`.

## D8. One module on each side

Gateway: a library module `mjolnir_gateway::serving` holds the status type, the builder of `applied` from a `LoadedConfig` and a `RouteTable`, the request parser, the peer rule and the listener. `main.rs` constructs it, hands the publisher the writing half and the listener the reading half. `CheckedHost` (`src/config.rs:416–423`) gains the parsed endpoint, filled at its three push sites (`config.rs:1307`, `1378`, `1451`). `config check --json` output does not change. A subcommand `mjolnir-gateway serving [HOST] [--socket PATH]` sends one request and prints the answer, exit 0, or prints the reason on stderr and exits 1.

Controller: `Mjolnir.Gateway.Serving` (`fetch/1`, the D7 checks, and the endpoint of a host entry). `Publisher` gains steps 2, 5 and the socket branch of 7. `Deploy.Runtime` gains the second question in step 13. Tests inject the gateway with a `:serving` function beside the existing `:check`, `:reload` and `:read_applied` seams.

*Rejected: putting the listener in `main.rs` with the publisher.* Node `mjolnir-08hs.5` moves that glue into the library. New code should not have to be moved again.

## D9. The stop asks again

A confirmation is a statement about one instant. Today it is produced in the reconciler's worker, sent to the reconciler, sent to the deploy's process, and used after the deploy has taken a lock and waited for the previous VM to report its state, a call that may take up to ten seconds. Four of the review findings are about that distance: a confirmation finished after the deadline, the clock read before the last scan, a reply delivered late by a busy mailbox, and what the fresh check could no longer see. The present answer is deadline accounting: every late path must end unconfirmed.

On the socket path the deploy asks the gateway again inside the lock, immediately before the stop, and decides on that answer. The publication's answer still has a job: it establishes that a load that began after the rename is live, and step 13 requires that the generation has not gone backwards from it. The statement "the domain is served by the new VM and nothing points to the old one" is taken fresh.

The deadline then bounds how long anyone waits, and nothing else. A confirmation that arrives late is still only as old as one request when it is used. If the gateway does not answer at the stop, the VM is kept.

*Rejected: using the publication's answer for the stop, as the inference path does.* It keeps the accounting and the class of findings that came with it.
*Rejected: also requiring that no reload is in flight at the stop.* A reload in flight then began after the publication's load, so it read the controller's file or a later one, and the registry conditions already cover every later render. It would only protect against an operator who adds a hand-written route to the previous VM's address in the same second, which the present design does not cover either.

## D10. Nothing is written when the gateway already serves the routes

Step 2 is the part of `mjolnir-n3w1` that falls out of the query. Today a registry domain that can never be published (a stopped VM, a reserved name, an undeclared apex) makes the reconciler retry every 30 seconds, and every pass writes a file with a new id and reloads the gateway. With step 2 such a pass costs one `config check` and one request.

The generated file has one writer, the reconciler's worker, and step 2 runs in it. The three conditions are each needed. *The file equals R*: otherwise the next reload, whoever causes it, would load something else. The comparison ignores the publication id line while that line exists: the file's own id is used to render R for the comparison. *The live declarations of the generated file equal R*: otherwise a reload was missed or the gateway skipped a declaration, and the normal path must run. *No reload in flight*: otherwise a load that read an older file may still swap in. With all three, the only content any present or future load can take from the generated file is R.

A waiting deploy accepts this result like any other confirmation and then asks again at the stop (D9). So step 2 is also how a confirmation that was missed is recovered 30 seconds later without another reload.

The retry interval, and when an app counts as left out, do not change. Step 2 never runs on the inference path.

*Rejected: comparing `applied.digest` with the digest of the check in step 1.* It would also work, but it makes the optimisation depend on two processes agreeing on bytes, the thing this change removes, and any unrelated comment edit would defeat it.

## D11. The fallback, exactly

The setting `:gateway_serving_query` (`MJOLNIR_GATEWAY_SERVING_QUERY`) has three values.

- `auto`, the default in this release. The socket path when the gateway answers in step 5. The inference path when, in step 5, connecting fails because the socket path does not exist (`ENOENT`). Unconfirmed in every other case.
- `off`. Always the inference path. The socket is never asked, also not in step 2.
- `required`. Never the inference path. A missing socket is unconfirmed. This is how the controller behaves after the removal change, and it can be tried in production before that change is written.

The inference path is the present code, not a copy: `Publisher.confirm/3` and `await/6`, the publication id, and the stop on the publication's body. It is taken for a whole publication or not at all.

The fallback is not taken when the socket exists and does not answer, answers badly, or stops answering during the wait. In those cases a gateway that has the socket is unwell, and guessing from files is what led to the findings. The cost is one unconfirmed publication and a retry.

A missing path is the one case that an older gateway, a newer gateway under the older unit, and a gateway that is stopped or restarting all share. In each of them the inference is as correct as it is today, because this release's gateway still writes `applied-config`.

Each use of the inference path under `auto` is logged as a warning that names the path. Each publication logs how it was confirmed (`socket`, `unchanged`, `inference`) or why it was not.

How it is tested: the existing cutover tests keep running against the inference path unchanged, selected by the `:serving` seam returning `:absent`; the same tests run on the socket path; a test with the real binary starts the gateway without `RUNTIME_DIRECTORY`, which is how an older gateway looks from outside, and confirms a publication by the marker; and before the controller is deployed, the rehearsal in rollout step 2 runs a publication against the saved production binary `899b72c6`.

*Rejected: falling back on any failure.* A short hiccup of the socket would silently move a deploy to the weaker evidence.
*Rejected: deciding from the version of the binary on disk.* The file on disk is not the process that is running.
*Rejected: no setting, detection only.* The rollback of the controller's new behaviour would then be a redeploy instead of one line and a four-second restart.

## D12. What stays for now, and the change that removes it

In this release the gateway keeps writing `applied-config` exactly as it does, so the controller of the previous release works against the new gateway. The controller keeps writing the publication id, because the inference path needs it.

The later change `remove-gateway-route-inference` deletes them. It is to be filed as a node under `mjolnir-08hs` and may start when all of these are true: the gateway and the controller of this change are both live in production; at least one controller release after that has shipped and run; in that time every publication on the host was confirmed as `socket` or `unchanged`, except while the gateway was restarting; and `required` has run in production for a day without an unconfirmed deploy that `auto` would have confirmed. That change makes the controller behave as `required` and deletes the setting and the inference path first. In a second step, once no controller release that reads the marker is a rollback target, the gateway stops writing it.

What that change will delete, so that this one is judged with it in view:

- `native/mjolnir_gateway/src/publish.rs`, all 262 lines, and in `main.rs` the fields `digest` and `marker_written` of `PublishState` (`1783–1786`), `MARKER_RETRY` and `install_marker` (`1789–1790`, `1823–1838`), the marker arm of the publisher (`1800`, `1816–1818`), the marker handling of `reload_from_disk` (`1891–1916`, which becomes the swap of D3), and the startup block that clears or refuses an old marker (`2241–2244`, `2256–2271`). With them go the seven `t05_marker_*` tests and the marker helpers of the test harness.
- In `lib/mjolnir/gateway/publisher.ex`: `confirm/3` and `await/6` (`223–274`), `read_applied/1` (`386–391`), `publication_id/0` (`393–396`), the id threaded through `publish/3`, `settle/4`, `rewrite/3` and the candidate helpers, and the fresh `config check` after the reload (`252`).
- In `lib/mjolnir/gateway/routes.ex`: the publication line of `render_toml/2` (`186–191`) and `publication_current?/2` (`217–224`). In `lib/mjolnir/gateway/config.ex`: `state_dir/1` and `applied_config_path/1` (`46–55`).
- The stop on the publication's body in `runtime.ex` (the inference branch of step 13), and the `:read_applied` seams in the tests.

What does not go away, and should not be expected to: `settle/4` (`publisher.ex:135–154`). It is the check before the rename. The running gateway cannot judge a file it has not loaded, and making it do so would mean sending it input. In the steady state step 2 returns before `settle` is reached.

## D13. The classes of review finding

The ten controller rounds of `add-gateway-apex-certs` (`reviews/2026-12-28-code-controller*.md`, `reviews/2026-12-29-code-controller-*.md`) are the problem. For each class: what makes it impossible on the socket path, or where it is still handled.

| Class | Findings | On the socket path |
|---|---|---|
| A shadowed route, or one address spelled two ways | Round 1 finding 2, round 2 finding 2, the IPv6 scope note of round 6 | Impossible. The gateway says which declaration serves a name and gives each address in one spelling. The controller compares those values and parses no backend text (D7). On the inference path `Config.parse_backend/1` still does it. |
| A file that changes between the check and the reload | Round 6 finding 1, round 7 findings 2 and 3, round 8 finding 3 | After the reload: impossible. There is no second reading of the files; the answer is the table that was loaded. Before the rename it is still handled where it is today: a candidate check that does not list the controller's own declarations refuses the publication (`:route_not_in_check`), and a name that a passing edit pushed out is found by comparing W with what is served, which is now the gateway's statement. |
| A marker or a file that says more than is true | The findings of design reviews 4 and 5, round 1 finding 6, the `systemctl` note of round 4 | Impossible. Nothing is read from a file. A generation is a number in the memory of one process: it cannot survive a restart, and within a process it only grows. |
| An apex missing for one read | Round 8 finding 1, round 7 finding 2 | At confirmation: impossible, for the same reason as the file class. At step 1 the read is still of the files, and a route left out because of it is still restored by the retry that compares W with what is served. |
| Deadline accounting | Round 1 finding 13, round 2 finding 7, round 7 finding 4, the clock and reply-delivery notes of round 8 | No longer a safety matter. The stop decides on an answer taken at the stop (D9). The deadline still bounds the wait. The work after the reload is one small request per poll instead of a process and a scan of the whole inventory, so the cost that round 7 measured is gone. |
| A process left behind by a timed-out check | Round 3 finding 3, round 4 finding 3 | No process is started after the reload. The candidate check and `systemctl reload` still run under GNU `timeout`, unchanged. |
| A partial answer accepted | Round 1 finding 2 (`hosts: [null]`), round 10 note 4 | Handled in one place (D7). |
| Reloading every 30 s for an app left out | Round 7, first note (`mjolnir-n3w1`) | Gone (D10). |

Not touched, because they are on the writing side: an obsolete render that publishes after a reconciler restart (round 2 finding 3, round 3 finding 1), and VM enumeration that uses up the publication's time (round 10 finding 1).

## Rollout

Every step can be undone without the others. Production steps are run by the owner.

0. Save the running gateway binary, its unit file, `gateway.toml` and `gateway.d`, as in the last rollout. Record for every public host what it serves, and the contents of `applied-config`.
1. **Gateway.** `./scripts/deploy.sh root@45.76.77.97 --gateway`. It installs the binary and the unit and restarts the gateway, as every gateway deploy does. Then check: `/run/mjolnir-gateway` is `mjolnir:mjolnir 750` and `serving.sock` is `srw-------`; `mjolnir-gateway serving` as root prints a table whose hosts equal those of `config check --json` and whose digest equals `applied-config`; a `systemctl reload` raises the generation by one and leaves the marker correct; a connection as another user gets nothing; every public host and QUIC answer as recorded. The controller in production still confirms by the marker and does not know the socket exists.
   *Rollback:* put back the saved binary and unit, `systemctl daemon-reload`, restart the gateway. Nothing depends on the socket yet.
2. **Controller.** First the rehearsal: in a Mjolnir VM, run the new controller's publication against the saved binary `899b72c6` (on the host under `/var/lib/mjolnir/rollback/gateway-2026-12-29`) and a copy of the production configuration, and see it confirmed by inference; then against the new binary, and see it confirmed by the socket. Then deploy the controller with the call page artifact variables (`--app-only`), with the setting unset. Check: the routes in `apps.toml` are the same apart from the id; the log shows a publication confirmed as `socket` and later ones as `unchanged`; a redeploy of a test app with a custom domain stops its previous VM; with the gateway's reload made to fail on a test host name the deploy keeps the previous VM and names it.
   *Rollback, fastest first:* set `MJOLNIR_GATEWAY_SERVING_QUERY=off` in `/etc/mjolnir/env` and restart the controller (about four seconds, VMs keep running); or deploy the previous controller release, which needs only the marker; or roll the gateway back as in step 1, after which the controller under `auto` uses the inference by itself.
3. **Watch.** File the node for `remove-gateway-route-inference` with D12's conditions as its entry gate. Until they are met, count publications by how they were confirmed. Any `inference` outside a gateway restart, and any unconfirmed deploy, is looked at before the conditions are called met.

## What nodes .4 and .5 will be able to delete

Node `mjolnir-08hs.4` retires the Elixir copy of the gateway's parser. After the removal change the controller no longer reads backend text at all, so `Config.parse_backend/1` with `parse_tcp`, `split_host_port` and the mapped-address half of `format_addr` (`lib/mjolnir/gateway/config.ex:178–199`, `315–349`) can go, and `route_index/1`, `serves_unambiguous?/4` and `conflicting_source/4` become comparisons of the gateway's own `tcp` values. The answer's `host` part gives the live class of a name from the running gateway, which is the question `Gateway.Classify` (512 lines) answers today by other means; `config classify` stays for the offline question that `site-certs` asks. This change adds no reading of gateway configuration to the controller, and the answer reuses the field names of `config check`, so one decoder serves both. Node `mjolnir-08hs.5` moves the publisher glue out of `main.rs`. The status, the answer builder and the listener are already a library module with a writing half and a reading half (D8), so `run_publisher` and `reload_from_disk` can move without touching the query; and once `publish.rs` is gone the swap is a step in memory that a library test can drive without a process, a signal or a state directory.

## Not fixed here

- An operator who adds a hand-written route to a VM's address at the moment that VM is being replaced can still route to a stopped VM. The present design has the same gap.
- A signal that has been delivered but whose reload has not begun cannot be seen (see the spike).
- The controller does not authenticate the gateway beyond the path of the socket. A process with the gateway's user id can replace the socket file. See D4 for what that is worth.
- If the publisher task of the gateway dies, reloads stop and the counters stop. Queries still answer, every publication ends unconfirmed, and no VM is stopped. Restarting the gateway is the cure, as today.

## Unverified hypotheses

- `q1`: one query after SIGHUP can be tied to a reload that began after the file was put in place. **go.** Confidence high. Verification: read from the code (`main.rs:1795–1821`, `1854–1863`, `2235–2239`, `2484`, `2544`) and the five existing tests named in the spike section, run at `0b0029e3`. The counter itself is not prototyped; task G2 is its test. No separate synthesis file: the spike section above is the finding.
