# Design

Revision 2, after review round 1 ([`reviews/2026-12-29-advise-1.md`](reviews/2026-12-29-advise-1.md)). The last section, "Answers to review round 1", says for each finding what changed and where. Line numbers refer to commit `0b0029e3`; the code cited is unchanged at `967ce2e1`. "The cutover rule" means design D8 of the archived change [`add-gateway-apex-certs`](../archive/2026-12-29-add-gateway-apex-certs/design.md): a deploy stops the VM it replaced only when the gateway has applied a configuration in which the app's domain points to the new VM and no host points to the previous one. That rule and its registry conditions ("fact 1" and "fact 2" there) are not changed here. This change replaces how the controller learns that the gateway has applied the configuration, and it closes two gaps in when and on what the stop is decided (D14, D15).

## What exists

The gateway has one task that owns every change of the live route table, `run_publisher` (`native/mjolnir_gateway/src/main.rs:1795`). A SIGHUP is received in the accept loop, which calls `reload.notify_one()` (`main.rs:2484`, `2544`). The publisher wakes on `reload.notified()` and runs `reload_from_disk` to its end before it looks for the next wake-up (`main.rs:1812–1815`). `reload_from_disk` reads the files (`main.rs:1860–1863`), builds a table, and swaps it in (`main.rs:1898`). A load that fails keeps the previous table (`main.rs:1870–1879`). After a swap the gateway writes the digest of the loaded files to `applied-config` (`src/publish.rs:131`).

The controller writes `gateway.d/apps.toml` with a new publication id in a comment (`lib/mjolnir/gateway/routes.ex:186–191`), validates the candidate with `config check --replace` (`lib/mjolnir/gateway/publisher.ex:135–154`), renames it, runs `systemctl reload`, and then polls: it reads `applied-config`, runs `config check` again over the files on disk, and treats the publication as confirmed when the marker equals the digest of that fresh check and the file still carries its id or a later one (`publisher.ex:241–274`). The deploy then decides the stop on the host list of that fresh check (`lib/mjolnir/deploy/runtime.ex:578–616`), in its own process, under a lock that names the previous VM only (`lib/mjolnir/deploy/vm_lock.ex:5–13`).

The fresh check is a second process reading the files at a later moment. Everything it says about the running gateway is an inference joined by a digest.

## Spike q1: can a query after SIGHUP be tied to the reload it caused?

**Verdict: go, with a counter of reload attempts. The digest alone is not enough, and the counter alone is not enough. An answer carries both.** The review found this sound within one gateway process, and that is the only way it is used: counters of two processes are never compared (D6, step 7).

The controller does not need the reload that *its* signal caused. It needs a weaker and exact fact: the table now live was loaded by a reload that began after the route file was put in place. Three properties of the present code give that.

1. *Loads are strictly one after another.* Only the publisher task swaps the table, and it awaits one `reload_from_disk` to its end inside the `select!` arm (`main.rs:1812–1815`). There is no second writer of `routes` (`main.rs:1898` is the only `routes.store`).
2. *Once the handler is registered, a signal is never lost and never joins a load already running.* `Notify::notify_one` stores one permit when nobody is waiting, and nobody is waiting while a load runs, because the `Notified` future is created anew at each turn of the loop. So a signal that arrives during a load starts one more load after it. Tokio's signal stream may merge several signals into one event, but an event is always delivered after the last signal it stands for. The handler is registered during startup (`main.rs:2235–2239`), after initialisation and after the dispatch of the command-line subcommands. A SIGHUP that arrives earlier than that ends the process, which the unit restarts (`RestartForceExitStatus=SIGHUP`); the new process reads the files when it starts.
3. *A load reads the files after it begins.* The read is the first thing `reload_from_disk` does (`main.rs:1854–1863`).

From these: let the gateway count reload attempts, raising the counter before the attempt reads any file, and report with each answer the number of attempts started and the number of the attempt whose table is live. If the controller reads `started = s` after it renamed the file, then every attempt numbered above `s` began after that read, so after the rename, so it read the new file or a later one. An answer whose live table comes from an attempt numbered above `s` is therefore the fact the controller needs.

What the proof covers and what it does not. It orders reads. It does not identify the signal, and it does not show which files a load consumed: the gateway can be configured to read another drop-in directory, and it skips a drop-in it cannot parse. So the rollout requires that the gateway reads the files the controller writes (rollout precondition P1), and the controller still checks the content of the answer, name by name. Whether the controller's signal is followed by an attempt is a matter of liveness, not of safety: it is when the publisher task is alive and the process survives the signal. When it is not, no generation above `s` appears and the publication ends unconfirmed at its deadline.

Why not the digest alone. Loading the same bytes twice gives the same digest, so a digest cannot tell an earlier load from a later one. That is the reason the present design writes a publication id into the file. It also cannot show a load in flight. Example, which the content of the table cannot rule out either: the live table routes H to VM A; the file on disk routes H to B and a reload that has already read it is stalled; a deploy now moves H back to A and renames a file that routes H to A. The live table already shows "H to A, nothing to B", yet the stalled reload will put "H to B" live a moment later. Only the counter shows that the live table is older than the rename.

Why not the counter alone. It says when, not what. The answer must also carry the table.

Evidence that was run: the existing tests of properties 1 and 2 pass at `0b0029e3` (`cargo test -p mjolnir-gateway --test live_gateway`, five selected tests, 6.4 s): `t04_a_signal_during_a_reload_is_applied_afterwards`, `t05_marker_after_a_burst_of_forty_signals`, `t05_marker_keeps_the_live_digest_after_a_rejected_reload`, `t13_reload_signal_during_startup_is_applied_once_the_gateway_is_ready`, `t13_two_reload_signals_100_ms_apart_order_one_certificate`. No prototype of the counter was built: it is two integers written by the one task that already orders the loads. Tasks G2a to G2c are the tests that would prove the verdict wrong, and if they cannot be made to pass the build stops there.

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

- `instance`: 32 hex characters, 128 bits from the system random source, chosen once when the process starts. The chance that two processes share one is negligible. If the random source fails, the gateway serves no socket.
- `reload.started`, `reload.finished`: how many reload attempts this process has begun and ended. They are unsigned 64-bit counters with checked increments; within a process they never go down, reset or wrap. If an increment could not be made, the gateway closes the socket for the rest of its life. `started` is raised before the attempt opens any configuration file. `finished` is raised when the attempt has either swapped its table in or been refused. `finished` is `started` or `started - 1`. "At rest" means they are equal: no reload is in flight.
- `applied.generation`: the number of the attempt whose configuration is being served. `0` is the load at startup; attempts are numbered from 1. A refused reload leaves it as it was. A reload that loads the same bytes still gives a new generation, because what the number means is "these files were read after that attempt began". Generations therefore grow but are not consecutive.
- `reload.rejected`: `null` when the most recent finished attempt was applied, which is exactly when `applied.generation` equals `finished`. Otherwise `{"attempt": n, "kind": "<word>"}` where `n` equals `finished`. `kind` is one word from a closed list: `missing`, `io`, `parse`, `invalid`, `listen` (the new files change a listener address, which needs a restart), `marker` (the `applied-config` step failed before the swap), `internal`. The loader's own message is not in the answer. It can quote configuration text (`src/config.rs:23–34`, `783–787`), so it stays in the gateway's journal, where it is logged today.
- `applied.digest`: the same digest that `config check --json` prints and that `applied-config` holds. It lets an operator see whether the files on disk are the ones loaded.
- `applied.hosts`: every accepted `[[route]]` and `[[alias]]`, in the order and with the four fields that `config check --json` prints (`fqdn`, `kind`, `source`, `backend` as written). Two things are added by the gateway. `serving` is true on the one declaration that is first choice for its hostname, which is the route that `RouteTable::classify_host` returns, or the alias when no route has that name. Among several route declarations of one name, also identical ones, only the first is marked. An alias behind a route has `serving: false`; it stays the route's fallback when the backend cannot be dialled, as today. The endpoint is given as the gateway parsed it: `tcp` with the canonical address (an IPv4-mapped IPv6 address is given as dotted IPv4, and `scope` is present only when an IPv6 scope id is not zero) and the port, which is 0 to 65535 because the loader accepts port 0 (`src/config.rs:1364–1383`); or `unix` with the path. An alias has neither. Version 1 shows an alias's node id and not its optional port, which the gateway uses when it dials (`src/config.rs:196–203`, `1451–1464`). That is a limit of what an operator sees, and nothing in the controller compares aliases.
- `applied.apexes`: suffix and fallthrough (`iroh`, `none` or `parked`) of each `[[domain]]`.
- `host`: present only when the request named a host. `class` is the word `config classify` prints (`local`, `iroh`, `parked`, `reject`), computed with `classify_host` on the same table. `serving` identifies the declaration that serves it, or is `null` when the name is served by an apex fallthrough or rejected. `apex` is the matched suffix or `null`.

Across a process restart the instance changes, the counters start at zero and the generation is `0`.

What an answer does not say: that a backend is healthy, or that connections opened under an earlier table have ended. An open connection keeps the table it started with (`main.rs:1083`). The answer is about first choice for new connections.

*Rejected: reporting the digest only, over a socket instead of a file.* It keeps the publication id and the second check, for the reasons in the spike.
*Rejected: a single number that counts successful swaps.* The controller could not tell "not reloaded yet" from "reloaded and refused", and would wait ten seconds for a refusal the gateway already knows about.
*Rejected: the loader's message as the reason of a refusal.* The controller would have to clean and bound text that quotes configuration before logging it, and the present controller deliberately keeps such text out of its log (`test/mjolnir/gateway/cutover_test.exs:1864–1904`). A word from a closed list needs neither.

## D2. Transport, framing, version and operations

A unix stream socket. One request and one answer per connection. The request is one line of JSON ending in a newline, at most 512 bytes including the newline: `{"v":1,"op":"serving"}` or `{"v":1,"op":"serving","host":"app.example.com"}`. The answer is one line of JSON ending in a newline, after which the gateway closes the connection.

This change has one operation, `serving`. The request names its operation so that later changes can add operations to the same socket; the sibling change `add-one-certificate-store` adds `certificates`. Three rules bind every operation, in this change and after it.

1. An operation only reads. No operation may ever change routing, certificates, configuration, a counter, or a file.
2. An operation name the gateway does not know gets `{"v":1,"error":"bad_request"}`. A caller reads that as "this gateway does not have the operation". It is not the missing socket of D11 and must never be treated as one.
3. Each operation states which instant its answer describes. For `serving` that is the prepared `applied` of D3. A certificate answer cannot come from those prepared bytes: the catalog changes when a certificate is stored, without a load (`publish_stored`, `main.rs:1842–1852`), and the generation must not move when that happens, because the generation means "the files were read after this attempt began". A certificate operation takes its own snapshot of the catalog and leaves `started`, `finished` and `generation` alone.

A request that is not valid JSON, has an unknown `op`, or has a `host` that is not a string of at most 253 bytes also gets `bad_request`. A request with a `v` other than 1 gets `{"v":1,"error":"unsupported_version"}`. An answer that would be larger than 8 MiB is replaced by `{"v":1,"error":"too_large"}`.

Version 1 may gain fields and operations. A reader ignores keys it does not know. A field is never removed or given another meaning without a new `v`. The controller treats an answer with another `v` as no answer.

*Rejected: HTTP on the socket.* It would put a second HTTP server, with its parser, into the process that faces the internet, to carry one message.
*Rejected: a file with the table, written by the gateway.* That is the marker again: a file can be out of date, and writing it safely is the crash-consistency work this campaign is removing.
*Rejected: a TCP port on loopback, or an abstract socket.* Any local user could connect, and nothing in the file system would say who owns it.
*Rejected: asking for one host at a time only.* The cutover rule needs "no declaration points to the previous VM", which is a statement about the whole table, and several requests would not be one instant.

## D3. One instant per answer, and the same table the proxy uses

The publisher keeps a small status: the two counters, the last refusal, and a prepared copy of `applied` for the live table. It changes the status in two places only: where an attempt begins (raise `started`), and where it ends. At the end of a successful attempt the publisher, holding the status lock, stores the new route table and the new catalog, replaces the prepared `applied` and raises `finished`. A refused attempt records the refusal and raises `finished` under the same lock. The swap happens for identical bytes too. A failure before the swap is a refusal; a failure to write `applied-config` after the swap is still an applied attempt (`src/publish.rs:125–150`, `main.rs:1905–1916`). The lock is held for a few memory writes and never across file or network work. In this release the `applied-config` steps of `publish::publish` stay around that critical section as they are.

A request takes the same lock, copies the counters and takes a reference to the prepared `applied` and to the table, and releases it. Everything else, including classifying a named host and writing to the socket, happens after the lock is released. So an answer is one instant: its table is the table that every request arriving after it is routed with, until the next swap, and its counters are the counters of that instant.

The `applied` part is built once per load, in the blocking section that already builds the table, from the same `LoadedConfig`. `serving` is computed by asking the built table, not by repeating its rule.

The proxy path does not take this lock. It keeps reading the route table through `ArcSwap` as it does today (`main.rs:1083`).

*Rejected: answering from a fresh load of the files.* That is `config check` again.
*Rejected: reading two separate atomics and the table without a lock.* The "at rest" test of D6 and D10 would then need a rule about read order that the next person to touch it could break without a test failing.

## D4. Where the socket is, and who may ask

The gateway runs as `User=mjolnir`. The controller runs as root. This section is about who may ask. Who is believed when an answer comes back is D16.

- Path: `$RUNTIME_DIRECTORY/serving.sock`. The unit gains `RuntimeDirectory=mjolnir-gateway` and `RuntimeDirectoryMode=0750`, so in production the path is `/run/mjolnir-gateway/serving.sock`, in a directory `mjolnir:mjolnir 0750` that systemd creates empty at each start and removes at each stop, also between automatic restarts. `MJOLNIR_GATEWAY_SERVING_SOCKET` overrides the path (tests, development). With neither variable set the gateway serves no socket. A copy of the binary started by hand therefore never takes the production path by accident.
- The socket is owned by the gateway's user with mode `0600`. The mode is set on the socket before it is bound, so the name has its final mode from the moment it exists, and the gateway never changes a mode by path (D5).
- On every connection, before reading anything, the gateway reads the peer's credentials from the kernel (`SO_PEERCRED`, `getpeereid` on macOS). It serves a peer whose user id is 0 or equal to its own. Any other peer is closed with nothing read and nothing written. Its own user id is allowed so that tests, which do not run as root, and `sudo -u mjolnir mjolnir-gateway serving` work. Members of the gateway's group can enter a `0750` directory, so this check, and not the directory, is what keeps them out.
- What a wrong peer learns: nothing from the socket. What an allowed peer learns is hostnames, backend addresses and ports, source file names, the digest and the kind of the last refusal. The first three are in `gateway.d/apps.toml`, which is mode 0644 today.
- The controller connects to the configured path (`:gateway_serving_socket`, `MJOLNIR_GATEWAY_SERVING_SOCKET`, default `/run/mjolnir-gateway/serving.sock`), sends the fixed request line and reads. It never sends anything that depends on what it read.

What the controller trusts, said plainly. Today the gateway user contributes one fact to the stop decision, the 64 characters in `applied-config`; the host list comes from a root-run check of root-owned files. With the socket the host list comes from the gateway process, and from no other process (D16). A gateway that is compromised could claim a table it does not serve. What that buys an attacker is bounded by the cutover rule: at most, a deploy stops the one VM it displaced, and only when the registry conditions hold. The same attacker already controls where every request goes. What the controller does with an answer is bounded in D7.

One exposure of the fallback remains and is not changed here: on the inference path the controller reads `applied-config`, a file in a directory the gateway's user owns, with an unrestricted `File.read` (`publisher.ex:241–252`, `386–391`). The limits of D7 do not cover that read. The gateway's user could put a very large file or a FIFO there and hold a publication. It goes away with the inference path (D12).

*Rejected: a group that both services share.* It adds a group to maintain, and root needs none.
*Rejected: root-only.* The gateway's own tests could not connect.

## D5. The socket cannot stall or stop the gateway, and it takes only a free path

- The listener runs in its own task. It is not in the accept loop's `select!`.
- At most four connections are served at a time. A connection accepted beyond that is closed at once, before anything is buffered or a task is started for it. File descriptors and tasks are bounded whatever a local peer does.
- The request line must arrive within 1 second and fit in 512 bytes. The answer must be written within 2 seconds. Both are absolute limits from the accept. Otherwise the connection is dropped. The prepared `applied` bytes are shared, not copied per connection.
- If the socket cannot be created or the listener fails later, the gateway logs it once and keeps serving. What the controller then sees is in D11.
- A panic in a request handler ends that task only.
- There is no request that changes anything. The socket code holds no handle that can: it gets the status and a read handle on the table, and nothing that can store.

Bringing the socket up is a task of its own that starts after the TCP and QUIC listeners are bound. Nothing in the gateway's start waits for it. In order:

1. The directory of the path must be a directory, not a symbolic link, owned by the gateway's user, and not writable by group or others. Otherwise no socket.
2. `lstat` of the path. No entry: go to step 4. A socket owned by the gateway's user: go to step 3. Anything else, which includes a symbolic link (also one that points nowhere), a regular file, a directory, a FIFO and a socket of another owner: no socket, and the entry is not touched.
3. Connect to it with a limit of 250 ms. Only a refused connection shows that nobody listens. Then, and only then, the gateway removes that entry with `unlink`, which never follows a link, and checks that the path is empty. A connection that succeeds, a timeout and every other error mean the path is in use or unclear: no socket, and the entry is not touched.
4. Create the socket, set mode `0600` on it, bind. `bind` fails if any entry exists at the path, a symbolic link included, and never replaces or follows one. A failure here: no socket.
5. At shutdown the gateway removes the path only if it is still the socket it bound (same device and inode).

"No socket" always means: log once, serve routes as before.

Measured on Linux 6.12 in a Mjolnir VM (2026-12-29): a mode set with `fchmod` on the unbound socket became the mode of the name (`0600` under umask `022`); `bind` on a dangling symbolic link and on a regular file returned `EADDRINUSE` and created nothing; `connect` to a dangling link returned `ENOENT` while `lstat` showed the link; `connect` to a regular file returned `ECONNREFUSED`, the same error as a stale socket, which is why step 2 checks the type before step 3 trusts a refusal; `connect` to a socket whose backlog was full did not succeed and did not get `ECONNREFUSED` (with a timeout set on the client it returned `EAGAIN`), so it is neither a live answer nor a proof that nobody listens.

*Rejected: removing whatever is at the path and binding.* A second copy started with the same override would take the path from a live gateway, and a link placed there would be followed.
*Rejected: binding under a temporary name and renaming it over the path.* A rename replaces whatever is there.

## D6. Confirmation, in one order

One publication runs at a time in the reconciler's worker, with one absolute deadline of 10 seconds, as today. Steps marked *(as today)* are not changed. "Ask" always means `Serving.fetch` with every check of D7 and D16; anything that fails them is "no answer".

1. Read the registry and the running VMs. Run `config check` on the files on disk for apexes and reserved hosts. Build the routes R that would be written, and the list W of names that should be reachable, each with the controller's address for it. *(as today)*
2. **Ask** (answer A0). Go to step 8 with A0, as an **unchanged** publication, only when the six conditions of D10 hold. Nothing is written and nothing is reloaded.
3. Write the candidate and check it with `config check --replace` until it holds no contested name. *(as today)*
4. Rename the candidate over the generated file. *(as today)*
5. **Ask** (answer A1) and note its `instance` and `reload.started`. What happens here decides the rest of this publication, and a publication never changes path later:
   - A1 is an answer: the **socket path**.
   - The setting is `off`, or it is `auto` and no entry exists at the socket path (D11): the **inference path**.
   - Anything else: run step 6 and end **unconfirmed**.
6. `systemctl reload mjolnir-gateway`, under the deadline. *(as today)*
7. Socket path: ask every 100 ms. Each answer is judged by the first of these that applies.
   - *Another instance than the noted one.* Note this instance and its `started` in place of the earlier ones, run `systemctl reload` once more, and keep asking. The deadline does not move.
   - *A reload is in flight.* Nothing is decided. Keep asking.
   - *At rest, and `rejected` names an attempt above the noted `started`.* A load that began after the note was **refused**, and it is the gateway's most recent word. End unconfirmed now, and log the attempt and its kind with a pointer to the gateway's journal.
   - *At rest, `rejected` is null, and `applied.generation` is above the noted `started`.* The files were **applied** by a load that began after the note. Continue with this answer.
   - *Otherwise.* Keep asking.
   The deadline passes: end unconfirmed. A poll that gets no answer is not an outcome. The gateway may be restarting. Polling continues.
   Inference path: the present wait for the marker, the fresh check and the publication id. *(as today)*
8. Work out the names left out: registry domains that are not in R, and names in W that are not served alone at the controller's address in the answer (D7; on the inference path, that the fresh check does not show, as today). Then read the clock. Past the deadline: end unconfirmed. Otherwise end **confirmed**. The result carries its path as a word (`socket`, `unchanged` or `inference`), the instance and generation of the answer, the checked answer, and the names left out.
9. The reconciler records the result as its latest (D14) and retries in 30 seconds unless the result is confirmed with no name left out. *(the retry as today)*

On the socket path, after the rename, the controller starts no process except `systemctl reload`, reads no gateway file, and does not look at `applied-config` or the publication id.

Why step 5 is after the rename and not before: an attempt that began between an earlier reading of the counter and the rename has read the old file, and its number would be above that reading.

Why the gateway is judged only at rest. At rest its most recent attempt either was applied, and then `generation` equals `finished` and `rejected` is null, or was refused, and then `rejected.attempt` equals `finished`. These two cannot both be true, so one poll can never ask for two decisions. Round 1 of the review found exactly that in the first revision: with the note at 5, attempt 6 applied and an operator's attempt 7 refused, "generation above 5" and "a refusal above 5" both held. Now that answer is a refusal: the files as the gateway last read them cannot be loaded. If attempt 7 is still running, the controller waits for it.

Why another instance starts the count again instead of counting as applied. A new process does read the files when it starts, and under systemd it starts after the old one has ended. But that is an argument about the order in which two processes started, and the first revision had no way to check it. Noting the new instance's counter and requiring a later load from that same instance needs no such argument. It costs one more signal in the rare publication that meets a gateway restart.

The result names its path explicitly. The two functions that pass a publication's result on (`route_reconciler.ex:247–258`, `runtime.ex:756–779`) pass that word unchanged, and nothing downstream guesses the path from the shape of a body. The setting, a timeout, a refusal, a malformed reply and a socket that disappears after step 5 never move a publication to the other path.

The deploy, after its registry write:

10. Wait for a publication that started after the write, within the caller's limit. *(as today)* Not confirmed, or the domain is among the names left out: keep the previous VM. These are two different results of the publication and one result of the deploy. A publication can be confirmed and leave a name out; the deploy of that name is then pending.
11. In the publication's answer the domain must be served alone at the new VM's address and port. Otherwise keep. *(as today, on the answer)*
12. No previous VM, or it is the new one: done. A reference to the previous VM existed at the write: keep. *(as today)*
13. Read the state of the previous VM's process for its address. *(as today; this can take up to ten seconds and happens in the deploy's process)*
14. Ask the reconciler to stop the previous VM (D14). The reconciler decides and stops in one step, on an answer taken in that step (D9). Anything but "stopped": keep the previous VM and name it.

What holds on each path when a VM is stopped:

| | Socket path | Unchanged (step 2) | Inference path |
|---|---|---|---|
| The file on disk passed `config check` | Step 3 | Step 3 of the publication that wrote it | Step 3 |
| The live table is not older than the file | At rest, most recent attempt applied, generation above the counter noted after the rename, same instance | At rest, most recent attempt applied, and the live declarations of the generated file equal the file | Marker equals the digest of a fresh check, and the file carries the id |
| Who says what is served | The gateway service's own process (D16) | The same | A second process reading the files |
| When that statement is taken for the stop | Inside the stop step, one request, at most 1 s | The same | When the latest publication ended |
| A controller publication between that statement and the stop | Cannot start (D14) | Cannot start | Cannot start |
| Registry conditions of the cutover rule | Unchanged, and a domain edit can no longer name the previous VM (D15) | The same | The same |
| A reload that never happens | Unconfirmed at the deadline | Not reached | Unconfirmed at the deadline |
| A reload the gateway refuses | Unconfirmed at once, with its kind | Step 2 does not apply; the normal path runs | Unconfirmed at the deadline |

## D7. An answer is used whole or not at all

`Mjolnir.Gateway.Serving.fetch/1` is the only place that talks to the socket. It returns a checked answer, or `:absent` (D11), or `:unavailable` for everything else, with a word for the log that says which check failed. The log never quotes bytes of a reply.

How it bounds what a reply can cost:

- One deadline on the monotonic clock covers everything from the first check of D16 to the end of validation: 1 second, or what is left of the publication if that is less. Connecting has 250 ms of it.
- The whole exchange runs in a process of its own that is ended at the deadline and has a capped heap (`max_heap_size` with kill, 64 MiB). A reply that decodes into more than that ends the process, not the controller. The caller receives only the checked answer.
- Bytes are read until the first newline and never beyond 8 MiB. No newline by then, no newline by the deadline, or any byte after the newline: `:unavailable`. Nothing is decoded before a complete line is in hand.
- JSON is decoded with string keys. No atom is ever made from a reply.
- The checked answer is a new term that holds only the fields listed below, with strings copied out of the reply. Keys the controller does not know, at any depth, are dropped in that process and never reach the reconciler or the callers it replies to. The controller's request names no host, so a `host` member is dropped too.

It is `:unavailable` unless all of this is true.

- The line is a JSON object; `v` is the integer 1; there is no `error` member.
- `instance` is a string of 32 lowercase hex characters.
- `reload.started` and `reload.finished` are integers from 0 to 2^63 − 1, and `finished` is `started` or one less.
- `applied.generation` is an integer from 0 to `finished`.
- `reload.rejected` is `null` when `generation` equals `finished`. Otherwise it is an object whose `attempt` is an integer equal to `finished` and whose `kind` is a string of 1 to 32 lowercase letters or underscores.
- `applied.digest` is a string of 64 lowercase hex characters.
- `applied.apexes` is a list of objects, each with a `suffix` that is a hostname and a `fallthrough` of `iroh`, `none` or `parked`.
- `applied.hosts` is a list of objects. Each has `fqdn`, a hostname of at most 253 bytes in lowercase letters, digits, hyphens and dots; `kind`, which is `route` or `alias`; `source`, a string of 1 to 1024 bytes; `backend`, a string of at most 1024 bytes; and `serving`, a boolean.
- Every route has exactly one of `tcp` and `unix`. `tcp` is an object with `ip`, an address the controller can parse; `port`, an integer from 0 to 65535; and optionally `scope`, a positive integer. `unix` is a string that starts with `/`. An alias has neither `tcp` nor `unix`.
- For every hostname that appears, exactly one declaration is marked as serving, and when the hostname has a route declaration the marked one is a route.

A route with port 0 is a valid entry. It can never equal an address the controller compares, whose ports are 1 to 65535, so one such declaration in an operator's file does not switch the query off for every app.

Two questions are asked of a checked answer, and they are the only ones that decide anything.

- A name is **served alone** at an address and port when the declaration marked as serving for that name is a route, and every route declaration of that name, marked or not, has `tcp` with that address, that port and no `scope`. An alias of the same name may exist; it is the fallback, as today.
- A declaration **points to** an address when it is a route with `tcp` whose `ip` is that address, on any port, or a route with `tcp` that has a `scope`, which the controller does not compare. A unix route and an alias never do, as today.

The controller compares the `tcp` values the gateway gave. It does not parse `backend` text on this path. A `source` is compared as it is with the name of the generated file. When a source is shown in a deploy's output or a log (`runtime.ex:619–625`, `706–730`), the copy shown is cut to 255 bytes and every byte outside printable ASCII is replaced.

*Rejected: tolerating a missing field with a default.* Review 10 of the controller rounds found the version 1 reader of `config check` accepting a body without `names` or a host without `source`.
*Rejected: "at most one serving declaration per name".* The first revision said this. It accepts a name with no winner, and a route marked false beside an alias marked true, either of which could authorise a stop with no route serving the new VM.
*Rejected: refusing an answer that holds a port 0.* It fails closed, but one unrelated declaration would disable confirmation for every app.

## D8. One module on each side

Gateway: a library module `mjolnir_gateway::serving` holds the status type, the builder of `applied` from a `LoadedConfig` and a `RouteTable`, the request parser with its table of operations, the peer rule, the bring-up of D5 and the listener. `main.rs` constructs it, hands the publisher the writing half and the listener the reading half. `CheckedHost` (`src/config.rs:416–423`) gains the parsed endpoint, filled at its three push sites (`config.rs:1307`, `1378`, `1451`). `config check --json` output does not change. A subcommand `mjolnir-gateway serving [HOST] [--socket PATH]` sends one request and prints the answer on standard output with exit 0, and on standard error the process id that answered, taken from the peer's credentials. On any failure it prints the reason on standard error and exits 1. It shows what the socket says. It does not make the check of D16; an operator compares the process id with `systemctl show -p MainPID mjolnir-gateway`.

Controller: `Mjolnir.Gateway.Serving` (`fetch/1`, the checks of D7 and D16, the two questions of D7). `Publisher` gains steps 2, 5 and the socket branch of 7. `RouteReconciler` gains the latest result and the stop step (D14). `Deploy.Runtime` hands the stop to the reconciler (step 14). `Deploy.Registry` gains the domain edit (D15). Tests inject the gateway with a `:serving` function beside the existing `:check`, `:reload` and `:read_applied` seams, and the list of the service's process ids with `:unit_pids`.

*Rejected: putting the listener in `main.rs` with the publisher.* Node `mjolnir-08hs.5` moves that glue into the library. New code should not have to be moved again.

## D9. The stop asks again

A confirmation is a statement about one instant. Today it is produced in the reconciler's worker, sent to the reconciler, sent to the deploy's process, and used after the deploy has taken a lock and waited for the previous VM to report its state, a call that may take up to ten seconds. Four of the findings of the controller rounds are about that distance: a confirmation finished after the deadline, the clock read before the last scan, a reply delivered late by a busy mailbox, and what the fresh check could no longer see. The present answer is deadline accounting: every late path must end unconfirmed.

On the socket path the statement "the domain is served alone by the new VM and nothing points to the old one" is taken fresh, by asking the gateway inside the stop step of D14. The publication's answer still has a job: it establishes that a load that began after the rename is live, and the step requires an answer from the same instance with a generation not lower than it. An answer from another instance keeps the VM; the next publication will note that instance.

The first revision placed this second question in the deploy's process and claimed the answer was at most a second old when used. Round 1 of the review showed that nothing bounded the time between that answer and the stop, and that another publication could change the table in it. D14 is the answer: the question, the registry count and the stop are one step of the process that starts publications.

The deadline then bounds how long anyone waits, and nothing else. If the gateway does not answer in the step, the VM is kept.

*Rejected: using the publication's answer for the stop on the socket path.* It keeps the accounting and the class of findings that came with it.
*Rejected: also requiring that the gateway is at rest in the step.* A reload in flight then began after the latest publication's load. The generated file has one writer, which is the reconciler, and the reconciler is inside the step, so that reload reads the file of the latest publication. It would only protect against an operator's edit of another file in the same second, which is the stated limit under "Not fixed here".

## D10. Nothing is written when the gateway already serves the routes

Step 2 is the part of `mjolnir-n3w1` that falls out of the query. Today a registry domain that can never be published (a stopped VM, a reserved name, an undeclared apex) makes the reconciler retry every 30 seconds, and every pass writes a file with a new id and reloads the gateway. With step 2 such a pass costs one `config check` and one request.

The generated file has one writer, the reconciler's worker, and step 2 runs in it. A publication is unchanged only when all six of these hold.

1. A0 is an answer (D7, D16).
2. The gateway is at rest in A0.
3. Its most recent reload was applied: `rejected` is null.
4. The generated file on disk holds exactly R. The comparison ignores the publication id line while that line exists: the file's own id is used to render R for the comparison.
5. The declarations in A0 whose source is the generated file are exactly R, compared as parsed endpoints.
6. Every route in R is served alone at its endpoint in A0.

Why each is needed. *4*: otherwise the next reload, whoever causes it, would load something else. *5*: otherwise a reload was missed or the gateway skipped a declaration. *2*: otherwise a load that read an older file may still swap in. *3*: otherwise the files as the gateway last read them cannot be loaded, and a confirmation would rest on a gateway that is refusing its configuration; the normal path runs and reports that. *6* was missing in the first revision, and round 1 of the review showed what follows without it: a hand-written drop-in adds H to X ahead of the generated file, the gateway loads both and serves X, the drop-in is then deleted from disk without a signal. The check in step 1 reads the disk and reserves nothing, the file equals R, the gateway's declarations from the generated file equal R, and every pass would skip while the gateway serves X until someone else reloads it. With condition 6 the first pass after the deletion sees that H is not served alone at its endpoint, takes the normal path, and the reload removes X.

A name that is deliberately not in R still lets the pass skip. An app whose apex is not declared, or whose name a drop-in reserves for good, is left out of R by step 1; nothing in the six conditions is about it, and step 8 reports it as left out, as today. That is the optimisation `mjolnir-n3w1` asked for.

A waiting deploy accepts an unchanged result like any other confirmation, and the stop step then asks again (D9). So step 2 is also how a confirmation that was missed is recovered 30 seconds later without another reload.

The retry interval, and when an app counts as left out, do not change. Step 2 never runs on the inference path.

*Rejected: comparing `applied.digest` with the digest of the check in step 1.* It would also work, but it makes the optimisation depend on two processes agreeing on bytes, the thing this change removes, and any unrelated comment edit would defeat it.
*Rejected: comparing every declaration of the answer with every declaration of the check in step 1.* The review offered it as the other way to close the gap. It would make the controller reload the gateway for any hand-written edit that an operator has saved and not yet applied, in files the controller does not own.

## D11. The fallback, exactly

The setting `:gateway_serving_query` (`MJOLNIR_GATEWAY_SERVING_QUERY`) has three values.

- `auto`, the default in this release. The socket path when the gateway answers in step 5. The inference path when, in step 5, no entry exists at the socket path. Unconfirmed in every other case.
- `off`. Always the inference path. The socket is never asked, also not in step 2.
- `required`. Never the inference path. A missing socket is unconfirmed. This is how the controller behaves after the removal change, and it can be tried in production before that change is written.

"No entry exists" is decided by `lstat` of the path, never by the error of a connection, and never by following a link. `:absent` is the one result `ENOENT` from `lstat`. Everything else is `:unavailable`: an entry that is not a socket, which includes a symbolic link of either kind, whose connection would report `ENOENT` although the entry exists; a directory of the path that is itself a link or not a directory; a permission error; a socket that refuses or times out; a peer that is not the gateway service (D16); a reply that fails D7.

The inference path is the present code, not a copy: `Publisher.confirm/3` and `await/6`, the publication id, and a stop decided on the body of the latest publication (D14). It is taken for a whole publication or not at all.

The fallback is not taken when an entry exists and does not answer, answers badly, or stops answering during the wait. In those cases a gateway that has the socket is unwell, or the path is not what it should be, and guessing from files is what led to the findings. The cost is one unconfirmed publication and a retry.

A missing entry is the one case that these share: an older gateway; a newer gateway under the older unit; a gateway that is stopped or restarting, whose runtime directory systemd has removed; and a newer gateway whose bring-up of D5 ended before the name existed. In each of them the inference is as correct as it is today, because this release's gateway still writes `applied-config`. A gateway rolled back in the wrong order leaves a stale socket behind, which is an entry, and so is unconfirmed and not inference; the rollback in the rollout section is written to leave none, and it was rehearsed for that.

Each use of the inference path under `auto` is logged as a warning that names the path. Each publication logs how it was confirmed (`socket`, `unchanged`, `inference`) or why it was not.

How it is tested: the existing cutover tests keep running against the inference path with their own expectations, selected by the `:serving` seam returning `:absent`; a common table of outcomes runs on both paths (task C4); a test with the real binary starts the gateway without `RUNTIME_DIRECTORY`, which is how an older gateway looks from outside, and confirms a publication by the marker; and before the controller is deployed, the rehearsal in the rollout runs the real transition between the two units.

*Rejected: falling back on any failure.* A short hiccup of the socket would silently move a deploy to the weaker evidence.
*Rejected: deciding from the version of the binary on disk.* The file on disk is not the process that is running.
*Rejected: no setting, detection only.* The rollback of the controller's new behaviour would then be a redeploy instead of one line and a four-second restart.

## D12. What stays for now, and the change that removes it

In this release the gateway keeps writing `applied-config` exactly as it does, so the controller of the previous release works against the new gateway. The controller keeps writing the publication id, because the inference path needs it. Nothing is deleted in this change (steer, point 1).

Node `mjolnir-08hs.7`, `remove-gateway-route-inference`, deletes them. It may start when all of these are true: the gateway and the controller of this change are both live in production; at least one controller release after that has shipped and run; in that time every publication on the host was confirmed as `socket` or `unchanged`, except while the gateway was restarting; and `required` has run in production for a day without an unconfirmed deploy that `auto` would have confirmed. That change makes the controller behave as `required` and deletes the setting and the inference path first. In a second step, once no controller release that reads the marker is a rollback target, the gateway stops writing it.

What that change will delete, so that this one is judged with it in view:

- `native/mjolnir_gateway/src/publish.rs`, all 262 lines, and in `main.rs` the fields `digest` and `marker_written` of `PublishState` (`1783–1786`), `MARKER_RETRY` and `install_marker` (`1789–1790`, `1823–1838`), the marker arm of the publisher (`1800`, `1816–1818`), the marker handling of `reload_from_disk` (`1891–1916`, which becomes the swap of D3), and the startup block that clears or refuses an old marker (`2241–2244`, `2256–2271`). With them go the seven `t05_` tests (`tests/live_gateway/main.rs:583–920`) and the marker helpers of the test harness. The `marker` kind of a refusal goes with them.
- In `lib/mjolnir/gateway/publisher.ex`: `confirm/3` and `await/6` (`223–274`), `read_applied/1` (`386–391`), `publication_id/0` (`393–396`), the id threaded through `publish/3`, `settle/4`, `rewrite/3` and the candidate helpers, and the fresh `config check` after the reload (`252`).
- In `lib/mjolnir/gateway/routes.ex`: the publication line of `render_toml/2` (`186–191`) and `publication_current?/2` (`217–224`). In `lib/mjolnir/gateway/config.ex`: `state_dir/1` and `applied_config_path/1` (`46–55`).
- The inference branch of the stop step, and the `:read_applied` seams in the tests.

What does not go away, and should not be expected to: `settle/4` (`publisher.ex:135–154`). It is the check before the rename. The running gateway cannot judge a file it has not loaded, and making it do so would mean sending it input. In the steady state step 2 returns before `settle` is reached. Because `settle` judges a candidate from the text of `config check --json`, the controller's reading of backend text stays as long as it does (see "What nodes .4 and .5 will be able to delete").

## D13. The classes of review finding

The ten controller rounds of `add-gateway-apex-certs` (`reviews/2026-12-28-code-controller*.md`, `reviews/2026-12-29-code-controller-*.md`) are the problem. For each class: what makes it impossible on the socket path, or where it is still handled.

| Class | Findings | On the socket path |
|---|---|---|
| A shadowed route, or one address spelled two ways | Round 1 finding 2, round 2 finding 2, the IPv6 scope note of round 6 | Impossible. The gateway says which declaration serves a name and gives each address in one spelling. The controller compares those values and parses no backend text (D7). On the inference path, and for the candidate before the rename, `Config.parse_backend/1` still does it. |
| A file that changes between the check and the reload | Round 6 finding 1, round 7 findings 2 and 3, round 8 finding 3 | After the reload: impossible. There is no second reading of the files; the answer is the table that was loaded. Before the rename it is still handled where it is today: a candidate check that does not list the controller's own declarations refuses the publication (`:route_not_in_check`), and a name that a passing edit pushed out is found by comparing W with what is served, which is now the gateway's statement. |
| A marker or a file that says more than is true | The findings of design reviews 4 and 5, round 1 finding 6, the `systemctl` note of round 4 | Impossible. Nothing is read from a file. A generation is a number in the memory of one process: it cannot survive a restart, and within a process it only grows. |
| An apex missing for one read | Round 8 finding 1, round 7 finding 2 | At confirmation: impossible, for the same reason as the file class. At step 1 the read is still of the files, and a route left out because of it is still restored by the retry that compares W with what is served. |
| Deadline accounting | Round 1 finding 13, round 2 finding 7, round 7 finding 4, the clock and reply-delivery notes of round 8 | No longer a safety matter on either path. The stop is decided in one step of the reconciler, on an answer taken in that step, with no publication able to start before the stop (D9, D14). The deadline still bounds the wait. The work after the reload is one small request per poll instead of a process and a scan of the whole inventory, so the cost that round 7 measured is gone. |
| A process left behind by a timed-out check | Round 3 finding 3, round 4 finding 3 | No process is started after the reload. Checking who answered is a read of a kernel file, not a command (D16). The candidate check and `systemctl reload` still run under GNU `timeout`, unchanged. |
| A partial answer accepted | Round 1 finding 2 (`hosts: [null]`), round 10 note 4 | Handled in one place (D7). |
| Reloading every 30 s for an app left out | Round 7, first note (`mjolnir-n3w1`) | Gone (D10). |

Not touched, because they are on the writing side: an obsolete render that publishes after a reconciler restart (round 2 finding 3, round 3 finding 1), and VM enumeration that uses up the publication's time (round 10 finding 1).

## D14. One decision point: the stop is a step of the reconciler

The reconciler is the only process that starts a publication (`route_reconciler.ex:204–215`), and a publication is the only thing in the controller that changes the generated file or signals a reload for it. Today the stop is decided in the deploy's process, under a lock that excludes neither the reconciler's next worker nor another deploy (`vm_lock.ex:5–13`, `runtime.ex:578–616`). The reconciler replies to a waiting deploy and can start the next publication in the same turn (`route_reconciler.ex:217–238`). So between the last look at the gateway and the stop, the table can change. This is true today on the inference path as well, whose body is taken when the publication ends and never refreshed (`publisher.ex:241–264`).

The decision moves into the reconciler. The **decision point** is one step that the reconciler runs itself, and while it runs it starts nothing. It runs only when no publication is in flight.

The reconciler keeps one new thing, `latest`: the result of the most recent publication that ended, which is either not confirmed, or confirmed with its path, instance, generation and checked answer (on the inference path, the body of the fresh check). A reconciler that has just started has none.

A deploy asks with `RouteReconciler.stop_previous/1`, giving the app, its domain, the new VM's address and port, the previous VM's id, the process it read that VM's state from and the address that process reported, and the count and epoch of the displacement. The reconciler does this:

1. If a publication is in flight, the request waits for it to end. When a publication ends, waiting requests are served before the next publication starts, also when one is already queued.
2. If the caller has died or withdrawn the request, drop it.
3. `latest` is not a confirmed publication: answer "keep". Earlier work is unresolved, and the gateway may be about to load a file nobody has confirmed.
4. Take the lock on the previous VM, trying for at most one second. Not obtained: "keep". The lock is held by the reconciler to the end of the step, so an adoption of that VM cannot write between the count and the stop, whatever happens to the deploy's process.
5. The process registered for the previous VM must still be the one the deploy read. Otherwise "keep".
6. Take the final answer. When `latest` came from the gateway (`socket` or `unchanged`): ask the gateway now. It must be an answer from the instance of `latest` with a generation not lower. When `latest` is `inference`: the body in `latest` is the final answer. It is the body of the most recent publication, and no publication has started since it ended. The body the deploy carries is not used.
7. On the final answer the domain must be served alone at the new VM's address and port, and no route declaration may point to the previous VM's address.
8. Read the registry count and epoch of the previous VM, last. They must equal those of the displacement.
9. Stop that one process, waiting at most `:vm_stop_timeout_ms`. Answer "stopped", or "keep" when the stop failed.

Any "keep" names its reason in the controller log. The deploy's output is the present line that names the previous VM.

What the step guarantees: from the final answer to the return of the stop, no controller publication starts, and none was in flight. A publication that is asked for in that time waits in the reconciler's mailbox and runs afterwards. What can still change the gateway's table in that time is outside the controller: an operator's edit and signal, and a restart of the gateway. A reload caused by the certificate reconciler (`lib/mjolnir/gateway/certs.ex:943`) or by a restart reads the same generated file, which only the reconciler writes.

How long the reconciler is held by one step: one second for the lock, one second for the answer, the registry call, and the stop, which for a VM that has just answered a state request is normally well under a second and is bounded by ten. The state request itself, which is the call that can take ten seconds on a wedged VM, stays in the deploy's process (step 13 of D6) so that it never holds publications.

The deploy waits for the reply for as long as it waits for a publication today (`publish_timeout_ms`, 45 seconds). When it gives up it withdraws the request and reports the VM as kept. A request that is already in its step cannot be withdrawn. If the step then stops the VM, the reconciler logs that it did so after the deploy stopped waiting. The report was wrong in the safe direction.

Two consequences, stated so nobody is surprised by them.

- A deploy whose route was changed again before its stop step keeps its previous VM. Example: B replaces A and is confirmed; C replaces B, and C's publication is already running when B asks. B's step runs after C's publication and finds the domain at C, not at B, so A is kept and named, and C's own step stops B. When C's publication is only queued, B's step runs first and stops A. Nothing later stops a kept VM by itself; that is the present behaviour of every unconfirmed deploy.
- A deploy that asks before the reconciler has confirmed any publication, for example in the seconds after a controller restart, waits for the publication in flight or keeps.

*Rejected: an authorisation that the reconciler hands to the deploy and cancels when a publication starts.* The deploy would still stop the VM in its own process, a moment after the reconciler said yes, and the next publication could start in that moment unless the reconciler waited for the deploy to report back. That is a lock held across two processes, with a timeout that decides who is right.
*Rejected: a second lock taken by the worker and by the deploy.* It adds an ordering between two locks, and the reconciler already is the one place where publications begin.
*Rejected: keeping the VM whenever a publication is in flight.* A deploy starts a VM, the VM's events ask for a render, and so a second publication is often in flight when the first one's deploy comes to its stop. Nearly every deploy would keep its previous VM.
*Rejected: running the whole of today's `VM.stop_if` in the reconciler.* It begins with the state request, and a wedged VM would hold every publication for ten seconds.

## D15. A domain edit changes the row as it is

The cutover rule forbids stopping a VM that any app entry named after the replacement. The deploy learns of such an entry from a count that the registry raises on every write naming a VM (`deploy/registry.ex:147–163`, `249–254`), and the count is read last. An adoption takes the VM lock before it reads and writes (`api/adopt.ex:48–71`). Setting or removing an app's domain does not: it reads the row, and later writes back a complete row built from what it read, the VM id included (`api/domains.ex:84–90`, `126–133`, `257–270`). A domain edit that read the row before a deploy and writes after the deploy's last count read puts the displaced VM's id back into the registry, raises its count too late, and the next render routes the domain to a VM that is being stopped.

The registry gains one operation, `Registry.set_domain(app, domain_or_nil)`. It runs inside the registry process, on the row as it is at that moment: it replaces the domain and the time of the update, keeps every other field, the VM id among them, writes the row and raises the count of the VM that row names. `Domains.set_domain/3` and `Domains.remove_domain/2` call it in place of their read and write. Their validation and their errors are unchanged, and the row they read first is used only to say `not_found` early.

So a domain edit can never name a VM that the row no longer names. It always applies to the current VM. The three other writers of the registry are a deploy, which names the VM it has just created, and an adoption, which holds the lock that the stop step holds (`runtime.ex:501`, `adopt.ex:66`).

One more thing this repairs, found while reading the code and not yet run as a test: the row that a domain edit writes today is built from seven fields (`domains.ex:260–271`), and `Registry.put` takes every other field from what it is given (`registry.ex:211–236`), so a domain edit erases `guest_kind`, `guest_pin`, `image_digest` and `image_path` of the app. With the new operation they stay.

*Rejected: a version on the row, and refusing a write that carries an old one.* It works, but every caller then needs a retry, and the only stale writer is this one, which has no reason to carry a row at all.
*Rejected: taking the VM lock in the domain edit.* The lock names a VM, and the edit would have to read the row to learn which, which is the race again.

## D16. Every answer is checked to come from the gateway service

A listener at the path is not evidence that the public gateway answered. A second copy of the gateway on other ports with the same path override can answer, and its table need not be the public one. A copy that read the files early and bound the path late would also answer, with an instance id that is new and a table that is old. The directory belongs to the gateway's user, so any process of that user can put a socket there.

The controller therefore checks who answered, on every answer it uses: A0, A1, every poll, and the final answer of the stop step. There is no answer that skips the check and no setting that turns it off.

The mechanism: on its own end of the connection the controller reads the peer's credentials from the kernel (`SO_PEERCRED`), which give the process id of the process that called `listen` on the socket. It reads the list of processes in the control group of the unit, `/sys/fs/cgroup/system.slice/mjolnir-gateway.service/cgroup.procs` (`:gateway_serving_unit_procs`). The answer is used only when that process id is in the list both before the connection is made and after the answer has been read. A list that cannot be read, is empty or is not a list of numbers, and credentials that cannot be read, make the result `:unavailable`.

Why this identifies the gateway. systemd places the processes it starts for a unit in the unit's control group, and their children stay in it. The file is owned by root and only root can move a process into the group. The serving gateway starts no child process (the one `Command::new` outside tests is in the `--owner` subcommand, `src/acme.rs:215`). The unit runs one command for a reload, `/bin/kill`, which never listens. So a listener whose process is in that group is the process systemd started as the gateway, and systemd starts a new one only after the group is empty.

What is still trusted: the gateway process that systemd runs for the unit, which is the binary root installed; systemd; the kernel; root. What is no longer trusted: another process under the gateway's user id that listens at the path; a second copy of the gateway, whoever started it and on whatever ports; a copy that started earlier and binds later. None of these is in the unit's control group. The order in which two gateway processes started is not relied on at all, because another instance always starts the count again (D6, step 7).

What it does not defend against, stated exactly. A process that runs as the gateway's user and sets out to deceive could keep a listener open in a child after its parent has died and arrange for a later gateway process to receive the dead parent's process id. That needs control over process ids and over when the gateway restarts, and a process with those means and that user id can already signal the gateway and read its keys. The check is against a stray or second process and against accident. And a compromised gateway process is still the gateway (D4).

Measured in a Mjolnir VM (Linux 6.12, systemd 255.4, 2026-12-29) with a unit of the same shape (`Type=exec`, a service user, `RuntimeDirectory`): the peer process id read by the client equalled the unit's `MainPID` and was the only entry in `cgroup.procs`, read from Erlang with `inet:getopts(Socket, [{raw, 1, 17, 12}])`; a copy started by hand as the same user was in another control group; the service user could not write `cgroup.procs`; the file read took 0.12 ms. On the production host on the same day: systemd 255.4, a unified control group hierarchy, the unit's control group is `/system.slice/mjolnir-gateway.service`, and its `cgroup.procs` held one process id, equal to `MainPID`.

*Rejected: comparing the peer with `MainPID` from `systemctl show`.* It is the same identity, asked with a process per answer. In the VM one call took about 170 ms against 0.12 ms for the file, and it brings back a process that can be left behind by a timeout, one of the classes of D13. The control group also needs no bookkeeping of which invocation was seen.
*Rejected: a socket that systemd owns and passes to the service (socket activation).* Its lifetime would be exclusive, but a connection to such a socket starts the service, and a question must never start the gateway. The socket would also outlive the process, so "no entry" would stop meaning "no gateway that has the socket", which is what D11 rests on.
*Rejected: trusting the path because of the directory's owner and mode.* That is the first revision. The owner is the user whose other processes are the problem.
*Rejected: a secret that the gateway proves it knows.* A process with the gateway's user id can read what the gateway can.

## Rollout

Every step can be undone without the others. Production steps are run by the owner, under the grant on `mjolnir-08hs` once the review has accepted and the Linux tests pass, with the rollback prepared first.

Preconditions, checked on the host before step 1 and recorded:

- **P1.** The gateway reads `/etc/mjolnir/gateway.toml` and the drop-ins in `/etc/mjolnir/gateway.d`, which are the files the controller writes and checks: `/etc/mjolnir/gateway.env` sets neither `GATEWAY_CONFIG` nor `GATEWAY_CONFIG_D` to anything else, and the gateway is not in environment mode. (On 2026-12-29 the file set neither.)
- **P2.** `systemctl show -p ControlGroup mjolnir-gateway` prints `/system.slice/mjolnir-gateway.service`, `/sys/fs/cgroup` is `cgroup2fs`, and `cgroup.procs` there holds exactly the unit's `MainPID`. The unit has no `Delegate=` and no `KillMode=` other than the default.

0. Save the running gateway binary, its unit file, `gateway.toml` and `gateway.d`, as in the last rollout. Record for every public host what it serves, and the contents of `applied-config`.
1. **Gateway.** `./scripts/deploy.sh root@45.76.77.97 --gateway`. It installs the binary and the unit and restarts the gateway, as every gateway deploy does. Then check: `/run/mjolnir-gateway` is `mjolnir:mjolnir 750` and `serving.sock` is `srw-------`; `mjolnir-gateway serving` as root prints a table whose hosts equal those of `config check --json` and whose digest equals `applied-config`, and names a process id equal to `MainPID`; a `systemctl reload` raises the generation by one and leaves the marker correct; a connection as another user gets nothing; every public host and QUIC answer as recorded. The controller in production still confirms by the marker and does not know the socket exists.
   *Rollback, in this order, each line checked before the next:*
   1. `systemctl stop mjolnir-gateway`, while the unit that declares the runtime directory is still the installed one. The public gateway is down from here, for about as long as a restart.
   2. `test ! -e /run/mjolnir-gateway && test ! -L /run/mjolnir-gateway`. If something is there: when it is a directory that holds only the socket `serving.sock`, remove that socket and the directory; anything else, stop and look.
   3. Put back the saved binary and unit. `systemctl daemon-reload`.
   4. `systemctl start mjolnir-gateway`. The unit is active, every public host answers as recorded, `applied-config` holds the digest of `config check --json`.
   5. With the new controller on `auto`: ask for a publication and see it logged as confirmed by `inference`.
   The order matters and was measured (same VM, systemd 255.4): with the old unit put back and `daemon-reload` run *before* the stop, the directory and the socket stayed after the restart and after a later stop, and the next process could not bind (`EADDRINUSE`); stopped first, nothing was left. A socket left behind is an entry, so `auto` would refuse to infer (D11) and every publication would stay unconfirmed. If that state is ever met, the cure is step 2 above. Setting the controller to `off` is a separate action that also ends it.
2. **Controller.** First the rehearsal, task R2a: in a Mjolnir VM with systemd, install the gateway of this change with its unit and a copy of the production configuration, and run the new controller's publication against it with the setting on `auto`: confirmed as `socket`. Then perform the rollback of step 1, lines 1 to 5, to the saved binary `899b72c6` (on the host under `/var/lib/mjolnir/rollback/gateway-2026-12-29`) and the saved unit: the publication of line 5 is confirmed as `inference`. Then go forward again with the deploy's own sequence: confirmed as `socket`. Then deploy the controller with the call page artifact variables (`--app-only`), with the setting unset. Check: the routes in `apps.toml` are the same apart from the id; the log shows a publication confirmed as `socket` and later ones as `unchanged`; a redeploy of a test app with a custom domain stops its previous VM; with the gateway's reload made to fail on a test host name the deploy keeps the previous VM and names it.
   *Rollback, fastest first:* set `MJOLNIR_GATEWAY_SERVING_QUERY=off` in `/etc/mjolnir/env` and restart the controller (about four seconds, VMs keep running); or deploy the previous controller release, which needs only the marker; or roll the gateway back as in step 1, after which the controller under `auto` uses the inference by itself.
3. **Watch.** Node `mjolnir-08hs.7` has D12's conditions as its entry gate. Until they are met, count publications by how they were confirmed. Any `inference` outside a gateway restart, and any unconfirmed deploy, is looked at before the conditions are called met.

## What nodes .4 and .5 will be able to delete

Node `mjolnir-08hs.4` retires the Elixir copy of the gateway's parser. This change does less for it than the first revision claimed. After the removal change the controller no longer reads backend text to *confirm* anything, but `settle` still judges a candidate file from the text of `config check --json` (`publisher.ex:135–159`, `177–183`), and that output carries backends only as written (`src/config.rs:1827–1859`). So `Config.parse_backend/1` and its helpers (`lib/mjolnir/gateway/config.ex:178–199`, `315–349`) cannot go when inference goes. They can go when the offline check also gives each endpoint as the gateway parsed it, which changes the check's JSON and belongs in the contract of node .4, or they stay for that one comparison. What this change does give node .4: the answer's endpoint fields are the representation such a check would print, `Serving` already holds the two questions of D7 as comparisons of parsed values, and the answer reuses the field names of `config check`. `Gateway.Classify` (`lib/mjolnir/gateway/classify.ex:26–67`, `77–87`) answers questions about files on disk and about a document a caller supplies. The answer's `host` part answers a different question, the live class of a name, and replaces none of them.

Node `mjolnir-08hs.5` moves the publisher glue out of `main.rs`. The status, the answer builder and the listener are already a library module with a writing half and a reading half (D8), so `run_publisher` and `reload_from_disk` can move without touching the query; and once `publish.rs` is gone the swap is a step in memory that a library test can drive without a process, a signal or a state directory.

## Not fixed here

- An operator who adds a hand-written route to a VM's address at the moment that VM is being replaced can still route to a stopped VM. The present design has the same gap. D14 excludes the controller's own publications from the stop decision, not an operator's edit and signal.
- A signal that has been delivered but whose reload has not begun cannot be seen (see the spike).
- If the publisher task of the gateway dies while at rest, reloads stop and the counters stop, equal to each other. Questions are still answered and the answers are true: the table shown is the table served. An unchanged publication (D10) can therefore still be confirmed, and a stop decided on it is right. A publication that needs a reload ends unconfirmed at its deadline, every time, until the gateway is restarted. Nothing notices this by itself. A gateway that exits when its publisher ends, so that systemd restarts it, would; that is a change of the gateway's behaviour and is not made here (see "needs" in the report to the orchestrator).
- A deploy whose route is changed again before its stop step keeps its previous VM, and nothing later stops a kept VM (D14).
- The marker read of the inference path is unbounded (D4).
- An adversary with the gateway's user id who can steer process ids (D16).

## Unverified hypotheses

- `q1`: one query after SIGHUP can be tied to a reload that began after the file was put in place. **go.** Confidence high. Verification: read from the code (`main.rs:1795–1821`, `1854–1863`, `2235–2239`, `2484`, `2544`) and the five existing tests named in the spike section, run at `0b0029e3`. The counter itself is not prototyped; tasks G2a to G2c are its tests. No separate synthesis file: the spike section above is the finding.
- The Rust side of D5 step 4: that the socket crate in use lets the gateway set the mode on the unbound socket before `bind`. The kernel behaviour is measured (D5); the crate call is not. If it cannot be done, the builder reports before choosing another way, because a `chmod` by path is what D5 forbids. On macOS, where tests run, `fchmod` on a socket is not supported; there the directory rule of D5 step 1 and the peer rule keep others out, and the mode test runs on Linux.
- The heap cap of 64 MiB in D7 is a figure, not a measurement. Task C1 has the test that sets it: an answer with 2,100 routes passes with room, and 8 MiB of nested arrays ends the process and not the controller.
- That a domain edit today erases the four guest fields (D15) is read from the code and not run.

## Answers to review round 1

One entry per must-fix finding of [`reviews/2026-12-29-advise-1.md`](reviews/2026-12-29-advise-1.md): what changed, and where to check it. "Spec" is `specs/gateway-serving-query/spec.md`.

1. **The final observation can be superseded before the stop.** Accepted, on both paths. The stop is now one step of the reconciler, which is the only starter of publications: the final answer, the registry count and the stop happen there with no publication in flight and none able to start; a request waits for a publication in flight and keeps the VM when the latest publication is not confirmed. On the inference path the step uses the body of the latest publication, not the one the deploy carries. Where: D14 (new), D9 (rewritten), D6 steps 9 and 13 to 14 and its table; spec requirement "The stop is decided and carried out in one step of the reconciler" and its scenarios; tasks C3 and C5d (a paused step, a queued successor, a started successor, a delayed inference reply). The operator's edit stays a stated limit ("Not fixed here", first item).
2. **The "no later reference" condition has an uncovered writer.** Accepted. A domain edit no longer reads a row and writes it back; the registry applies it to the row as it is, so it cannot name a displaced VM. Where: D15 (new); spec requirement "A domain edit changes the registry row as it is"; tasks C7 and C5e (a real domain edit paused across the final count read; the existing test of the other ordering at `cutover_test.exs:982–990` is kept).
3. **D10 can keep a transient shadow live forever.** Accepted. A pass skips only when, in addition, every generated route is served alone at its endpoint in the live answer and the gateway's most recent reload was applied; a name deliberately left out of R still lets the pass skip. Where: D10 conditions 3 and 6 with the reviewer's sequence; spec requirement "Nothing is written when the gateway already serves the routes", scenario "A shadow that is gone from disk"; task C5f, with a simulated gateway that keeps its table until it is reloaded, for a registry name and an extra name.
4. **A listener at the path is not evidence that the public process answered.** Accepted. Every answer the controller uses is checked against the unit's control group with the kernel's peer credentials, read on the controller's end; another instance no longer counts as applied but starts the count again, so the order of two starts is not relied on; the gateway takes the path only when it is free or holds a socket of its own that refuses a connection, never touches a link or another kind of entry, and sets the mode before the name exists; the controller decides "absent" by `lstat` only. Where: D16 (new), D5 (bring-up, with measurements), D6 step 7 first rule, D11 (absence), D4; spec requirements "The controller accepts an answer only from the gateway service" and "The gateway takes the socket path only when it is free or provably stale"; tasks G3, G7, C1, C5b. The measurements are in D5 and D16.
5. **D7 accepts contradictory replies and leaves the resource bound incomplete.** Accepted. Fields are typed; `rejected` is null exactly when the generation equals `finished` and otherwise names `finished`; every name has exactly one winner, a route when it has a route; "served alone" requires the marked declaration to be a route at the endpoint; aliases carry no endpoint. The reason of a refusal is no longer free text but a word from a closed list, so nothing that quotes configuration crosses the socket; a displayed source is cut and cleaned. The exchange runs in a process with a capped heap and one monotonic deadline, decodes only a complete line, uses string keys, and hands on a reduced term without unknown fields. The unbounded marker read of the fallback is named in the trust statement. Where: D1 (`rejected`, `kind`), D7 (rewritten), D4 (the paragraph "One exposure of the fallback remains"); spec requirement "An answer is used whole or not at all" and its scenarios; tasks C1 and C5c.
6. **A single poll can require opposite decisions.** Accepted, and resolved one step further than a precedence: the gateway is judged only at rest, where "most recent attempt applied" and "most recent attempt refused" exclude each other, and in the reviewer's sequence the answer is the refusal. Where: D6 step 7 and "Why the gateway is judged only at rest"; spec requirement "The controller confirms a publication by asking the gateway", scenarios "Applied, then refused, before the next poll", "Refused, then applied" and "A refusal while another reload runs"; task C5a. The restart case is aligned with step 8: a confirmed publication with the name left out, and a pending deploy (D6 step 10; task C5a, fourth line).
7. **Gateway rollback does not establish the absence that `auto` requires.** Accepted, and reproduced: with the old unit reloaded before the stop, the directory and socket stayed. The rollback is now stop, verify nothing is left, put back, reload the unit, start, and observe an `inference` publication; `off` is named as a separate action. Where: Rollout step 1 (five lines and the measurement), D11; task R2a rehearses the real transition between the two units in a VM with systemd, with the controller on `auto`; task O2 puts the sequence in the runbook.
8. **The acceptance tests do not prove the two ordering edges, and C4 cannot pass literally.** Accepted. The counter is observed at a gate before the first read (G2a); the intermediate table is held at `reload:done` so it cannot be missed (G2b, G2c); the controller's order is tested by the identity of the installed file at the moment of A1 and by the order of calls (C5a, first line); each of the three wrong implementations is named with the test it fails. The spec scenario is qualified with a route that no older table holds and a successful later load. C4 is split into a table of outcomes common to both paths and assertions that belong to one path, with zero marker reads and zero checks after the rename on the socket path. Where: tasks G2a to G2c, C4a, C4b, C5a; spec requirement "An answer names the load it comes from", scenarios "A reload that had already read the old file" and "The wanted route is live from an older load".

The four "can follow" notes. *1, liveness:* taken as wording (spike property 2 and "what the proof covers", D1 counters and instance, D11's list of missing-entry cases, "Not fixed here" on a dead publisher). A gateway that exits when its publisher ends is larger and is left to the orchestrator as a bead. *2, test matrix:* taken as test lines in G6, G7 and C5g. *3, deletion estimate:* corrected in "What nodes .4 and .5 will be able to delete" and D12; the alias port is documented in D1. *4, port zero:* the restriction is removed instead of documented, since port 0 is now a valid entry that never matches (D7), with a test line in C5c.

The orchestrator's decisions after round 1. Later read-only operations, `bad_request` for an unknown one, and the fact about a certificate answer are in D2 and in the spec requirement "The socket only reads, and only for root and the gateway's own user". The ADR is `0025`. Removal is node `mjolnir-08hs.7`.
