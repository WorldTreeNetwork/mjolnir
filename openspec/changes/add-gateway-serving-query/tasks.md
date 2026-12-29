# Tasks

A box is work this change owes. `D1` to `D16` are the decisions in [`design.md`](design.md). Cargo output goes to `CARGO_TARGET_DIR=<repo>/native/target` only (FACT 3 on `mjolnir-08hs`). Tests that need Linux, root, a second user or systemd run in a Mjolnir VM on the server, not on the host. Every test line names a behaviour, and the test fails without it. Where a wrong implementation is named, the builder makes that change once, sees the named test fail, and reverts it.

## Gateway (`native/mjolnir_gateway/`, `systemd/mjolnir-gateway.service`)

- [ ] G1 `serving` library module: the status (instance, `started`, `finished`, last refusal with its kind, prepared `applied`), with a writing half for the publisher and a reading half for the listener; the builder of `applied` from a `LoadedConfig` and its `RouteTable`; `CheckedHost` carries the parsed endpoint; the request parser dispatches on `op` from a table with one entry (D1, D2, D3, D8). Test: over the fixture configurations of the existing check tests, `config check --json` prints byte for byte what the binary of `0b0029e3` prints.
- [ ] G2 The publisher raises `started` before `reload_from_disk` reads a file, and ends every attempt, applied or refused, in the one critical section of D3. **These three are the tests of spike q1. If they cannot be made to pass, stop and report.**
  - [ ] G2a *The count is raised before the first read.* Hold a reload at the gate `reload:start` (`main.rs:1855`, before the read). An answer taken there shows `started` one above `finished`. Change a file while it is held, release: that reload loads the changed file. Wrong implementation that must fail this: raising `started` after the files are read.
  - [ ] G2b *An older load never shows a newer file.* Hold attempt `n` at `reload:built` (it has read the files). Put a file in place with a route that no earlier table holds. Read `started = s`. Send SIGHUP. Release to `reload:done` (`main.rs:1814`) and hold there: the answer shows generation `s` and the table without the new route. Release: the answer at a generation above `s` shows it. No answer at or below `s` ever shows it.
  - [ ] G2c *The wanted route from an older load.* The live table routes a name to A at generation `g`. Hold attempt `n` at `reload:built` with a file that routes it to B. Put a file in place that routes it to A, read `started = s`, send SIGHUP. Three answers are observed, each at a hold: generation `g` with A, generation `s` with B (held at `reload:done`), a generation above `s` with A.
- [ ] G3 The listener and its bring-up: path from `RUNTIME_DIRECTORY` or `MJOLNIR_GATEWAY_SERVING_SOCKET`, none when neither is set; the five steps of D5 in a task that nothing in the start waits for; mode set before `bind` and no change of mode by path; the peer rule; one request, one answer; the limits of D2 and D5. If the socket crate cannot set the mode on the unbound socket, stop and report before choosing another way.
- [ ] G4 `mjolnir-gateway serving [HOST] [--socket PATH]`: the answer on standard output, the answering process id on standard error, exit 0; a reason on standard error and exit 1 otherwise (D8).
- [ ] G5 Unit file: `RuntimeDirectory=mjolnir-gateway`, `RuntimeDirectoryMode=0750`. No `Delegate=`, no `KillMode=`.
- [ ] G6 Tests of what an answer says and of the limits:
  - a burst of forty signals with a sampler: in every answer the digest and the hosts belong to the same configuration, the counts never go down, `finished` is `started` or one less, and `rejected` is null exactly when the generation equals `finished`;
  - a refused reload, by a bad file, by a missing file and by a changed listener address: generation, digest and table as before, `finished` advanced, `rejected` names that attempt with the kind `parse`, `missing` or `listen`, the answer holds no text of the bad file, and the old route still answers;
  - status around the marker: while staging `applied-config` fails the attempt is refused with kind `marker` and the table is the old one; when the swap succeeds and the marker write after it fails, the attempt is applied, the generation is new and `rejected` is null (the existing gates `publish:staged`, `publish:swapped`);
  - a reload of unchanged files: new generation, same digest;
  - a restart: another instance, generation 0;
  - a stored certificate (`cert:served`) changes neither count nor generation;
  - what is reported is what is served: for a route, a second declaration of the same name with another backend, a second identical declaration, an alias behind a route, a lone alias and a unix route, exactly one declaration of the name is marked, and it agrees with where a real request for that name goes;
  - `host`: the class equals the word `config classify` prints, for a local route, an alias, an Iroh fallthrough name, a parked name, a rejected name and a name under a nested apex; and asked for one name before and after a reload that changes its class, each answer's class belongs to that answer's generation;
  - an address written as IPv4-mapped IPv6 is reported as dotted IPv4, a scoped address carries `scope`, and a route to port 0 is reported with port 0;
  - framing: a request of exactly 512 bytes with its newline is answered, one of 513 is dropped; a client that sends nothing is dropped within a second; a client that sends a request and never reads, against a table large enough that the answer does not fit the socket buffer, is dropped within two; while they hang, proxied requests are answered and a SIGHUP is applied;
  - two hundred connections opened at once: at most four are held, the others are closed, proxied requests are answered;
  - a `host` of 254 bytes, a `host` that is a number, an unknown `op` (use `certificates`), a body that is not JSON, and `v: 2` each get their error and change neither count nor generation;
  - a configuration whose answer exceeds 8 MiB gets `too_large`, and the gateway serves it;
  - a handler that panics (test hook) ends that connection only: the next request is answered;
  - the listener failing after startup (test hook) is logged once and proxied requests are answered;
  - the CLI: against a live socket it prints the answer and exits 0; with no socket, with a refusing socket and with `bad_request` it prints one line on standard error and exits 1;
  - the peer rule as a unit test, and with a real kernel check: in the VM, as root, a test socket made reachable for everyone (mode and directory opened by the test) refuses a third user without a byte read or written, and answers root and the gateway's user;
  - the seven `t05_` tests at `tests/live_gateway/main.rs:583–920` pass unchanged, by name: `t05_marker_after_boot_a_changed_reload_and_an_unchanged_reload`, `t05_marker_after_a_burst_of_forty_signals`, `t05_marker_keeps_the_live_digest_after_a_rejected_reload`, `t05_marker_is_never_present_for_a_table_that_is_not_live`, `t05_reload_is_refused_when_the_marker_cannot_be_replaced`, `t05_marker_write_that_fails_after_the_swap_leaves_no_marker_and_is_retried`, `t05_a_marker_left_by_an_earlier_process_does_not_survive_startup`. The previous controller still works against this gateway.
- [ ] G7 Tests of the bring-up (D5). In each the gateway starts and answers a proxied request:
  - no `RUNTIME_DIRECTORY` and no override, a directory that does not exist, a directory writable by group, and a directory that is a symbolic link: no socket, logged once;
  - a stale socket of the gateway's user: replaced, and the new one has mode `0600` (Linux);
  - a live listener at the path, here a second process and in a second case a second copy of the gateway on other ports with the same override: the first one's socket is in place and still answers with its own instance; the second copy serves its routes and no socket;
  - a symbolic link at the path, to a file outside the directory and to nothing: link and target unchanged, nothing created at the target, no socket;
  - a regular file, a directory and a FIFO at the path: unchanged, no socket;
  - a socket at the path whose listener neither accepts nor refuses (full backlog): a proxied request is answered while the examination is still running, then no socket, entry unchanged;
  - at shutdown the gateway removes its own socket, and does not remove an entry that replaced it.

## Controller (`lib/mjolnir/gateway/`, `lib/mjolnir/deploy/`, `lib/mjolnir/api/domains.ex`, `lib/mjolnir/vm.ex`, `config/`, `test/`)

- [ ] C1 `Mjolnir.Gateway.Serving`: `fetch/1` in a process of its own with one deadline and a capped heap; `lstat` of the directory and the path, `:absent` only for no entry; the peer's process id from the kernel and the unit's process list before and after (D16), with the `:unit_pids` seam and `:gateway_serving_unit_procs`; the checks of D7 and the reduced answer; the two questions "served alone" and "points to"; the setting `:gateway_serving_query` and the socket path in `config/runtime.exs` (D7, D11, D16). The heap cap is set by test: an answer with 2,100 routes passes with room.
- [ ] C2 `Publisher`: steps 2, 5 and the socket branch of step 7 of D6, the six conditions of D10, the names left out judged on the gateway's answer, a result that names its path, and one log line per publication saying how it was confirmed or why not (D6, D10, D11). `RouteReconciler.public_result` and `Runtime.publish_route` pass the path word on unchanged.
- [ ] C3 The stop step (D14): `RouteReconciler` keeps the latest result and serves `stop_previous/1` as the nine steps, before a queued publication; `Deploy.Runtime` reads the previous VM's state, asks, withdraws on its own timeout, and no longer stops a routed previous VM itself; `VM` gains what the step needs to stop the one process the deploy read, with the check `stop_if` makes today. The immediate cutover of an app without a domain is not touched.
- [ ] C4 Acceptance against the cutover tests of `add-gateway-apex-certs` (`test/mjolnir/gateway/cutover_test.exs`, `controller_certs_test.exs`), split in two.
  - [ ] C4a *Common outcomes.* One table of cutover cases, each with its outcome: which VM is stopped or kept, the deploy's result and line, the names left out, the class of log line. It is taken from the existing tests and run on both paths by one simulated gateway behind the `:serving`, `:check`, `:reload` and `:read_applied` seams. The simulated gateway keeps a live table that changes only when a reload is delivered and released, whatever the files on disk say.
  - [ ] C4b *What belongs to one path.* On the inference path the existing tests run as they are, with their marker gating, check ordinals and reload counts (`controller_certs_test.exs:544–574`, `613–650`; `cutover_test.exs:1645–1663`, `2026–2075`, `2079–2093`), selected by `:serving` returning `:absent`. On the socket path every case of C4a also asserts: `:read_applied` was called zero times, `:check` was called zero times after the rename, and `:reload` was called as often as D6 and D10 say, which is zero for an unchanged pass.
- [ ] C5 New tests.
  - [ ] C5a *Order and judgement (D6).*
    - when the `:serving` seam is called for the note of step 5, the generated file on disk is byte for byte the candidate, and the recorded order of calls is rename, that question, reload. Wrong implementation that must fail this: noting the count before the rename;
    - real binary (`--include gateway_binary`): the sequence of G2c driven through the controller. The publication is not confirmed on the answers at generation `g` or `s` and is confirmed on the one above `s`. Wrong implementations that must fail this: judging content only, and accepting a generation equal to the noted count;
    - with the note at 5: generation 6 with attempt 7 refused at rest ends unconfirmed within two poll intervals, with the attempt and its kind in the log and no configuration text; attempt 6 refused and attempt 7 applied is applied; attempt 6 refused with attempt 7 in flight decides nothing; generation 6 with attempt 7 in flight decides nothing;
    - the gateway restarts during the wait: the controller notes the new instance and signals again; confirmed when that instance then applies a load above its noted count and its table has the route; when that table lacks the route the *publication* is confirmed with the name left out and the *deploy* is pending with the previous VM kept; when the new instance never reloads, unconfirmed at the deadline;
    - a deploy against a gateway that never reloads does not stop the previous VM, and names it; once with the simulated gateway and once with the real binary and a reload that sends no signal;
    - the socket answers in step 5 and then goes silent: unconfirmed at the deadline, and the marker and the fresh check are never read.
  - [ ] C5b *Who answered (D16).*
    - a listener that is not in the unit's process list answers that the wanted route is served: no answer; under `auto` the publication is unconfirmed and inference is never called;
    - real binary: a second copy of the gateway on other ports with the same socket path, while the first is the one in the process list: its answer is not used;
    - an answering process that is in the list before the connection and gone after the answer: no answer;
    - the process list unreadable, empty, or not numbers: no answer; peer credentials unreadable: no answer;
    - the copy that read early and binds late: the noted instance ends, another gateway process that loaded the old file at its start answers and is in the list: the count starts again, and no stop happens on its startup table;
    - Linux, in the VM with a real unit: the default reader finds the service's process in `cgroup.procs`, and a copy started by hand as the same user is refused.
  - [ ] C5c *Whole or not at all (D7).* Each of these is no answer, at the unchanged check, at the note, at a poll and in the stop step: another `v`; a missing field; a field of another type; `finished` above `started`; a generation above `finished`; `rejected` null with the generation below `finished`; `rejected` naming an attempt other than `finished`; a `kind` with a space; a route with neither `tcp` nor `unix`; a route with both; an alias with `tcp`; a port of 65536; two marked declarations of one name; no marked declaration of a name; an alias marked while a route of that name exists; bytes after the newline; no newline within 8 MiB; no newline by the deadline with bytes arriving every 50 ms; 8 MiB of nested arrays; truncated JSON. After each the controller answers its next call. A valid answer with ten thousand unknown keys, some of them nested, is accepted, and the term the reconciler sends to its callers holds none of them. An answer that holds an unrelated route to port 0 confirms another app's deploy. A source of 2,000 bytes with control characters, shown in a deploy's output, is cut to 255 and cleaned.
  - [ ] C5d *The stop step (D14).*
    - the step paused after its final answer: a trigger and a `publish` request sent meanwhile cause no render, no write and no reload until the step returns, and run after it;
    - a successor already started: B's request waits; when the successor ends confirmed with the name at C, A is kept and named; when it ends confirmed with the name still at B, A is stopped on an answer taken after it; when it ends unconfirmed, A is kept;
    - a successor only queued: the step runs first and stops A, the queued publication starts after it;
    - a delayed inference reply: the deploy is paused after receiving a confirmation by inference, a later inference publication no longer routes the domain, the deploy resumes: kept. The same with a later publication that still routes it: stopped, on the later body;
    - on the socket path the answer used is one taken in the step: a declaration on the previous VM's address that appears after the confirmation keeps the VM; an answer from the same instance with a lower generation keeps it; an answer from another instance keeps it; no answer within the step's own second keeps it, also when the publication's deadline has long passed;
    - a reconciler that has confirmed nothing yet keeps; the lock held by an adoption for longer than a second keeps; a previous VM whose registered process changed after the deploy read it keeps;
    - a request whose caller has died or withdrawn is dropped before its step; a step that ends after its caller gave up logs that;
    - a confirmation delivered to the deploy after the publication's deadline stops the VM exactly when the step's own answer allows it.
  - [ ] C5e *A domain edit (D15).* A real `Domains.set_domain` paused after its first read of a row that names A; a deploy replaces A with B and runs to the point after the step's count read; the edit resumes: the row names B with the new domain, the count of A is unchanged, A is stopped, and the next render has no route to A. The same for `remove_domain`. Wrong implementation that must fail this: the present read and write. The existing test of the other ordering (`cutover_test.exs:982–990`) passes.
  - [ ] C5f *Unchanged (D10).*
    - an app left out for good: two retries in a row write nothing (same inode, same bytes) and call reload zero times;
    - each of these takes the normal path: a reload in flight; a file that differs; a live table that lacks one generated route; a most recent reload that was refused;
    - the shadow that is gone from disk, with the simulated gateway of C4a holding X until it is reloaded and no further event: for a registry domain and for an extra name, the first retry writes and reloads and the name is then served from the generated route. The simulated table must not change when the disk changes;
    - an unchanged publication confirms a waiting deploy, whose previous VM is then stopped by the step on its own answer.
  - [ ] C5g *Which path (D11).*
    - the three settings: no entry under `auto` uses the inference and logs a warning, under `required` is unconfirmed with the inference never called, and `off` never asks the socket;
    - under `auto`, each of these is unconfirmed with the inference never called: a socket that refuses, one that times out, an error answer, a regular file at the path, a symbolic link to a socket, a symbolic link to nothing, a directory of the path that is a link;
    - the answer at step 2 and no entry at step 5: inference for this publication. No entry at step 2 and an answer at step 5: the socket path. An answer at step 5 and no entry at the polls: unconfirmed, never inference. An answer at step 5, confirmed, and no entry in the stop step: kept. No entry at step 5 and a socket that appears before the stop: the stop is decided on the inference body;
    - with `:gateway_routes_enabled` false nothing of this change runs: no socket is asked and no step is requested;
    - an answer with 2,100 routes is confirmed well inside the deadline.
- [ ] C6 The real binary without `RUNTIME_DIRECTORY` (how an older gateway looks from outside): a publication is confirmed by the marker (`--include gateway_binary`).
- [ ] C7 `Registry.set_domain/2` inside the registry process, and `Domains.set_domain/3` and `remove_domain/2` on it (D15). Test: the four guest fields of a row survive setting and removing a domain.

## Documents

- [ ] O1 ADR `docs/decisions/0025`, "the controller asks the running gateway": the socket and its rules for operations, who is believed (D16), and the one decision point for a stop (D14).
- [ ] O2 `CLAUDE.md` and `docs/runbooks/application-releases.md`: the socket, `mjolnir-gateway serving`, the setting and its three values, the control group file the controller reads, that `applied-config` is still written but no longer what the controller reads first, and the gateway rollback as the five lines of the rollout with the reason for their order.

## Rollout (design, section Rollout)

- [ ] R0 Check and record preconditions P1 and P2. Save the gateway binary, unit, `gateway.toml` and `gateway.d`; record what every public host serves.
- [ ] ASK: R1 The owner confirms and runs the gateway deploy (`deploy.sh --gateway`), which restarts the public gateway. The checks of rollout step 1 pass.
- [ ] R2a Rehearsal of the real transition, in a Mjolnir VM with systemd, with both unit files and a copy of the production configuration, the new controller on `auto` throughout: under the new unit a publication is confirmed as `socket`; the rollback of rollout step 1, lines 1 to 5, to the saved binary `899b72c6` (`/var/lib/mjolnir/rollback/gateway-2026-12-29` on the host) and the saved unit ends with a publication confirmed as `inference`; forward again with the deploy's sequence, confirmed as `socket`. Also run the wrong order once (old unit and `daemon-reload` before the stop) and record that the publication is unconfirmed and that line 2 of the rollback cures it.
- [ ] ASK: R2 The owner confirms and runs the controller deploy (`--app-only`, with the call page artifact variables). The checks of rollout step 2 pass.

Filing the node for the removal was task R3 of the first revision. It is done: node `mjolnir-08hs.7` (steer, point 1).

## Not owed by this change

- Deleting `applied-config`, the publication id and the inference path: node `mjolnir-08hs.7` (D12).
- `mjolnir-08hs.4` and `mjolnir-08hs.5`. An offline check that prints parsed endpoints, which node .4 needs before the controller's backend parser can go, belongs in that node's contract.
- A gateway that exits when its publisher task ends, and anything that stops a kept VM later. Both are named in the design under "Not fixed here" and left to the orchestrator.
- The two test follow-ups recorded on `mjolnir-n3w1`. Close `mjolnir-n3w1` for its main point when C2 and C5f have landed, and leave the follow-ups on it or move them.
