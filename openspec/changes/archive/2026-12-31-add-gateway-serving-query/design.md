# Design

Revision 4, after review rounds 1 to 3 ([`reviews/2026-12-29-advise-1.md`](reviews/2026-12-29-advise-1.md), [`advise-2`](reviews/2026-12-29-advise-2.md), [`advise-3`](reviews/2026-12-29-advise-3.md)) and the orchestrator's decisions in [`steer.md`](steer.md). Line numbers refer to commit `0b0029e3`. `lib/` and the gateway crate are the same there, at `87eec25f` (the controller in production, which the text calls "the deployed controller") and at `b2e8a3b1`. "The cutover rule" means design D8 of the archived change [`add-gateway-apex-certs`](../2026-12-29-add-gateway-apex-certs/design.md): a deploy stops the VM it replaced only when the gateway has applied a configuration in which the app's domain points to the new VM and no host points to the previous one. That rule, its registry conditions and the code that evaluates them are not changed here.

**Scope after round 3.** Three review rounds showed that rebuilding the stop of a previous VM inside this change does not converge, and the orchestrator returned the change to its goal (steer, points 16 to 19). The change now does five things. The gateway serves a read-only socket that says what it serves (D1 to D5). The controller has one client for it (D7, D16). A publication is confirmed with the gateway's answer in place of the marker file, and the marker path stays as the fallback (D6, D11, D12). The deploy asks once more just before it sends the stop, and that answer can only keep the VM (D9). A pass that would change nothing writes nothing (D10). The stop itself stays where it is in the deployed controller, with every condition evaluated by the same code on the same input; "What this change promises" lists each condition with its place in the code. There is no D14 and no D15 in this document: the stop as a step of the route reconciler and the domain edit on the current row are the provisional draft [`add-serialised-vm-stop`](../2027-01-01-add-serialised-vm-stop/design.md) (bead `mjolnir-08hs.9`). The last section, "Answers to review rounds 1 to 3", says for each finding whether it is fixed here, moved there, or gone with the stop step.

## What exists

The gateway has one task that owns every change of the live route table, `run_publisher` (`native/mjolnir_gateway/src/main.rs:1795`). A SIGHUP is received in the accept loop, which calls `reload.notify_one()` (`main.rs:2484`, `2544`). The publisher wakes on `reload.notified()` and runs `reload_from_disk` to its end before it looks for the next wake-up (`main.rs:1812–1815`). `reload_from_disk` reads the files (`main.rs:1860–1863`), builds a table, and swaps it in (`main.rs:1898`). A load that fails keeps the previous table (`main.rs:1870–1879`). After a swap the gateway writes the digest of the loaded files to `applied-config` (`src/publish.rs:131`).

The controller writes `gateway.d/apps.toml` with a new publication id in a comment (`lib/mjolnir/gateway/routes.ex:186–191`), validates the candidate with `config check --replace` (`lib/mjolnir/gateway/publisher.ex:135–154`), renames it, runs `systemctl reload`, and then polls: it reads `applied-config`, runs `config check` again over the files on disk, and treats the publication as confirmed when the marker equals the digest of that fresh check and the file still carries its id or a later one (`publisher.ex:241–274`). The deploy then decides the stop on the host list of that fresh check (`lib/mjolnir/deploy/runtime.ex:578–616`), in its own process, under a lock that names the previous VM only (`lib/mjolnir/deploy/vm_lock.ex:5–13`).

The fresh check is a second process reading the files at a later moment. Everything it says about the running gateway is an inference joined by a digest. This revision keeps that join, because the conditions for a stop judge the body of that check, and changes where the gateway's side of the join comes from: the process, not a file.

## Spike q1: can a query after SIGHUP be tied to the reload it caused?

**Verdict: go, with a counter of reload attempts. The digest alone is not enough, and the counter alone is not enough. An answer carries both.** The review found this sound within one gateway process, and that is the only way it is used: counters of two processes are never compared (D6, step 7).

The controller does not need the reload that *its* signal caused. It needs a weaker and exact fact: the table now live was loaded by a reload that began after the route file was put in place. Three properties of the present code give that.

1. *Loads are strictly one after another.* Only the publisher task swaps the table, and it awaits one `reload_from_disk` to its end inside the `select!` arm (`main.rs:1812–1815`). There is no second writer of `routes` (`main.rs:1898` is the only `routes.store`).
2. *Once the handler is registered, a signal is never lost and never joins a load already running.* `Notify::notify_one` stores one permit when nobody is waiting, and nobody is waiting while a load runs, because the `Notified` future is created anew at each turn of the loop. So a signal that arrives during a load starts one more load after it. Tokio's signal stream may merge several signals into one event, but an event is always delivered after the last signal it stands for. The handler is registered during startup (`main.rs:2235–2239`), after initialisation and after the dispatch of the command-line subcommands. A SIGHUP that arrives earlier than that ends the process, which the unit restarts (`RestartForceExitStatus=SIGHUP`); the new process reads the files when it starts.
3. *A load reads the files after it begins.* The read is the first thing `reload_from_disk` does (`main.rs:1854–1863`).

From these: let the gateway count reload attempts, raising the counter before the attempt reads any file, and report with each answer the number of attempts started and the number of the attempt whose table is live. If the controller reads `started = s` after it renamed the file, then every attempt numbered above `s` began after that read, so after the rename, so it read the new file or a later one. An answer whose live table comes from an attempt numbered above `s` is therefore the fact the controller needs.

What the proof covers and what it does not. It orders reads. It does not identify the signal, and it does not show which files a load consumed: the gateway can be configured to read another drop-in directory, and it skips a drop-in it cannot parse. So the rollout requires that the gateway reads the files the controller writes (rollout precondition P1), and a confirmation still compares the digest in the answer with the digest of a fresh check of those files (D6, step 7). Whether the controller's signal is followed by an attempt is a matter of liveness, not of safety: it is when the publisher task is alive and the process survives the signal. When it is not, no generation above `s` appears and the publication ends unconfirmed at its deadline.

Why not the digest alone. Loading the same bytes twice gives the same digest, so a digest cannot tell an earlier load from a later one. That is the reason the present design writes a publication id into the file. It also cannot show a load in flight. Example, which the content of the table cannot rule out either: the live table routes H to VM A; the file on disk routes H to B and a reload that has already read it is stalled; a deploy now moves H back to A and renames a file that routes H to A. The live table already shows "H to A, nothing to B", yet the stalled reload will put "H to B" live a moment later. Only the counter shows that the live table is older than the rename.

Why not the counter alone. It says when, not what. The answer must also carry the table.

Evidence that was run: the existing tests of properties 1 and 2 pass at `0b0029e3` (`cargo test -p mjolnir-gateway --test live_gateway`, five selected tests, 6.4 s): `t04_a_signal_during_a_reload_is_applied_afterwards`, `t05_marker_after_a_burst_of_forty_signals`, `t05_marker_keeps_the_live_digest_after_a_rejected_reload`, `t13_reload_signal_during_startup_is_applied_once_the_gateway_is_ready`, `t13_two_reload_signals_100_ms_apart_order_one_certificate`. No prototype of the counter was built: it is two integers written by the one task that already orders the loads. Tasks G2a to G2c are the tests that would prove the verdict wrong, and if they cannot be made to pass the build stops there.

One limit, stated so nobody relies on more: a signal that has been delivered but whose attempt has not begun is invisible. The answer says "no reload in flight" although one is about to start. That attempt reads the files after the answer, so it cannot bring back older content. D10 depends on exactly this.

## What this change promises

Two parts and a list of what is not covered. The claim does **not** say that no sequence of events can stop a VM that is still routed.

**Part 1. Never weaker than the deployed controller, by construction.** The stop of a previous VM stays where it is in the controller of commit `87eec25f`: in the deploy's process, under the same lock, with every condition evaluated by the same code on the same input. The files named are under `lib/mjolnir/` at that commit. Each row is a condition that must hold before a stop is sent.

| | Condition at `87eec25f` | Where | Here |
|---|---|---|---|
| 1 | The registry write succeeded, the stored domain is not empty and routes are enabled. Otherwise the cutover is the immediate one. | `deploy/runtime.ex:498–514` | Unchanged |
| 2 | A publication that started after the write returned confirmed inside the caller's wait. | `deploy/runtime.ex:559–560`, `756–779`; `gateway/route_reconciler.ex:83–98`, `192–238` | Unchanged. What makes a publication confirmed is row 12 |
| 3 | The domain is not among the names the publication left out. | `deploy/runtime.ex:562–564`; `gateway/publisher.ex:64–67`, `167–183` | Unchanged, judged on the check body |
| 4 | The new VM's live address is known. | `deploy/runtime.ex:580–584`, `661–672` | Unchanged |
| 5 | In the publication's check body the domain has a route, and every route declaration of it is the new VM's address and port. | `deploy/runtime.ex:586–588`; `gateway/config.ex:250–266` | Unchanged |
| 6 | A previous VM exists and is not the new one. | `deploy/runtime.ex:592–593` | Unchanged |
| 7 | No other row and no configured extra named the previous VM at the write. | `deploy/runtime.ex:595–596`; `deploy/registry.ex:256–268` | Unchanged |
| 8 | Under the lock on the previous VM: its registered process is resolved once, its state is read from that process and shows it running, and that process is still the registered one. | `deploy/vm_lock.ex:10–13`; `deploy/runtime.ex:599`; `vm.ex:506–516` | Unchanged |
| 9 | The previous VM's address is known; every host entry of the check body is complete; row 5 holds again; and no route in the body points to the previous VM's address on any port. A TCP backend the controller cannot read counts as pointing to it. | `deploy/runtime.ex:602–606`, `646–657`, `685–701`; `gateway/config.ex:232–243`, `315–338` | Unchanged |
| | *The veto (D9).* | New, between rows 9 and 10 | Added. It can only keep |
| 10 | The registry count and epoch of the previous VM, read last, equal those of the displacement. A read that fails keeps. | `deploy/runtime.ex:607`, `630–644`; `deploy/registry.ex:123`, `184–186` | Unchanged, and still the last read |
| 11 | Immediately before the stop is sent, the process is still the registered one. Only that process is stopped, and a stop that fails or times out is not followed by a kill by id. | `vm.ex:518–534` | Unchanged |
| 12 | A publication is confirmed only when the candidate passed its check, was renamed and a reload was asked for; the generated file then carries this publication's id or a later one; a fresh `config check` of the files succeeds; its digest equals the digest the gateway says it applied; and the clock, read last, is before the deadline. | `gateway/publisher.ex:47–78`, `135–163`, `241–274`; `gateway/routes.ex:217–224` | One term changes its source (change 1). Everything else unchanged |

Exactly two things change (steer, point 17).

1. *Where "the digest the gateway says it applied" comes from.* At `87eec25f` it is the content of the file `applied-config` (`publisher.ex:243–246`). On the socket path it is `applied.digest` of the gateway's own answer, taken only from an answer that is at rest, from the noted instance, with its most recent reload applied and a generation above the count noted after the rename (D6, step 7). The fresh check, the comparison of the two digests, the publication id and the clock are the deployed code. So the body that conditions 3, 5 and 9 judge is still the body of a root-run `config check` over the files on disk, tied by digest to what the gateway loaded, exactly as today.
2. *One added veto* between rows 9 and 10 (D9). It is one more condition. It replaces none.

From this: a stop is sent only when rows 1 to 12 held, each evaluated by the code that evaluates it today. Wherever one of rows 1 to 11 fails, the previous VM is kept, as today. Row 12 differs in the one term, and that term is at least as strong: the marker says that some load with this digest was swapped in; the answer says that the table live at that instant has this digest and was loaded after the rename. There is one intended consequence, which steer point 13 names: a deploy that the deployed controller kept only because the marker was late or missing can now complete. Under the setting `off`, and whenever a publication is confirmed by the fallback, nothing differs at all.

The pass that writes nothing (D10) is a second way for a publication to be confirmed, and it is new. Its conditions are stated so that row 12 means the same thing and is observed in the same order: the gateway's word is taken first; the generated file is read after it and holds what would be written; and the body handed on is that of a `config check` run after it, whose digest equals the digest of the table the gateway served at rest (D10).

What the gateway's word can do to a stop is therefore what the marker's word can do today, plus a veto. The gateway process contributes a digest and two counters to a confirmation. The host list that the conditions judge still comes from a root-run check of root-owned files (D4).

**Part 2. What the socket closes.** Six sequences. In each the deployed controller does what the third column says.

| | Sequence | Deployed controller | This change | Where | Spec scenario | Test |
|---|---|---|---|---|---|---|
| T1 | The gateway applied the files, and its marker is late or was not written (the write after the swap failed and is being retried). | Unconfirmed at the deadline. The deploy keeps a previous VM that nothing stops later. | Confirmed on the gateway's answer. | D6, step 7 | "Confirmed by the gateway where the marker would have been late" | C4a |
| T2 | A marker in the state directory that does not describe the table the running gateway serves: left over, put back, or written by another process of the gateway's user. | Believed when it equals the fresh digest. | Not read. The digest comes from a process of the gateway unit's control group (D16). | D6, D16 | "A marker that says more than is true" | C5a |
| T3 | The table that is live when the controller looks was loaded before the rename, by a reload this publication did not cause. | Excluded by the publication id alone. | Excluded by the reload counter; the id check stays beside it. | Spike, D6 step 7 | "The live table already looks right" | G2a to G2c, C5a |
| T4 | The gateway refuses the reload. | Waits ten seconds, then unconfirmed. | Unconfirmed when the gateway says so. | D6, step 7 | "The gateway refuses the reload" | C5a |
| T5 | Between the confirmation and the stop, a reload that has finished changed the live table: another name now routes to the previous VM's address, or the domain is no longer served at the new VM. Or a reload is in flight at that moment. | Stops on the confirmation's body, which can be more than ten seconds old because the previous VM's state is read in between. | The veto keeps the VM. | D9 | "A route to the previous VM is live just before the stop", "A reload is in flight just before the stop" | C5d |
| T6 | A registry domain that can never be published. | Writes the file and reloads the gateway every 30 seconds. | Writes and reloads nothing. | D10 | "An app that can never be published" | C5f |

T1 and T4 are about how long a deploy waits and whether it completes. T2, T3 and T5 are about a stop. T6 is about load on the gateway.

Steer point 18 lists two more classes, "a file changed between check and reload" and "an apex missing for one read on the marker path". With the digest tie of change 1 this revision does not claim them. A confirmation still rests on a second reading of the files, the fresh check, tied to the loaded table by digest, as it does today; a file that changes between that check and a later reload, and a read of the files that misses an apex, are handled exactly as the deployed controller handles them, no better and no worse. What the socket adds for them is T5: at the stop the live table is looked at directly.

**Excluded.** The section "Excluded" near the end lists what the claim does not cover, each with its owner. In particular every sequence in which something changes *after* the snapshot of the veto's answer is excluded here and owned by `mjolnir-08hs.9`.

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
- `reload.started`, `reload.finished`: how many reload attempts this process has begun and ended. They are kept between 0 and 2^63 − 1, which is the range the controller reads (D7), with checked increments; within a process they never go down, reset or wrap. If a counter reached that bound, the gateway would close the socket for the rest of its life. `started` is raised before the attempt opens any configuration file. `finished` is raised when the attempt has either swapped its table in or been refused. `finished` is `started` or `started - 1`. "At rest" means they are equal: no reload is in flight.
- `applied.generation`: the number of the attempt whose configuration is being served. `0` is the load at startup; attempts are numbered from 1. A refused reload leaves it as it was. A reload that loads the same bytes still gives a new generation, because what the number means is "these files were read after that attempt began". Generations therefore grow but are not consecutive.
- `reload.rejected`: `null` when the most recent finished attempt was applied, which is exactly when `applied.generation` equals `finished`. Otherwise `{"attempt": n, "kind": "<word>"}` where `n` equals `finished`. `kind` is one word from a closed list of five, the same five the controller accepts (D7): `io`, `parse`, `invalid`, `marker` (the `applied-config` step failed before the swap), `internal`. The first three are the loader's error types (`src/config.rs:23–34`); a base file that has disappeared is `invalid`, because that is what the reload path turns it into today (`load_existing`, `config.rs:758–765`), and no new plumbing is added for it. A reload whose files change a listener address is *not* a refusal: today the gateway warns that the listener needs a restart and applies everything else (`main.rs:1880–1885`), and it keeps doing so, so that attempt is applied and the earlier controller sees the marker advance as it does now. An attempt is never reported as refused after its table was swapped in. The loader's own message is not in the answer. It can quote configuration text (`src/config.rs:23–34`, `783–787`), so it stays in the gateway's journal, where it is logged today.
- `applied.digest`: the same digest that `config check --json` prints and that `applied-config` holds. It is the value a confirmation compares with the digest of the fresh check (D6, step 7), and it lets an operator see whether the files on disk are the ones loaded.
- `applied.hosts`: every accepted `[[route]]` and `[[alias]]`, in the order and with the four fields that `config check --json` prints (`fqdn`, `kind`, `source`, `backend` as written). Two things are added by the gateway. `serving` is true on the one declaration that is first choice for its hostname, which is the route that `RouteTable::classify_host` returns, or the alias when no route has that name. Among several route declarations of one name, also identical ones, only the first is marked. An alias behind a route has `serving: false`; it stays the route's fallback when the backend cannot be dialled, as today. The endpoint is given as the gateway parsed it: `tcp` with the canonical address (an IPv4-mapped IPv6 address is given as dotted IPv4, and `scope` is present only when an IPv6 scope id is not zero) and the port, which is 0 to 65535 because the loader accepts port 0 (`src/config.rs:1364–1383`); or `unix` with the path. An alias has neither. Version 1 shows an alias's node id and not its optional port, which the gateway uses when it dials (`src/config.rs:196–203`, `1451–1464`). That is a limit of what an operator sees, and nothing in the controller compares aliases.
- `applied.apexes`: suffix and fallthrough of each `[[domain]]`. The fallthrough is one of the loader's four words, `iroh`, `none`, `parked` or `sites` (`src/config.rs:248–255`), unchanged. There is at least one apex, no suffix twice, and every declaration's hostname is under one of them, because the loader accepts nothing else.
- `host`: present only when the request named a host. `class` is the word `config classify` prints (`local`, `iroh`, `parked`, `reject`), computed with `classify_host` on the same table. `serving` identifies the declaration that serves it, or is `null` when the name is served by an apex fallthrough or rejected. `apex` is the matched suffix or `null`.

Across a process restart the instance changes, the counters start at zero and the generation is `0`.

What an answer does not say: that a backend is healthy, or that connections opened under an earlier table have ended. An open connection keeps the table it started with (`main.rs:1083`). The answer is about first choice for new connections.

*Rejected: reporting the digest and the counters only.* The confirmation of this revision could be served by them. The veto (D9) and the unchanged pass (D10) need the table, and so does an operator who asks what serves a name.
*Rejected: a single number that counts successful swaps.* The controller could not tell "not reloaded yet" from "reloaded and refused", and would wait ten seconds for a refusal the gateway already knows about.
*Rejected: the loader's message as the reason of a refusal.* The controller would have to clean and bound text that quotes configuration before logging it, and the present controller deliberately keeps such text out of its log (`test/mjolnir/gateway/cutover_test.exs:1864–1904`). A word from a closed list needs neither.

## D2. Transport, framing, version and operations

A unix stream socket. One request and one answer per connection. The request is one line of JSON ending in a newline, at most 512 bytes including the newline: `{"v":1,"op":"serving"}` or `{"v":1,"op":"serving","host":"app.example.com"}`. The answer is one line of JSON ending in a newline, after which the gateway closes the connection.

This change has one operation, `serving`. The request names its operation so that later changes can add operations to the same socket; the sibling change `add-one-certificate-store` adds `certificates`. Four rules bind every operation, in this change and after it.

1. An operation only reads. No operation may ever change routing, certificates, configuration, a counter, or a file.
2. An operation name the gateway does not know gets `{"v":1,"error":"bad_request"}`. A caller that sent a well-formed request reads that as "this gateway does not have the operation"; the word alone does not tell an unknown operation from a malformed request. It is not the missing socket of D11 and must never be treated as one.
3. Each operation states which instant its answer describes. For `serving` that is the prepared `applied` of D3. A certificate answer cannot come from those prepared bytes: the catalog changes when a certificate is stored, without a load (`publish_stored`, `main.rs:1842–1852`), and the generation must not move when that happens, because the generation means "the files were read after this attempt began". A certificate operation takes its own snapshot of the catalog and leaves `started`, `finished` and `generation` alone.
4. Every operation is served under the same peer rule (D4) and the same limits (D5), and a controller that asks any of them does so through the `Serving` module, in its bounded process and with the check of D16. The setting of D11 is about confirming a publication and the question before a stop; it does not switch other operations off.

A request that is not valid JSON, has an unknown `op`, or has a `host` that is not a string of at most 253 bytes also gets `bad_request`. A request with a `v` other than 1 gets `{"v":1,"error":"unsupported_version"}`. An answer whose whole line, with its `host` member and its newline, would be larger than 8 MiB is replaced by `{"v":1,"error":"too_large"}`. No declaration is ever left out to make an answer fit (D7).

Version 1 may gain fields and operations. A reader ignores keys it does not know. A field is never removed or given another meaning without a new `v`. The controller treats an answer with another `v` as no answer.

*Rejected: HTTP on the socket.* It would put a second HTTP server, with its parser, into the process that faces the internet, to carry one message.
*Rejected: a file with the table, written by the gateway.* That is the marker again: a file can be out of date, and writing it safely is the crash-consistency work this campaign is removing.
*Rejected: a TCP port on loopback, or an abstract socket.* Any local user could connect, and nothing in the file system would say who owns it.
*Rejected: asking for one host at a time only.* The cutover rule needs "no declaration points to the previous VM", which is a statement about the whole table, and several requests would not be one instant.

## D3. One instant per answer, and the same table the proxy uses

The publisher keeps a small status: the two counters, the last refusal, and a prepared copy of `applied` for the live table. It changes the status in two places only: where an attempt begins (raise `started`), and where it ends. At the end of a successful attempt the publisher, holding the status lock, stores the new route table and the new catalog, replaces the prepared `applied` and raises `finished`. A refused attempt records the refusal and raises `finished` under the same lock. The swap happens for identical bytes too. A failure before the swap is a refusal; a failure to write `applied-config` after the swap is still an applied attempt (`src/publish.rs:125–150`, `main.rs:1905–1916`). The lock is held for a few memory writes and never across file or network work. In this release the `applied-config` steps of `publish::publish` stay around that critical section as they are.

A request takes the same lock, copies the counters and takes a reference to the prepared `applied` and to the table, and releases it. Everything else, including classifying a named host and writing to the socket, happens after the lock is released. So an answer is one instant: its table is the table that every request arriving after it is routed with, until the next swap, and its counters are the counters of that instant. This document calls that instant the answer's **snapshot**. It is earlier than the moment the controller has read the answer.

The `applied` part is built once per load, where the table is built, from the same `LoadedConfig`. Today that is after the blocking read of the files and not inside it (`main.rs:1860–1887`); task G1 has the consequence. `serving` is computed by asking the built table, not by repeating its rule.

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

What the controller trusts, said plainly. Today the gateway user contributes one fact to the stop decision, the 64 characters in `applied-config`; the host list comes from a root-run check of root-owned files. With the socket that does not change in kind. The gateway process contributes a digest and its counters to a confirmation, and the host list that the conditions for a stop judge still comes from the root-run check (D6). The gateway's own list is used in two places: the veto, which can only keep a VM (D9), and the unchanged pass, where it stands beside a comparison of digests with a root-run check (D10). A gateway that is compromised could claim a digest it does not serve, as it can write a marker today. What that buys an attacker is bounded by the cutover rule: at most, a deploy stops the one VM it displaced, and only when every other condition holds. The same attacker already controls where every request goes. What the controller does with an answer is bounded in D7.

One exposure of the fallback remains and is not changed here: on the inference path the controller reads `applied-config`, a file in a directory the gateway's user owns, with an unrestricted `File.read` (`publisher.ex:241–252`, `386–391`). The limits of D7 do not cover that read. The gateway's user could put a very large file or a FIFO there and hold a publication. The same ownership means the inference path assumes that only the gateway process writes the marker; D16 states that assumption. Both go away with the inference path (D12).

*Rejected: a group that both services share.* It adds a group to maintain, and root needs none.
*Rejected: root-only.* The gateway's own tests could not connect.

## D5. The socket cannot stall or stop the gateway, and one copy manages the path

- The listener runs in its own task. It is not in the accept loop's `select!`.
- At most four connections are served at a time. A connection accepted beyond that is closed at once, before anything is buffered or a task is started for it. File descriptors and tasks are bounded whatever a local peer does.
- The request line must arrive within 1 second and fit in 512 bytes. The answer must be written within 2 seconds. Both are absolute limits from the accept. Otherwise the connection is dropped. The prepared `applied` bytes are shared, not copied per connection. They are built once per load, and the builder stops as soon as they would pass 8 MiB and stores the `too_large` answer instead, so preparing an answer is bounded too.
- If the socket cannot be created or the listener fails later, the gateway logs it once and keeps serving. What the controller then sees is in D11.
- A panic in a request handler ends that task only.
- There is no request that changes anything. The socket code holds no handle that can: it gets the status and a read handle on the table, and nothing that can store.
- A request handler copies what it needs under the status lock and releases the lock before it classifies a host or writes to the socket (D3). The lock is one that a panic does not poison, and a handler runs nothing that can panic while it holds it, so a handler that panics cannot make later requests or the publisher fail.
- The calls of the bring-up that touch the file system (`lstat`, `open`, `flock`, `connect`, `unlink`, `bind`) can block. They run on the runtime's blocking pool, not on its async workers.

Bringing the socket up is a task of its own that starts after the TCP and QUIC listeners are bound. Nothing in the gateway's start waits for it. In order:

1. The directory of the path must be a directory, not a symbolic link, owned by the gateway's user, and not writable by group or others. Otherwise no socket.
2. **The lock.** Open `serving.lock` in that directory with `open(2)` and the flags `O_CREAT | O_RDWR | O_NOFOLLOW | O_CLOEXEC`, mode `0600`, and take `flock(2)` on it with `LOCK_EX | LOCK_NB`. If the file cannot be opened, is not a regular file, or the lock is held: no socket. The lock is kept until the process ends, and the kernel releases it when the process dies, however it dies. The lock file is never removed by the gateway. Every later step, the cleanup at shutdown included, runs only in the copy that holds the lock.
3. `lstat` of the path. No entry: go to step 5. A socket owned by the gateway's user: go to step 4. Anything else, which includes a symbolic link (also one that points nowhere), a regular file, a directory, a FIFO and a socket of another owner: no socket, and the entry is not touched.
4. Connect to it with a limit of 250 ms. Only a refused connection shows that nobody listens. Then, and only then, the gateway removes that entry with `unlink`, which never follows a link. A connection that succeeds, a timeout and every other error mean the path is in use or unclear: no socket, and the entry is not touched.
5. Create the socket, close-on-exec, set mode `0600` on it, `bind`, `listen`. `bind` fails if any entry exists at the path, a symbolic link included, and never replaces or follows one. On Linux the gateway then reads the mode of the name it bound and, if it is not `0600`, removes its own socket. A failure here: no socket.
6. At shutdown the gateway, still holding the lock, removes the path if it is the socket it bound (same device and inode).

"No socket" always means: log once, serve routes as before.

What the lock gives, and where it ends. Among copies of the gateway, which all take the lock, exactly one examines, removes, binds and cleans the path at a time. The round-2 review's sequence, two copies that both see the same refused socket, one of which then unlinks the other's fresh socket, cannot happen: the second copy fails at step 2 and never looks at the path. A refusal seen while another copy is between `bind` and `listen` cannot happen either, because that copy holds the lock. The boundary is the directory: a process that can write there, which takes the gateway's user id or root, and that does not take the lock can still swap an entry between a check and an `unlink`. Nothing is promised against it. What is promised to everyone else is the two properties that can be enforced: the socket has mode `0600` from the moment its name exists, and the gateway reads the peer's user id from the kernel before it reads a request (D4). The directory is `0750`; members of the gateway's group can enter it, and nothing here relies on their not being able to.

Measured on Linux 6.12 in a Mjolnir VM (2026-12-29): a mode set with `fchmod` on the unbound socket became the mode of the name (`0600` under umask `022`); `bind` on a dangling symbolic link and on a regular file returned `EADDRINUSE` and created nothing; `connect` to a dangling link returned `ENOENT` while `lstat` showed the link; `connect` to a regular file returned `ECONNREFUSED`, the same error as a stale socket, which is why step 3 checks the type before step 4 trusts a refusal; `connect` to a socket whose backlog was full did not succeed and did not get `ECONNREFUSED` (with a timeout set on the client it returned `EAGAIN`), so it is neither a live answer nor a proof that nobody listens. `flock` itself was not measured; it is ordinary on the tmpfs that holds `/run`.

*Rejected: removing whatever is at the path and binding.* A second copy started with the same override would take the path from a live gateway, and a link placed there would be followed.
*Rejected: binding under a temporary name and renaming it over the path.* A rename replaces whatever is there.
*Rejected: comparing the entry's identity again just before `unlink`, without a lock.* It narrows the gap between two copies and does not close it. The first revision of this section promised never to remove another copy's socket and could not keep that promise.
*Rejected: taking the lock only around the bring-up.* A copy that started later could then clean the path of a copy that still runs.

## D6. Confirmation: the deployed loop, with the gateway's answer in place of the marker

One publication runs at a time in the reconciler's worker, with one absolute deadline of 10 seconds, as today. Steps marked *(as today)* are the deployed code, unchanged. "Ask" always means `Serving.ask` with every check of D7 and D16; anything that fails them is "no answer".

1. Read the registry and the running VMs. Run `config check` on the files on disk; call its body C0. It is used for building R and for nothing else (D10). Build the routes R that would be written, and the list W of names that should be reachable. *(as today, `publisher.ex:47–55`)*
2. **Ask** (answer A0). When A0 shows the gateway at rest, applied and serving exactly R, read the generated file and then run a fresh `config check`, both after A0. The publication is **unchanged**, and goes to step 8 with the body of that fresh check, only when the seven conditions of D10 hold. Nothing is written and nothing is reloaded.
3. Write the candidate and check it with `config check --replace` until it holds no contested name. *(as today, `publisher.ex:56–58`, `135–163`)*
4. Rename the candidate over the generated file. *(as today, `publisher.ex:60`)*
5. **Ask** (answer A1) and note its `instance` and `reload.started`. What happens here decides the rest of this publication, and a publication never changes path later:
   - A1 is an answer: the **socket path**.
   - The setting is `off`, or it is `auto` and no entry exists at the socket path (D11): the **inference path**.
   - Anything else: run step 6 and end **unconfirmed**.
6. `systemctl reload mjolnir-gateway`, under the deadline. *(as today, `publisher.ex:61`)*
7. The loop of `await/6` (`publisher.ex:241–274`), every 100 ms until the deadline. On the inference path it is the deployed loop, unchanged. On the socket path one thing in it differs: where the deployed loop reads `applied-config` (`publisher.ex:243–246`), this one asks the gateway, and the answer is judged by the first of these that applies.
   - *Another instance than the noted one.* Note this instance and its `started` in place of the earlier ones, run `systemctl reload` once more, and go round again. The deadline does not move.
   - *A reload is in flight.* Nothing is decided. Go round again.
   - *At rest, and `rejected` names an attempt above the noted `started`.* A load that began after the note was **refused**, and it is the gateway's most recent word. End unconfirmed now, and log the attempt and its kind with a pointer to the gateway's journal.
   - *At rest, `rejected` is null, and `applied.generation` is above the noted `started`.* The gateway **has applied** files that it read after the rename. Its `applied.digest` now takes the place the marker's content has in the deployed loop, and the rest of the loop body is the deployed code (`publisher.ex:250–253`): read the generated file and require that it carries this publication's id or a later one; run the fresh `config check`; require that its digest equals `applied.digest`. All three hold: continue to step 8 with the fresh check's body. Otherwise go round again. As the deployed loop runs the check again only when the marker has changed, this one runs it again only when the generation or the digest of the answer has changed.
   - *Otherwise.* Go round again.
   The deadline passes: end unconfirmed. A round that gets no answer is not an outcome. The gateway may be restarting.
8. Work out the names left out, from the registry, R and the body. Then read the clock. Past the deadline: end unconfirmed. Otherwise end **confirmed**. *(as today, `publisher.ex:62–78`, `167–183`)* The result carries what it carries today, the body and the names left out, and beside them one small term that says how it was confirmed: the word `socket`, `unchanged` or `inference`, and for the first two the instance, generation and digest of the answer that was used.
9. The reconciler retries in 30 seconds unless the result is confirmed with no name left out. *(as today)*

The deploy, after its registry write, runs the deployed code (`runtime.ex:498–616`, rows 1 to 11 of "What this change promises") with one addition: the veto of D9, inside the decision that is made under the lock.

What the socket path still does that the deployed controller does. It runs the fresh `config check` after the reload, it reads the generated file for its id, and it reads backend text with the controller's own parser, because the conditions for a stop judge a check body (steer, point 17). The earlier revisions said that on the socket path the controller starts no process after the rename and reads no backend text. That is no longer so, and it is deliberate: every deployed condition keeps its input. Moving those conditions onto the gateway's typed answer is a later change (see D12).

What the socket path no longer does: it does not read `applied-config`.

Why step 5 is after the rename and not before: an attempt that began between an earlier reading of the counter and the rename has read the old file, and its number would be above that reading.

Why the gateway is judged only at rest. At rest its most recent attempt either was applied, and then `generation` equals `finished` and `rejected` is null, or was refused, and then `rejected.attempt` equals `finished`. These two cannot both be true, so one round can never ask for two decisions. Round 1 of the review found exactly that in the first revision: with the note at 5, attempt 6 applied and an operator's attempt 7 refused, "generation above 5" and "a refusal above 5" both held. Now that answer is a refusal: the files as the gateway last read them cannot be loaded. If attempt 7 is still running, the controller waits for it.

Why another instance starts the count again instead of counting as applied. A new process does read the files when it starts, and under systemd it starts after the old one has ended. But that is an argument about the order in which two processes started. Noting the new instance's counter and requiring a later load from that same instance needs no such argument. It costs one more signal in the rare publication that meets a gateway restart.

The order inside a round is the deployed one: the gateway's word first, the fresh check second. The check can therefore describe files that changed after the answer. Then the digests differ and the round decides nothing, as today when the marker and the check differ.

The result names its path explicitly. The functions that pass a publication's result on (`route_reconciler.ex:224–229`, `247–258`, `272–299`; `runtime.ex:756–779`) pass the added term unchanged, and every pattern there that matches a result is extended for it. A result without the term is treated as `inference`, which means no veto: that is the deployed behaviour and nothing weaker. The setting, a timeout, a refusal, a malformed reply and a socket that disappears after step 5 never move a publication to the other path.

What holds on each path when a publication is confirmed:

| | Socket path | Unchanged (step 2) | Inference path |
|---|---|---|---|
| The file on disk passed `config check` | Step 3 | Step 3 of the publication that wrote it | Step 3 |
| The body describes what the gateway loaded | Digest of the fresh check equals the digest in the gateway's answer | Digest of a check run after the answer equals the digest in that answer (D10, condition 7) | Digest of the fresh check equals the marker |
| The table was loaded after the file was in place | At rest, most recent attempt applied, generation above the count noted after the rename, same instance; and the file carries the id | Not claimed: this pass put no file in place and caused no load. What holds is content at an idle snapshot: at rest, most recent attempt applied, the gateway's declarations from the generated file equal what would be written, and so does the file, read afterwards | The file carries the id |
| Who says what the gateway applied | A process of the gateway unit's control group, which under the unit invariant is the gateway (D16) | The same | Whoever wrote `applied-config` (D16) |
| What the conditions for a stop judge | The fresh check's body, by the deployed code | The body of the check of condition 7, by the deployed code | The fresh check's body, by the deployed code |
| One more look before the stop | The veto (D9) | The veto | None, as today |
| A reload that never happens | Unconfirmed at the deadline | Not reached | Unconfirmed at the deadline |
| A reload the gateway refuses | Unconfirmed at once, with its kind | Step 2 does not apply; the normal path runs | Unconfirmed at the deadline |

## D7. An answer is used whole or not at all, and never leaves the process that checked it

`Mjolnir.Gateway.Serving.ask/2` is the only place that talks to the socket. The caller passes the questions it wants answered. The reply is read, checked and questioned inside one short-lived process, and what comes back is small: `:absent` (D11), or `:unavailable` with a word for the log that says which check or which limit failed, or the **head** of the answer with the answers to the questions. The head is the instance, the two counters, the generation, the refusal if any, and the digest: about two hundred bytes. The host list never leaves that process. The log never quotes bytes of a reply.

The questions, which are the only things anything is decided on:

- **served alone** (a name, an address, a port): the declaration marked as serving for that name is a route, and every route declaration of that name, marked or not, has `tcp` with that address, that port and no `scope`. An alias of the same name may exist; it is the fallback, as today.
- **points to** (an address): some declaration is a route with `tcp` whose `ip` is that address, on any port, or a route with `tcp` that has a `scope`, which the controller does not compare. A unix route and an alias never do.
- **generated equals** (a source name, a list of routes): the declarations whose `source` is that name are exactly those routes, compared as name, address and port.

These compare the `tcp` values the gateway gave. The controller does not parse the `backend` text of an answer. The veto (D9) asks the first two; the unchanged pass (D10) asks the first and the third. The conditions of a stop that come from the deployed code do not use them: they judge a check body with the controller's own parser, as today.

How it bounds what a reply can cost:

- One deadline on the monotonic clock covers everything from the first look at the path to the last question: 1 second, or what is left of the publication if that is less. Connecting has 250 ms of it. The caller waits for the process with a monitor and a timer, and ends it at the deadline.
- The process has a capped heap (`max_heap_size` with kill, shared binaries included, 64 MiB). A reply that decodes into more than that ends the process, not the controller.
- Bytes are read with a bounded receive buffer until the first newline and never beyond 8 MiB. After the newline the gateway closes; the reader waits for that end of stream inside the deadline. No newline by 8 MiB, no newline or no end of stream by the deadline, or any byte after the newline, also one that arrives late: `:unavailable`. Nothing is decoded before a complete line is in hand.
- JSON is decoded with string keys and with objects kept as ordered lists of pairs (`objects: :ordered_objects`), so that a key written twice is seen twice. An object, at any depth that is checked, that holds one of its keys more than once makes the reply `:unavailable`. A decoder that builds maps would keep the last `hosts` array and hide the first. No atom is ever made from a reply.
- Nothing whose size depends on the reply is sent to another process. Several deploys that wait for one publication each receive what they receive today, the check body, and the answer costs them nothing.

It is `:unavailable` unless all of this is true.

- The line is a JSON object; `v` is the integer 1; there is no `error` member.
- `instance` is a string of 32 lowercase hex characters.
- `reload.started` and `reload.finished` are integers from 0 to 2^63 − 1, and `finished` is `started` or one less. The gateway keeps its counters inside the same range (D1).
- `applied.generation` is an integer from 0 to `finished`.
- `reload.rejected` is `null` when `generation` equals `finished`. Otherwise it is an object whose `attempt` is an integer equal to `finished` and whose `kind` is one of the five words of D1.
- `applied.digest` is a string of 64 lowercase hex characters.
- `applied.apexes` is a list of at least one object, each with a `suffix` that is a hostname of at most 253 bytes and a `fallthrough` of `iroh`, `none`, `parked` or `sites`. No suffix appears twice.
- `applied.hosts` is a list of objects. Each has `fqdn`, a hostname of at most 507 bytes in lowercase letters, digits, hyphens and dots (the loader bounds a subdomain and an apex at 253 bytes each and joins them with a dot, `src/config.rs:443–467`, `839–845`); `kind`, which is `route` or `alias`; `source`, a string that is not empty; `backend`, a string that is not empty; and `serving`, a boolean.
- Every `fqdn` equals one of the suffixes or ends with a dot and one of them.
- Every route has exactly one of `tcp` and `unix`. `tcp` is an object with `ip`, an address the controller can parse; `port`, an integer from 0 to 65535; and optionally `scope`, an integer from 1 to 2^32 − 1. `unix` is a string that starts with `/`. An alias has neither `tcp` nor `unix`.
- A hostname that has a unix route has no other declaration. The loader refuses a second unix route, a TCP route and an alias of such a name (`src/config.rs:1303–1305`, `1329–1333`, `1411–1415`).
- For every hostname that appears, exactly one declaration is marked as serving, and it is the first one that can be: the first route declaration of that hostname in the order of the list, or, when the hostname has no route, its first alias.

An `ip` that the controller cannot parse makes the whole answer unusable. It is never read as "an address that is not the previous VM's".

One more check spans two answers. Within one process of the gateway a generation names one load, so two answers with the same instance and the same generation have the same digest. The publisher's loop and the veto compare each answer with the one they hold from before, and an answer that contradicts it is `:unavailable`.

**Which limits define compatibility.** Round 3 of the review showed that revision 3 promised to accept every configuration the loader accepts and then capped `backend` at 1,024 bytes, although a port written with a thousand leading zeroes is valid (`src/config.rs:1364–1383`; the loader keeps the spelling, `1850–1858`). The rule is now this.

- *Shape.* The checks above are properties of every configuration the loader accepts. The only length limits among them are limits the loader itself enforces (253 bytes for a suffix, 507 for a joined name) and the two fixed-length fields. There is no limit on the length of `backend`, `source` or `unix`: the loader bounds them only by the size of a configuration file (4 MiB, `src/files.rs:10`), and the controller keeps none of them.
- *Budgets.* Three, and they are budgets, not properties of a valid configuration: the frame of 8 MiB, which counts the whole encoded line with its `host` member and its newline; the heap of 64 MiB; and the deadline of one second.
- *What is promised.* Every answer that an honest gateway gives for a configuration its loader accepts is accepted **when it fits the three budgets**. A route to port 0, an apex with `sites`, a name of 507 bytes and a backend spelled in a thousand bytes all fit.
- *What happens outside the budgets.* The gateway never drops a declaration to fit: its builder either emits every declaration or, as soon as the line would pass 8 MiB, stores the answer `too_large` (D2, D5). The controller never uses part of an answer: over the frame, over the heap or over the deadline the result is `:unavailable`, with the word `too_large`, `frame`, `heap` or `deadline` in the log. `:unavailable` is the safe result. Under `auto` and `required` a publication that needs the socket is then unconfirmed and every previous VM is kept; the unchanged pass does not apply; the veto keeps. It is never turned into `:absent`, so the controller does not fall back by itself. The operator's remedy is the setting `off`, which is the deployed behaviour, and the publication's log line names the limit so that the remedy can be found.
- *How far away that is.* An entry of the host list is about two hundred bytes. The production configuration of 2026-12-29 has 22 names. Task C1 measures an answer with 2,100 routes and the largest answer that fits the frame, and sets the heap figure from the second.
  **Correction, 2026-12-29 (after the rollout).** A growing table meets the heap before the frame. The cap stays at 64 MiB. The builder of C1 measured that answers with entries of ordinary length are refused as `heap` from about 15,000 routes (2.3 MiB), long before 8 MiB; that 2,100 routes take about 20 ms and 10,000 about 130 ms; and that four decoders at once, each on an answer near the frame limit, peak 45 to 53 MiB over the base. That last figure is for 2,100 routes padded to 8 MiB. Four answers near the heap cap cost more: the test in `serving_client_test.exs` records 230 to 249 MiB. A second measurement for this correction (macOS, OTP 29, the same client) accepted 18,000 routes (2.6 MiB) and refused 19,000, so the threshold is approximate and depends on the runtime and the length of the names. It was not measured on the production host. In the rehearsal guest (OTP 27, two slow cores) an answer near 8 MiB once passed the deadline of one second instead.

*Rejected: tolerating a missing field with a default.* Review 10 of the controller rounds found the version 1 reader of `config check` accepting a body without `names` or a host without `source`.
*Rejected: "at most one serving declaration per name", and "exactly one, a route when there is a route".* The first accepts a name with no winner. The second accepts a mark on the second of two identical routes, which the gateway never produces.
*Rejected: a cap on the length of `backend`, with or without a shortened form on the wire.* A cap refuses valid configurations, which is revision 3's mistake. A shortened form with a flag would bound the answer by the number of declarations, but it is a second representation of a field whose only reader is a person at a terminal, and the frame already bounds the whole line.
*Rejected: dropping the largest declarations when the line is too long.* An answer that lacks a declaration can lack the one that routes to the previous VM.
*Rejected: handing the checked answer to the caller.* Revisions 2 and 3 did, and then had to bound, share and measure a term of several megabytes in the reconciler and in every waiting deploy. Asking the questions where the answer is makes that term unreachable from outside.
*Rejected: accepting any lowercase word as the kind of a refusal.* The gateway writes one of five. A reader that accepts more is checking less than it could.

## D8. One module on each side

Gateway: a library module `mjolnir_gateway::serving` holds the status type, the builder of `applied` from a `LoadedConfig` and a `RouteTable`, the request parser with its table of operations, the peer rule, the bring-up of D5 and the listener. `main.rs` constructs it, hands the publisher the writing half and the listener the reading half. `CheckedHost` (`src/config.rs:416–423`) gains the parsed endpoint, filled at its three push sites (`config.rs:1307`, `1378`, `1451`). `config check --json` output does not change. A subcommand `mjolnir-gateway serving [HOST] [--socket PATH]` sends one request and prints the answer on standard output with exit 0, and on standard error the process id that answered, taken from the peer's credentials. On any failure it prints the reason on standard error and exits 1. It shows what the socket says. It does not make the check of D16; an operator compares the process id with `systemctl show -p MainPID mjolnir-gateway`.

Controller: `Mjolnir.Gateway.Serving` (`ask/2`, the checks of D7 and D16, the three questions of D7). `Publisher` gains steps 2 and 5 and the one substitution in step 7 (D6). `Deploy.Runtime` gains the veto, one call inside the decision under the lock (D9). `RouteReconciler` and `Runtime.publish_route` pass on the term that says how a publication was confirmed. `Deploy.Registry`, `API.Domains`, `VM` and `VmLock` are not touched. Tests inject the gateway with a `:serving` function beside the existing `:check`, `:reload` and `:read_applied` seams, and the list of the service's process ids with `:unit_pids`.

*Rejected: putting the listener in `main.rs` with the publisher.* Node `mjolnir-08hs.5` moves that glue into the library. New code should not have to be moved again.

## D9. One more look before the stop, which can only keep the VM

A confirmation is a statement about one instant. The deploy uses it later: after the reply has reached its process, after it has taken the lock on the previous VM, and after that VM has reported its state, a call that may take up to ten seconds (`vm.ex:510–512`). In that time the gateway can have loaded something else.

**The veto.** The deployed decision under the lock is `runtime.ex:602–608`: the previous VM's address is known, the check body serves the domain at the new VM only and routes nothing to the previous one, and the registry count holds. Between the second and the third of these, the deploy asks the gateway once (`Serving.ask`, D7 and D16), with two questions: is the domain served alone at the new VM's address and port, and does any declaration point to the previous VM's address. The stop goes ahead only when all of this is true of the answer:

- it is an answer, which means it passed every check of D7 and D16;
- the gateway is at rest and its most recent reload was applied;
- it comes from the instance that confirmed the publication, with a generation not lower, and with the same digest when the generation is the same;
- the domain is served alone at the new VM's address and port;
- no declaration points to the previous VM's address.

Anything else keeps the VM: no entry at the path, no answer inside the second, an answer that fails a check, a reload in flight, a refused reload, another instance, either question answered the wrong way.

The veto is asked only when the publication was confirmed as `socket` or `unchanged`. On the inference path and under `off` it is not asked, and the decision is the deployed one.

**What "keeps" yields.** The decision function returns false, `stop_if` returns `{:error, :not_confirmed}` without sending anything (`vm.ex:518–523`), and the deploy returns the existing pending result: `{:pending, id, line}` from `keep_previous` (`runtime.ex:610–613`, `706–720`), with the existing line that the route is not confirmed and that the previous VM, named, may still be running (`runtime.ex:722–733`), and `route: "pending"` in the deploy's output (`runtime.ex:781–783`). The controller log names the reason of the veto as one word. Nothing stops that VM later (bead `mjolnir-migo`).

**Why there, and in that order.** The registry count is the deployed code's last read, because reading the state can block and an app may be given the VM in the meantime (`runtime.ex:600–601`). Putting the veto before it keeps it the last read. The comparison of the registered process immediately before the stop (`vm.ex:518`) stays after both. The veto adds at most one second inside the lock on the previous VM, which an adoption of that VM waits for.

**It is a veto and not an exclusion.** The answer can be superseded the moment after its snapshot (D3), which is before the controller has even read it: a reload that begins then, from a file already on disk or written afterwards, by the controller's own next publication, by a certificate install or by an operator, can route a name to the previous VM before the stop takes effect. That is an excluded sequence, owned by `mjolnir-08hs.9`. The veto shortens the time between the last look at the gateway and the stop from the seconds of a state read to the time of one registry read. It closes what has already happened by then (T5), and nothing that happens after.

**What it cannot do.** It cannot cause a stop that the deployed conditions refuse: it is evaluated only after rows 1 to 9 held, with a logical *and*, and rows 10 and 11 follow it. A gateway that lies in this answer can therefore gain nothing it could not gain by lying in the marker today. Its typed view and the check body's text can disagree, in one direction only: a route to another address on port 0, or to an address with an IPv6 scope, makes the deployed condition of row 9 keep every stop on the host, because the controller's parser cannot read such a backend (`gateway/config.ex:315–338`, `runtime.ex:694–699`). That is the behaviour at `87eec25f` and it is kept, with a test (C4a). The veto does not relax it and the typed answer is not used to overrule it.

*Rejected: the veto after the count read.* The count would no longer be read last.
*Rejected: asking again for up to a second while a reload is in flight.* It would turn some keeps into stops. Steer point 17 decides one question, and a kept VM is the safe outcome; how often it happens is watched after rollout (rollout, step 3).
*Rejected: accepting another instance on the content of its table.* A new process has read the files at its start, so its table would probably do. "Probably" is an argument about the order in which two processes started, and a restart in the seconds between a confirmation and a stop is rare enough to keep.
*Rejected: judging rows 5 and 9 on the gateway's typed answer.* That is revisions 2 and 3. It changes the input of deployed conditions and with it which stops are refused; round 3 item 1 found two such differences.

## D10. Nothing is written when the gateway already serves the routes

Step 2 is the part of `mjolnir-n3w1` that falls out of the query. Today a registry domain that can never be published (a stopped VM, a reserved name, an undeclared apex) makes the reconciler retry every 30 seconds, and every pass writes a file with a new id and reloads the gateway. With step 2 such a pass costs two runs of `config check` and one request, and it writes and reloads nothing.

The generated file has one writer, the reconciler's worker, and step 2 runs in it. A publication is unchanged only when all seven of these hold.

1. A0 is an answer (D7, D16).
2. The gateway is at rest in A0.
3. Its most recent reload was applied: `rejected` is null.
4. The generated file on disk holds exactly R. The comparison ignores the publication id line: the file's own id is used to render R for the comparison.
5. The declarations in A0 whose source is the generated file are exactly R, compared as parsed endpoints.
6. Every route in R is served alone at its endpoint in A0.
7. A fresh `config check` of the files on disk, run **after** A0 under the publication's deadline, succeeds, and its digest equals the digest in A0. The body of that check is the body of the unchanged result.

**The order.** Conditions 1, 2, 3, 5 and 6 are properties of A0's snapshot. Conditions 4 and 7 read the disk, and both reads happen after that snapshot was taken: first the generated file (4), then the check (7). This is the order of the deployed loop, which takes the gateway's word first, then reads the generated file, then runs the check whose body it hands on (`publisher.ex:243–253`). The check of condition 7 runs only when the six others hold, so a pass that is going to write does not pay for it. It runs on every pass that would otherwise be unchanged, whether or not a deploy is waiting (steer, point 23): there is one unchanged result, not one for the background and one that may authorise a stop.

Why the order matters. Revision 4 compared A0's digest with the digest of C0, the check of step 1, which is taken *before* A0, and handed C0 on. Round 4 of the review gave the sequence that breaks it, with an honest gateway and nothing happening after the veto. B has displaced A and an earlier pass has already published H to B. A hand-written drop-in also routes J to A. The drop-in is removed, and a reload that has read the clean files is held before its swap. The deploy's pass reads the clean files (C0). The drop-in is put back on disk without a signal. The held reload swaps the clean table in, and then the pass asks (A0). A0 is at rest and applied, its digest equals C0's, its generated declarations equal R, H is served alone at B. The deployed conditions see the clean C0, the veto sees the clean table, and A is stopped, although the files on disk route J to A and the deployed controller, which always reloads, would have loaded them and kept A. The clean disk came before the clean table; at no moment were both clean. A check taken after A0 sees J to A, its digest differs from A0's, the pass takes the normal path, the reload loads the drop-in, and row 9 keeps A.

**What C0 is still for.** It stays, for the one thing every pass uses it for today: R is built from it, the apexes and the names that other files reserve (`publisher.ex:52–55`), and R has to exist before the gateway can be asked about it. It carries no evidence for an unchanged result. Its digest is compared with nothing and its body is handed to nobody.

Why each condition is needed. *4*: otherwise the next reload, whoever causes it, would load something else. *5*: otherwise a reload was missed or the gateway skipped a declaration. *2*: otherwise a load that read an older file may still swap in. *3*: otherwise the files as the gateway last read them cannot be loaded, and a confirmation would rest on a gateway that is refusing its configuration; the normal path runs and reports that. *6*: round 1 of the review showed what follows without it. A hand-written drop-in adds H to X ahead of the generated file, the gateway loads both and serves X, the drop-in is then deleted from disk without a signal; the file equals R, the gateway's declarations from the generated file equal R, and every pass would skip while the gateway serves X. *7*: an unchanged publication hands a check body to a waiting deploy, and the deployed conditions judge that body. They may do so only when it describes what the gateway loaded and was read after the gateway's word was taken, which for a normal publication is the fresh check of D6, step 7. Condition 7 is that same check, in that same position.

Conditions 5 and 6 are implied by 7 when the `config check` binary on disk and the running gateway read the same bytes in the same way. They are kept because that is not always so: after a gateway binary has been installed and before the process is restarted, the check and the process are two versions of the loader. 5 and 6 ask the running process.

Revision 3 rejected a comparison of digests here, because it makes the pass depend on two processes agreeing on bytes and because an operator's saved and unapplied edit defeats it. Both remain true. The first is now accepted for every confirmation (steer, point 17). The second costs one normal publication, which reloads the gateway as every publication does today; after it the digests agree and the passes skip again.

What an unchanged result says, and what it does not. It says that at one idle snapshot the gateway served exactly what the controller would write, and that the files read after that snapshot are the bytes the gateway loaded. It does not say that this pass renamed a file or caused a load: it did neither.

A name that is deliberately not in R still lets the pass skip. An app whose apex is not declared, or whose name a drop-in reserves for good, is left out of R by step 1; nothing in the seven conditions is about it, and step 8 reports it as left out, as today, judged on the body of condition 7. That is the optimisation `mjolnir-n3w1` asked for.

An unchanged result is a confirmation and nothing more. A waiting deploy then evaluates every deployed condition on the body of condition 7 and asks the veto, like after any other confirmation. So step 2 is also how a confirmation that was missed is recovered 30 seconds later without another reload.

The retry interval, and when an app counts as left out, do not change. Step 2 is not attempted under `off`. Under `auto` and `required` it is attempted before the path of a write is chosen in step 5, so a pass can get an answer in step 2, find that it has to write, and then find no entry in step 5 and confirm by inference. The zero writes are promised only when the seven conditions hold; a gateway without the socket, a table that is out of date and a refused reload are published to as today.

*Rejected: the digest alone, without conditions 5 and 6.* See above: two versions of the loader.
*Rejected: comparing with the check of step 1.* That is revision 4, and the sequence above.
*Rejected: an unchanged result for the background, and a stricter one when a deploy waits.* Two results with one name. The reconciler does not know in step 2 who will wait for the result it is producing, and a deploy can attach to a pass that is already running (`route_reconciler.ex:192–214`, `232–235`).
*Rejected: asking the gateway once more after the check of condition 7.* The deployed loop does not read the marker again after its check either. What is live at the stop is the veto's question (D9).
*Rejected: comparing every declaration of the answer with every declaration of a check.* It needs the host list outside the bounded process (D7), and the digest already says the bytes are the same.

## D11. The fallback, exactly

The setting `:gateway_serving_query` (`MJOLNIR_GATEWAY_SERVING_QUERY`) has three values.

- `auto`, the default in this release. The socket path when the gateway answers in step 5. The inference path when, in step 5, no entry exists at the socket path. Unconfirmed in every other case.
- `off`. Always the inference path. To confirm a publication the socket is never asked, also not in step 2, and no question is asked before a stop (D9). The setting governs that and nothing else: another read-only operation of the socket, such as the `certificates` operation of `add-one-certificate-store`, is still asked under `off` (steer, point 8).
- `required`. Never the inference path. A missing socket is unconfirmed. This is how the controller behaves after the removal change, and it can be tried in production before that change is written.

"No entry exists" is decided by `lstat` of the path, never by the error of a connection, and never by following a link. `:absent` is the one result `ENOENT` from `lstat`. Everything else is `:unavailable`: an entry that is not a socket, which includes a symbolic link of either kind, whose connection would report `ENOENT` although the entry exists; a directory of the path that is itself a link or not a directory; a permission error; a socket that refuses or times out; a peer outside the gateway unit's control group (D16); a reply that fails a check of D7 or passes one of its budgets.

The inference path is the present code, not a copy: `Publisher.confirm/3` and `await/6`, the publication id, and a stop decided by the deployed conditions with no question to the gateway before it. It is taken for a whole publication or not at all, and the veto follows the publication: it is asked only for a publication that the gateway confirmed.

The fallback is not taken when an entry exists and does not answer, answers badly, or stops answering during the wait. In those cases a gateway that has the socket is unwell, or the path is not what it should be, and guessing from files is what led to the findings. The cost is one unconfirmed publication and a retry.

A missing entry is the one case that these share: an older gateway; a newer gateway under the older unit; a gateway that is stopped or restarting, whose runtime directory systemd has removed; and a newer gateway whose bring-up of D5 ended before the name existed. In each of them the inference is as correct as it is today, because this release's gateway still writes `applied-config`. A socket left behind without a listener, which a gateway killed under the wrong order of a rollback can leave, is an entry, and so is unconfirmed and not inference; the rollback in the rollout section is written to leave none, and the rehearsal forces one to prove the refusal and the cure.

Each use of the inference path under `auto` is logged as a warning that names the path. Each publication logs how it was confirmed (`socket`, `unchanged`, `inference`) or why it was not.

How it is tested: the existing cutover tests keep running against the inference path with their own expectations, selected by the `:serving` seam returning `:absent`; a common table of outcomes runs on both paths (task C4); a test with the real binary starts the gateway without `RUNTIME_DIRECTORY`, which is how an older gateway looks from outside, and confirms a publication by the marker; and before the controller is deployed, the rehearsal in the rollout runs the real transition between the two units.

*Rejected: falling back on any failure.* A short hiccup of the socket would silently move a deploy to the weaker evidence.
*Rejected: deciding from the version of the binary on disk.* The file on disk is not the process that is running.
*Rejected: no setting, detection only.* The rollback of the controller's new behaviour would then be a redeploy instead of one line and a four-second restart.

## D12. What stays for now, and what later changes can remove

In this release the gateway keeps writing `applied-config` exactly as it does, so the controller of the previous release works against the new gateway. The controller keeps writing the publication id and keeps checking it, on both paths. Nothing is deleted in this change (steer, point 1).

Node `mjolnir-08hs.7`, `remove-gateway-route-inference`, deletes the fallback. It may start when all of these are true: the gateway and the controller of this change are both live in production; at least one controller release after that has shipped and run; in that time every publication on the host was confirmed as `socket` or `unchanged`, except while the gateway was restarting; and `required` has run in production for a day without an unconfirmed deploy that `auto` would have confirmed. That change makes the controller behave as `required` and deletes the setting and the marker branch first. In a second step, once no controller release that reads the marker is a rollback target, the gateway stops writing it.

What that change can delete, which is less than revisions 1 to 3 said:

- `native/mjolnir_gateway/src/publish.rs`, all 262 lines, and in `main.rs` the fields `digest` and `marker_written` of `PublishState` (`1783–1786`), `MARKER_RETRY` and `install_marker` (`1789–1790`, `1823–1838`), the marker arm of the publisher (`1800`, `1816–1818`), the marker handling of `reload_from_disk` (`1891–1916`, which becomes the swap of D3), and the startup block that clears or refuses an old marker (`2241–2244`, `2256–2271`). With them go the seven `t05_` tests (`tests/live_gateway/main.rs:583–920`) and the marker helpers of the test harness. The `marker` kind of a refusal goes with them.
- In `lib/mjolnir/gateway/publisher.ex`: `read_applied/1` (`386–391`) and the marker branch of the loop. In `lib/mjolnir/gateway/config.ex`: `state_dir/1` and `applied_config_path/1` (`46–55`). The `:read_applied` seams in the tests.
- The publication id, if that change decides so: `publication_id/0` (`publisher.ex:393–396`), the id threaded through `publish/3`, `settle/4`, `rewrite/3` and the candidate helpers, the publication line of `render_toml/2` (`routes.ex:186–191`) and `publication_current?/2` (`routes.ex:217–224`). On the socket path the reload counter already says that the load began after the rename (T3), so the id check is a second proof of the same thing. It is kept here because row 12 is otherwise unchanged; removing it is a decision about row 12 and belongs in that change's contract.

What does not go away with the fallback, and this is new in revision 4: the loop of `await/6` and the fresh `config check` after the reload (`publisher.ex:241–274`), and with them the controller's reading of backend text for the conditions of a stop. They stay as long as those conditions judge a check body. Replacing that input with the gateway's typed answer is the step that revisions 2 and 3 took inside this change and that three reviews sent back. Its owner is node `mjolnir-08hs.4`, which retires the parser (steer, point 21).

`settle/4` (`publisher.ex:135–154`) stays in any case. It is the check before the rename. The running gateway cannot judge a file it has not loaded, and making it do so would mean sending it input.

## D13. The classes of review finding, and what this revision does about each

The ten controller rounds of `add-gateway-apex-certs` (`reviews/2026-12-28-code-controller*.md`, `reviews/2026-12-29-code-controller-*.md`) are the problem this campaign started from. Revisions 1 to 3 said that several classes become impossible on the socket path, because the controller would judge the gateway's own typed table. With the conditions of a stop back on the check body (steer, point 17) that is no longer claimed. This table is about confirmation only, and it says for each class what is true now.

| Class | Findings | Now |
|---|---|---|
| A marker or a file that says more than is true | The findings of design reviews 4 and 5, round 1 finding 6, the `systemctl` note of round 4 | Closed on the socket path (T1, T2, T3). The gateway's side of the comparison is read from the process: a generation is a number in the memory of one process, it cannot survive a restart and within a process it only grows. |
| A shadowed route, or one address spelled two ways | Round 1 finding 2, round 2 finding 2, the IPv6 scope note of round 6 | As today. The body is a check body and `Config.parse_backend/1` reads it. The veto and D10 compare the gateway's parsed values, but they only add conditions. |
| A file that changes between the check and the reload | Round 6 finding 1, round 7 findings 2 and 3, round 8 finding 3 | As today at confirmation: the fresh check is a second reading, tied by digest. At the stop, the veto looks at the live table (T5). |
| An apex missing for one read | Round 8 finding 1, round 7 finding 2 | As today. Step 1 and the fresh check read the files. |
| Deadline accounting | Round 1 finding 13, round 2 finding 7, round 7 finding 4, the clock and reply-delivery notes of round 8 | As today for the publication: the clock is read last. The distance from the confirmation to the stop is no longer covered by accounting alone: the veto asks at the stop (D9). The cost of a round after the reload is as today, a process and a scan. |
| A process left behind by a timed-out check | Round 3 finding 3, round 4 finding 3 | As today for the checks. Asking the gateway starts no process, and checking who answered is a read of a kernel file (D16). |
| A partial answer accepted | Round 1 finding 2 (`hosts: [null]`), round 10 note 4 | For the gateway's answer, handled in one place (D7). For the check body, as today. |
| Reloading every 30 s for an app left out | Round 7, first note (`mjolnir-n3w1`) | Gone when the seven conditions hold (D10, T6). |

Not touched, because they are on the writing side: an obsolete render that publishes after a reconciler restart (round 2 finding 3, round 3 finding 1), and VM enumeration that uses up the publication's time (round 10 finding 1).

Where the classes that are "as today" would end: when the conditions of a stop judge the gateway's typed answer and not a second reading of the files. That is a change of what a stop rests on, and three reviews of this contract showed it should not ride along with the socket. It is owned by node `mjolnir-08hs.4` (D12).

## D14 and D15: moved

The stop as a step of the route reconciler (D14) and the domain edit on the current row with its actor (D15) left this change after review round 3 (steer, point 16). Their text is the provisional draft [`add-serialised-vm-stop`](../2027-01-01-add-serialised-vm-stop/design.md), bead `mjolnir-08hs.9`, with what the reviews still owe on them. In this change the stop, the registry and the domain API are the code of `87eec25f`. The numbers are not reused.

## D16. Every answer is checked to come from the gateway unit's control group

A listener at the path is not evidence that the public gateway answered. A second copy of the gateway on other ports with the same path override can answer, and its table need not be the public one. A copy that read the files early and bound the path late would also answer, with an instance id that is new and a table that is old. The directory belongs to the gateway's user, so any process of that user can put a socket there.

The controller therefore checks who answered, on every answer it uses: A0, A1, every round of the wait, and the answer of the veto. There is no answer that skips the check and no setting that turns it off.

The mechanism, in this order. First the `lstat` of D11: no entry is `:absent`, and nothing more is asked, because an older or stopped gateway has neither the socket nor, possibly, a control group. Then the controller reads the list of processes in the control group of the unit, `/sys/fs/cgroup/system.slice/mjolnir-gateway.service/cgroup.procs` (`:gateway_serving_unit_procs`). It connects, and on its own end of the connection reads the peer's credentials from the kernel (`SO_PEERCRED`), which give the process id of the process that called `listen` on the socket. After the answer has been read it reads the list again. The answer is used only when that process id is in both lists. A list that cannot be read, is empty or is not a list of numbers, and credentials that cannot be read, make the result `:unavailable`. A connection that fails, or a second read that fails, is `:unavailable` and is never turned into `:absent` by looking at the path again.

**What this proves, exactly.** That the listener was created by a process whose number is, before and after the exchange, the number of a process in the gateway unit's control group. What is trusted is therefore *every process in that control group*. It becomes "the gateway process" only together with an invariant about the unit, which is part of this contract:

- **U1.** The serving gateway starts no process. Today the one process call outside tests is in the `--owner` subcommand (`src/acme.rs:215`), and the test hooks start a thread, not a process (`src/hooks.rs:53`).
- **U2.** The listening socket and the lock file are close-on-exec, so that a process started by a later version would not hold them.
- **U3.** The unit's effective `KillMode` is `control-group`, the default, so no process of an earlier start survives into the next.
- **U4.** The unit's effective `Delegate` is `no`.
- **U5.** The unit has one `ExecStart`, the gateway binary, and one `ExecReload`, `/bin/kill -HUP $MAINPID`. It has no `ExecStop`, `ExecStartPre`, `ExecStartPost`, `ExecStopPost` or `ExecCondition`. While a reload is signalled, systemd runs that `/bin/kill` inside the unit's control group for a moment. It is a process of the group like any other, it is trusted like the others, and it does not listen.

The invariant is checked in three places: by a test on the built gateway (task G8: after reloads, a stored certificate and requests the control group holds one process once the reload commands have ended, and the listener and the lock descriptor that the process actually holds carry the close-on-exec flag); by a test on the unit file in the repository; and at rollout on the *effective* unit, which is the unit file together with any drop-in an operator has added (`systemctl show`), again after every gateway deploy and after a rollback (precondition P2). The tests are regression checks: they would catch a change that adds a child process or drops a flag, and they do not prove that no process can ever be started. Where the invariant does not hold, the proof does not hold, and the controller cannot detect all such cases from the list of numbers: an extra process in the group that listens passes the check.

**Outside the proof, said plainly.** Process ids are reused. A listener can outlive the process that created it when another process holds the same socket. If the creator has died, its number has since been given to a process of the gateway unit, and a surviving holder answers, both readings agree for the whole exchange and the check passes. This needs no timing between the two reads and it does not have to be arranged on purpose. Under U1 and U2 no such holder can come from the gateway itself; it would have to be another process of the gateway's user, in the gateway's directory. The check is not a defence against that. A handle on the peer that the kernel keeps valid (`SO_PEERPIDFD`) would be; it is not required here (steer, point 11), and the runtime the controller is built on cannot read one without native code.

What is no longer trusted, compared with revision 1: another process under the gateway's user id that listens at the path, a second copy of the gateway, whoever started it and on whatever ports, and a copy that started earlier and binds later. None of these is in the unit's control group, and only root can move a process into it. The order in which two gateway processes started is not relied on at all, because another instance always starts the count again (D6, step 7). A compromised gateway process is still the gateway (D4).

**The fallback has a weaker guarantee, and it is today's.** With the setting `off`, and under `auto` when no entry exists at the path in step 5, nothing of D16 applies to the confirmation, because no socket is asked for it. (Under `auto` the pass may have asked in step 2 before it found that it had to write; that answer was checked as D16 says, and it confirmed nothing.) The evidence is then the marker. The marker is a file in a directory that the gateway's user owns (`StateDirectory=mjolnir-gateway`, `src/main.rs:2070–2076`), and so is the runtime directory whose emptiness selects the fallback. The inference path therefore assumes that the only writer of `applied-config` is the gateway process. Another process of that user could write a marker that matches the files on disk while the public gateway still serves the old table, and the publication id would not notice, because it shows which files were checked and not who wrote the marker (`routes.ex:217–224`, `publisher.ex:242–254`). This is the guarantee of the controller in production now. It is not made stronger here, and it leaves with the inference path (node `mjolnir-08hs.7`).

Measured in a Mjolnir VM (Linux 6.12, systemd 255.4, 2026-12-29) with a unit of the same shape (`Type=exec`, a service user, `RuntimeDirectory`): the peer process id read by the client equalled the unit's `MainPID` and was the only entry in `cgroup.procs`, read from Erlang with `inet:getopts(Socket, [{raw, 1, 17, 12}])`; a copy started by hand as the same user was in another control group; the service user could not write `cgroup.procs`; the file read took 0.12 ms. On the production host on the same day, read only: systemd 255.4, a unified control group hierarchy, the unit's control group is `/system.slice/mjolnir-gateway.service` with one process and no child group, `KillMode=control-group`, `Delegate=no`, no drop-in, and every socket the gateway holds has the close-on-exec flag.

*Rejected: comparing the peer with `MainPID` from `systemctl show`.* It is the same identity, asked with a process per answer. In the VM one call took about 170 ms against 0.12 ms for the file, and it brings back a process that can be left behind by a timeout, one of the classes of D13.
*Rejected: a socket that systemd owns and passes to the service (socket activation).* Its lifetime would be exclusive, but a connection to such a socket starts the service, and a question must never start the gateway. The socket would also outlive the process, so "no entry" would stop meaning "no gateway that has the socket", which is what D11 rests on.
*Rejected: trusting the path because of the directory's owner and mode.* That is the first revision. The owner is the user whose other processes are the problem.
*Rejected: a secret that the gateway proves it knows.* A process with the gateway's user id can read what the gateway can.

## Rollout

Every step can be undone without the others. Production steps are run by the owner, under the grant on `mjolnir-08hs` once the review has accepted and the Linux tests pass, with the rollback prepared first.

Preconditions, checked on the host and recorded before step 1, and P2 again after every start of the gateway under a changed unit, a rollback included:

- **P1.** The gateway reads `/etc/mjolnir/gateway.toml` and the drop-ins in `/etc/mjolnir/gateway.d`, which are the files the controller writes and checks: `/etc/mjolnir/gateway.env` sets neither `GATEWAY_CONFIG` nor `GATEWAY_CONFIG_D` to anything else, and the gateway is not in environment mode. (On 2026-12-29 the file set neither.)
- **P2.** The unit invariant of D16, on the effective unit, which is the unit file together with every drop-in: `systemctl show mjolnir-gateway -p ControlGroup -p KillMode -p Delegate -p DropInPaths -p MainPID -p ExecStart -p ExecReload -p ExecStop -p ExecStartPre -p ExecStartPost -p ExecStopPost -p ExecCondition`. Expected: the control group `/system.slice/mjolnir-gateway.service`; `control-group`; `no`; no drop-in; `ExecStart` with the one path `/usr/local/bin/mjolnir-gateway`; `ExecReload` with `/bin/kill -HUP $MAINPID` and nothing else; nothing for the five others. Any other command in any of them fails the precondition. Also: `/sys/fs/cgroup` is `cgroup2fs`; with no reload in progress `cgroup.procs` of the unit holds exactly `MainPID`; the unit's control group has no child group. (All as expected on the production host on 2026-12-29, read only. `systemctl show` prints nothing for a property that is not set.)

0. Save the running gateway binary, its unit file, `gateway.toml` and `gateway.d`, as in the last rollout. Record for every public host what it serves, and the contents of `applied-config`.
1. **Gateway.** `./scripts/deploy.sh root@45.76.77.97 --gateway`. It installs the binary and the unit and restarts the gateway, as every gateway deploy does. Then check: P2; `/run/mjolnir-gateway` is `mjolnir:mjolnir 750`, `serving.sock` is `srw-------` and `serving.lock` is `-rw-------`; `mjolnir-gateway serving` as root prints a table whose hosts equal those of `config check --json` and whose digest equals `applied-config`, and names a process id equal to `MainPID`; a `systemctl reload` raises the generation by one and leaves the marker correct; a connection as another user gets nothing; every public host and QUIC answer as recorded. The controller in production still confirms by the marker and does not know the socket exists.
   *Rollback, in this order, each line checked before the next:*
   1. `systemctl stop mjolnir-gateway`, while the unit that declares the runtime directory is still the installed one. The public gateway is down from here, for about as long as a restart.
   2. `test ! -e /run/mjolnir-gateway && test ! -L /run/mjolnir-gateway`. If something is there: when it is a directory owned by `mjolnir` that holds nothing but the socket `serving.sock` and the regular file `serving.lock`, and no process has either open, remove those two and the directory; anything else, stop and look.
   3. Put back the saved binary and unit. `systemctl daemon-reload`.
   4. `systemctl start mjolnir-gateway`. The unit is active, P2 holds, every public host answers as recorded, `applied-config` holds the digest of `config check --json`.
   5. Prove that a publication is confirmed, by the means the installed controller has. With the controller of this change, on `auto`: ask for a publication and see it logged as confirmed by `inference`. With the controller of `87eec25f`, which is the one in production when only the gateway has been deployed and which logs no path word: `RouteReconciler.publish()` returns a confirmed result and `applied-config` equals the digest of `config check --json`.
   Why the order matters. With the old unit put back and `daemon-reload` run *before* the stop, systemd no longer knows the runtime directory and does not remove it. In a Mjolnir VM (systemd 255.4) with a stand-in service that does not remove its own socket, the directory and the socket stayed after the restart and after a later stop, and the next process could not bind (`EADDRINUSE`). The gateway of this change removes its own socket when it is stopped in an orderly way (D5, step 6), so after the wrong order it will usually leave an empty directory and the lock file, which is "no entry" at the socket path and lets `auto` infer. A socket is left only when the gateway was killed. Either way the right order leaves nothing, and line 2 is the cure for whatever the wrong one leaves. A socket left behind is an entry, so `auto` refuses to infer (D11) and every publication stays unconfirmed until line 2 is done. Setting the controller to `off` is a separate action that also ends it.
2. **Controller.** First the rehearsal, task R2a, in a Mjolnir VM with systemd, with both unit files, a copy of the production configuration and the controller of this change on `auto` throughout:
   - forward: the gateway of this change under its unit. Change the port of the test app's route in the registry, so that the generated file differs; that publication is confirmed as `socket`, and P2 holds. A second pass with nothing changed is `unchanged`;
   - the controller of `87eec25f` against the gateway of this change, before anything is rolled back: with another forced route difference, `RouteReconciler.publish()` returns a confirmed result by the marker;
   - the rollback of step 1, lines 1 to 5, to the saved binary `899b72c6` (on the host under `/var/lib/mjolnir/rollback/gateway-2026-12-29`) and the saved unit, with the controller of this change: after line 2 nothing is at `/run/mjolnir-gateway`; P2 holds after line 4; the publication of line 5, again with a forced route difference, is confirmed as `inference`;
     **Correction, 2026-12-29.** The path in this line is wrong. `/var/lib/mjolnir/rollback/gateway-2026-12-29` holds the binary from *before* `899b72c6` (sha256 `c163b599…`), which has no `config` subcommand, so neither controller can publish with it. The rollback set of this change, for this rehearsal and for the rollback of step 1, is `/var/lib/mjolnir/rollback/gateway-serving-query-2026-12-29/`: the binary built from `899b72c6` (sha256 `53561a5e…`) and its unit. Line 2 of the rollback is now `scripts/gateway-runtime-dir-clean.sh`.
   - the same rollback once more with the controller of `87eec25f`: line 5 in its second form;
   - forward again with the deploy's own sequence and a forced route difference: confirmed as `socket`;
   - the wrong order once (old unit and `daemon-reload` before the stop): *record* what is left in `/run/mjolnir-gateway` and how the next publication is confirmed. No outcome is required of this line. Afterwards reset the fixture: stop the gateway, remove `/run/mjolnir-gateway` by hand, and start from the forward state;
   - a forced leftover: with the old gateway running under the old unit, root creates `/run/mjolnir-gateway` with owner `mjolnir:mjolnir` and mode `0750`, and in it, as the gateway's user, a socket `serving.sock` that nobody listens on (bind and close) and an empty regular file `serving.lock`. No process has either open (checked with `fuser` or `lsof`). The next publication, with a forced route difference, is unconfirmed; the marker was not read and inference was not used. Then line 2 of the rollback with its safeguards, and the next publication is confirmed as `inference`;
   - line 2 refuses to remove: a directory that holds any other entry, and a socket that a process has open.
   Then deploy the controller with the call page artifact variables (`--app-only`), with the setting unset. Check: the routes in `apps.toml` are the same apart from the id; the first pass after the deploy is logged as `unchanged` when nothing has to be written and as `socket` otherwise, and later passes as `unchanged`; a redeploy of a test app with a custom domain is confirmed as `socket`, because it has to write. That redeploy stops its previous VM, and the log shows the question before the stop asked and passed; with the gateway's reload made to fail on a test host name the deploy keeps the previous VM and names it.
   *Rollback, fastest first:* set `MJOLNIR_GATEWAY_SERVING_QUERY=off` in `/etc/mjolnir/env` and restart the controller (about four seconds, VMs keep running); or deploy the previous controller release, which needs only the marker; or roll the gateway back as in step 1, after which the controller under `auto` uses the inference by itself.
3. **Watch.** Node `mjolnir-08hs.7` has D12's conditions as its entry gate. Until they are met, count publications by how they were confirmed. Count also the deploys that the veto kept, by the word of its reason: a deploy kept because a reload was in flight or the gateway had restarted leaves a VM running that nobody stops (`mjolnir-migo`), and if that is not rare the single question of D9 is reconsidered. Any `inference` outside a gateway restart, and any unconfirmed deploy, is looked at before the conditions are called met.

## What nodes .4 and .5 can build on

Node `mjolnir-08hs.4` retires the Elixir copy of the gateway's parser. This change removes none of its uses: `settle` judges a candidate from the text of `config check --json` (`publisher.ex:135–159`, `177–183`), the names left out are judged on a check body, and so are the conditions of a stop (D6). `Config.parse_backend/1` and its helpers (`lib/mjolnir/gateway/config.ex:178–199`, `315–349`) can go when the offline check gives each endpoint as the gateway parsed it and those callers compare parsed values, which changes the check's JSON and the input of the stop's conditions and belongs in that node's contract (see D12). What this change gives node .4: the answer's endpoint fields are the representation such a check would print, `Serving` holds the three questions of D7 as comparisons of parsed values, and the answer reuses the field names of `config check`. `Gateway.Classify` (`lib/mjolnir/gateway/classify.ex:26–67`, `77–87`) answers questions about files on disk and about a document a caller supplies. The answer's `host` part answers a different question, the live class of a name, and replaces none of them.

Node `mjolnir-08hs.5` moves the publisher glue out of `main.rs`. The status, the answer builder and the listener are already a library module with a writing half and a reading half (D8), so `run_publisher` and `reload_from_disk` can move without touching the query; and once `publish.rs` is gone the swap is a step in memory that a library test can drive without a process, a signal or a state directory.

## Excluded

What the claim of "What this change promises" does not cover. Each item is a way in which a VM that is still routed, or about to be, can be stopped, or a thing a confirmation does not say. None is made worse by this change. Each has its owner.

Owned by `mjolnir-08hs.9` (`add-serialised-vm-stop`):

- **Anything that changes after the snapshot of the veto's answer** (D9, D3): a reload that begins then and loads a route to the previous VM, from a file that was already on disk or is written afterwards.
- **A later publication of the controller** that is running or starts when the stop is decided, and changes what is served.
- **A domain edit that read the app's row before the deploy** and writes afterwards. It writes the displaced VM back, after the deploy's last count read. It is also authorised against the row it read and not the row it changes, and it erases four guest fields of the row (`api/domains.ex:260–271`).
- **A certificate install that writes an older base file back** after the deploy's checks (`gateway/certs.ex`, which reads the whole file and can write it much later).
- **A stop that was sent and whose wait timed out.** The request stays in the VM's mailbox and takes effect later (`vm.ex:519`, `1905–1907`). The deploy reports the VM as possibly still running, which is true.
- **A route to the previous VM saved by an operator or an outside tool** and loaded after the veto.

Owned by other beads:

- **A VM adopted before its deploy committed**, then displaced by another deploy: `mjolnir-k9rm`.
- **A kept VM.** Nothing stops it later: `mjolnir-migo`. The veto adds ways to keep (a reload in flight, a gateway restart, a socket that does not answer at that moment).
- **Who wrote the marker, on the inference path** (D16), and the unbounded read of it (D4): today's guarantee, leaves with node `mjolnir-08hs.7`.
- **A gateway whose publisher task has died while at rest.** Reloads stop and the counters stop, equal to each other. Questions are still answered and the answers are true. An unchanged publication can still be confirmed. A publication that needs a reload ends unconfirmed at its deadline, every time, until the gateway is restarted: `mjolnir-zbz1`.

Without an owner, stated as limits:

- **A listener inherited from a dead process whose number the gateway now has** (D16), and anything else that breaks the unit invariant U1 to U5 without being noticed at a rollout.
- **A process that writes in the socket's directory without the lock** (D5). It needs the gateway's user id or root.
- **An answer beyond the budgets of D7.** A configuration whose honest answer exceeds the frame, the heap or the deadline cannot be confirmed by the socket. Publications are unconfirmed and VMs are kept until the operator sets `off`.
- **A route to port 0, or to an address with an IPv6 scope, anywhere in the gateway's configuration** keeps the previous VM of every deploy on the host, because the controller's parser cannot read such a backend in the check body. This is the behaviour at `87eec25f` (D9).
- **An app without a domain.** Its deploy does not wait for a route and stops the previous VM at once, as today (`runtime.ex:510–513`). A render is still triggered in the background, and that render asks the gateway like any other. When a domain was removed a moment earlier and that render has not run yet, the VM is still in the gateway's table when it is stopped.
- **What "served" means.** First choice for new connections. Not that the new VM's guest is healthy, not that connections opened under the earlier table have ended, and not that an address stays with one VM.
- **A signal that has been delivered but whose reload has not begun** cannot be seen (see the spike).

## Unverified hypotheses

- `q1`: one query after SIGHUP can be tied to a reload that began after the file was put in place. **go.** Confidence high. Verification: read from the code (`main.rs:1795–1821`, `1854–1863`, `2235–2239`, `2484`, `2544`) and the five existing tests named in the spike section, run at `0b0029e3`. The counter itself is not prototyped; tasks G2a to G2c are its tests. No separate synthesis file: the spike section above is the finding.
- That the digest the gateway holds in memory for its live table is byte for byte the digest `config check --json` prints for the same files is read from the code (the publisher's `digest`, which is what it writes to `applied-config`, `src/publish.rs:131`) and is what the seven `t05_` tests exercise through the marker. Task G6 compares the two directly.
- The Rust side of D5 step 5: that the socket crate in use lets the gateway set the mode on the unbound socket before `bind`. The kernel behaviour is measured (D5); the crate call is not. If it cannot be done, the builder reports before choosing another way, because a `chmod` by path is what D5 forbids. On macOS, where tests run, `fchmod` on a socket is not supported; there the directory rule of D5 step 1, the lock and the peer rule apply all the same, and the mode is promised and tested on Linux only.
- `flock` on the lock file (D5) is specified and not run.
- The heap cap of 64 MiB in D7 is a figure, not a measurement. Task C1 sets it: the largest answer that fits the frame is decoded and checked under the cap, or the cap is raised, or the result for such an answer is recorded as `:unavailable` with the word `heap`, which D7 allows.
  **Correction, 2026-12-29.** Settled: the cap stays at 64 MiB, and an answer of ordinary entries is `:unavailable` with the word `heap` from about 15,000 routes. The figures are in the correction in D7, "How far away that is".
- That the JSON decoder keeps a key written twice when asked for ordered objects was run: `Jason.decode(~s({"hosts":[1],"hosts":[2]}), objects: :ordered_objects)` returns both pairs, and the default returns only the last.
- How the controller's parser reads the backends this revision talks about was run at `b2e8a3b1` with `Mjolnir.Gateway.Config.parse_backend/1`: a port written with 1,025 leading zeroes and `80` is port 80; port 0 is an error; `[fe80::1%eth0]:80` and `[fe80::1%0]:80` are errors; an IPv4-mapped address is read as dotted IPv4. An error counts as pointing to the previous VM (`runtime.ex:694–699`).

## Answers to review rounds 1 to 4

One entry per must-fix finding. Each says where the matter stands now: **fixed here** with the place, **moved** to the draft [`add-serialised-vm-stop`](../2027-01-01-add-serialised-vm-stop/design.md) (its section "Owed from the reviews"), **gone** with the stop step, or **limit** with the place it is stated. "Spec" is `specs/gateway-serving-query/spec.md`. What is decided, as opposed to answered, is in [`steer.md`](steer.md).

### Round 4 ([`reviews/2026-12-29-advise-4.md`](reviews/2026-12-29-advise-4.md))

1. **Preserve the fresh disk observation for a stop authorised by D10.** Fixed here (steer, point 23). Condition 7 of D10 is now a fresh `config check` run after A0, under the publication's deadline; the pass is unchanged only when its digest equals A0's, and its body is the one handed on, for the names left out and for the stop. The generated file (condition 4) is read after A0 as well, so the order is the deployed loop's. It is done on every unchanged pass. C0 stays only as what R is built from; it is compared with nothing and handed to nobody. Where: D10 (rewritten, with the reviewer's sequence under "Why the order matters"), D6 steps 1 and 2 and its table, the paragraph on D10 in "What this change promises"; spec requirement "Nothing is written when the gateway already serves the routes", scenarios "The disk was clean before the table was" and "Nothing changed, and a deploy waits"; tasks C2 and C5f (the gated sequence that requires the previous VM kept, the clean positive control, and the saved edit moved to after the step-1 check).

"Builder must watch". *1, the strict inequality:* task C5a has two lines that isolate it, one simulated and one with the real binary; each fails for a digest-only and for a greater-or-equal implementation, and the intermediate observation of G2c is kept as a separate ordering test (steer, point 24). *2 to 5:* each is a "Watch" list in `tasks.md` under the task it concerns (C1, C2, C3, C4b, C5b, G1, G3, R2a). Two of them were more than a caution and are corrected in the text: D3 said the answer is built in the blocking section that builds the table, and the table is built after that section today; and the rollout's check after the controller deploy required a `socket` confirmation that a first pass can legitimately not give. One spec scenario, "The body is the check's", said two publications hand on an equal body; the publication id makes their digests differ, and it now compares hosts. *6, shorthand:* the typed migration is owned by `mjolnir-08hs.4` (proposal, D12, D13, tasks); the proposal qualifies the unchanged pass by D10 and by the setting, and says that under `auto` a pass may ask in step 2 before a write falls back; D10 and D16 say the same; D10 says what an unchanged result does not claim; "snapshot" is defined in D3 and used for the exclusion in D9, "Excluded", the spec and the proposal; C4a's "every keep" is scoped to routed displacements, with the case of no displacement and the T1 exception named.

### Round 3 ([`reviews/2026-12-29-advise-3.md`](reviews/2026-12-29-advise-3.md))

1. **Restore the original stop predicates and resolve the port-zero outcome; restore the final check of the registered process.** Fixed here, by leaving the stop where it is. Every deployed condition is listed with its lines and marked unchanged ("What this change promises", rows 1 to 12); the conditions on the publication's body judge a check body with the controller's own parser (rows 3, 5, 9), and the comparison of the registered process immediately before the stop is row 11. A route to port 0 or to a scoped address keeps every stop on the host, as at `87eec25f` (D9 "What it cannot do", "Excluded"); task C5h no longer expects a stop for such a configuration and compares its outcome with the setting `off`; task C4a has the port-zero line. Spec requirement "A stop needs every condition the earlier controller needed", scenarios "A route to port 0 keeps the previous VM, as before" and "The registered process changes just before the stop". The parts of the item about the state read taken before queueing are gone with the stop step, and are carried in the draft.
2. **The controller can restore a route after the check of the files.** Moved. This change no longer checks the files in a stop step and makes no claim about what is written after its last look: everything after the veto's answer is excluded (D9 "It is a veto and not an exclusion", "Excluded", first and fourth items). The sampled-marker weakness of the inference path is gone with the step: this change does not read the marker at the stop.
3. **Whose confirmation path and marker govern a delayed stop.** Gone with the stop step, and the smaller question that is left is answered: the veto belongs to the deploy's own publication. It is asked only when that publication was confirmed as `socket` or `unchanged`, against that publication's instance, generation and digest, and there is no `latest` (D9, D11, D6 step 8). A socket that has disappeared by then keeps. Spec requirement "One more look before the stop can only keep the VM", scenarios "The socket is gone just before the stop", "Another instance answers just before the stop" and "A publication confirmed by inference". The question as it stands for a serialised stop is moved.
4. **The sixteen-second bound rests on unbounded operations.** Gone with the stop step; moved for whoever rebuilds it. The one operation this change adds under the deploy's lock is the veto, a single `Serving.ask` whose process the caller ends at one second (D7 first list, D9 "Why there"). Task C5d has the line with a socket that accepts and never answers.
5. **D7 cannot consume every honest answer it promises.** Fixed here. D7 "Which limits define compatibility": no limit on the length of `backend`, `source` or `unix`; three budgets (frame, heap, deadline); acceptance is promised inside the budgets only; outside them the result is `:unavailable`, which keeps VMs and never falls back by itself; no declaration is ever dropped, on either side. Spec requirement "An answer is used whole or not at all", scenarios "A backend spelled in a thousand bytes" and "An answer beyond the frame"; tasks C5c (padded port, the largest answer), C5h (padded port in the mixed configuration), G6 (`too_large` counts the whole line).

"Builder must watch". *1, wording:* applied to what is still here: row 7 names configured extras; D13 is about confirmation only; D10 promises zero writes only when its conditions hold; the proposal names D16's limits, the `off` exception and the background render of an app without a domain. The two spec lines about S2 and about "no write" in the step are moved. *2, the stop-step tests:* moved. The veto's tests are task C5d, each with the wrong implementation it must fail. *3, message and lock semantics:* moved, except what is kept here: the existing pending line (D9) and every pattern that matches a publication result (D6). *4, the effective unit and the listener:* applied: P2 inspects `ExecStart`, `ExecReload`, `ExecStop` and `MainPID` on the effective unit; U5 and tasks G5 and G8 refuse unexpected commands and allow the `/bin/kill` of a reload; G8 is named a regression check; D5 runs blocking path work off the async workers, releases the status lock before I/O, cannot be poisoned by a handler, verifies the mode after `bind`; the frame counts the whole line (D2); the spec's mode sentence is scoped to Linux. *5, R2a:* applied: a forced route difference for every required confirmation, a reset after the wrong-order leg, root creates the directory, the lock file exists, both entries are checked closed, and the old controller meets the new binary before the rollback. *6, hostile input:* applied to the client: a scope out of range, a unix route with a rival, an address that cannot be parsed and two answers that contradict each other are refused (D7); nothing that depends on a reply's size leaves the checking process, so there is no caller decoding to measure; a bad first answer forces the normal path and one bad round permits a later one (C5a); the generation test forces a write so the unchanged pass cannot short-circuit it (C5a). Expired waiters and the shared binary are gone with the stop step.

### Round 2 ([`reviews/2026-12-29-advise-2.md`](reviews/2026-12-29-advise-2.md))

1. **Serialising route workers does not serialise every reload.** Moved. Here: a reload that has finished before the veto is seen by it (T5); one that begins after it is excluded.
2. **"Keep" cannot be promised for every failed stop.** Moved. Here it is the deployed behaviour, stated under "Excluded": a stop whose wait timed out is reported as possibly still running, and may take effect later.
3. **A deploy can write an already displaced VM after the count read.** Limit, bead `mjolnir-k9rm` ("Excluded").
4. **A domain edit on the current row needs authorisation on that row.** Moved with D15. The domain API is unchanged here.
5. **D16 proves less than the stated service identity.** Stands: D16 with its boundary, U1 to U5, the weaker guarantee of the fallback; and round 3's note 4 above.
6. **D5 cannot promise never to unlink a replacement.** Stands: the lock file, D5.
7. **The schema excludes supported configurations and admits impossible answers.** Stands, with round 3 item 5 above. The source that was cut for display is gone: no text of an answer is shown or kept.
8. **R2a mandates a failure that correct shutdown prevents.** Stands, and is deterministic now (round 3, note 5).

"Can follow". *1, the queue* and *2, the row's URL:* moved. *3, the listener policy:* stands (D1, task G6). *4, total delivery cost:* resolved another way: nothing is delivered (D7). *5, the immediate path:* "Excluded". Steer point 8, the scope of `off`: D11 and D2 rule 4; spec scenario "The setting off and another operation".

### Round 1 ([`reviews/2026-12-29-advise-1.md`](reviews/2026-12-29-advise-1.md))

1. **The final observation can be superseded before the stop.** Moved. Here the veto shortens the distance and excludes nothing (D9).
2. **The "no later reference" condition has an uncovered writer** (the domain edit). Moved with D15.
3. **D10 can keep a transient shadow live forever.** Stands: D10 condition 6, and now also condition 7, which sees the same case as a difference of digests. Spec scenario "A shadow that is gone from disk"; task C5f.
4. **A listener at the path is not evidence that the public process answered.** Stands: D16, D5, D6 step 7 first rule, D11.
5. **D7 accepts contradictory replies and leaves the resource bound incomplete.** Stands: D7.
6. **A single poll can require opposite decisions.** Stands: the gateway is judged only at rest (D6).
7. **Gateway rollback does not establish the absence that `auto` requires.** Stands: the rollout's five lines, task R2a.
8. **The acceptance tests do not prove the two ordering edges, and C4 cannot pass literally.** Stands for the ordering: tasks G2a to G2c and C5a. One assertion of C4b is withdrawn with the digest tie: the socket path does run `config check` after the rename, so it asserts zero reads of the marker and no longer zero checks.

"Can follow". *Liveness:* a gateway that exits when its publisher ends is bead `mjolnir-zbz1`. *Test matrix:* tasks G6, G7, C5g. *Deletion estimate:* corrected again, downwards, in D12. *Port zero:* accepted in the gateway's answer (D7); in the check body it is read as today (D9).
