# Tasks

A box is work this change owes. `D1` to `D13` are the decisions in [`design.md`](design.md). Cargo output goes to `CARGO_TARGET_DIR=<repo>/native/target` only (FACT 3 on `mjolnir-08hs`). Tests that need Linux, root or a second user run in a Mjolnir VM on the server, not on the host.

## Gateway (`native/mjolnir_gateway/`, `systemd/mjolnir-gateway.service`)

- [ ] G1 `serving` library module: the status (instance, `started`, `finished`, last refusal, prepared `applied`), with a writing half for the publisher and a reading half for the listener; the builder of `applied` from a `LoadedConfig` and its `RouteTable`; `CheckedHost` carries the parsed endpoint (D1, D3, D8). `config check --json` output is byte-for-byte what it was.
- [ ] G2 The publisher raises `started` before `reload_from_disk` reads a file, and ends every attempt, applied or refused, in the one critical section of D3. **This is the test of spike q1. If it cannot be made to pass, stop and report.** Test: hold a reload after it has read the files (`reload:built`); write a new configuration; read the counter; send SIGHUP; release. No answer with a generation at or below that counter shows the new route, and the first answer with a generation above it does. Repeat with the live table already equal to the new file's content (the A to B to A case of the spike): the answers show the wanted route at a generation at or below the counter, then the route of the file in between, then the wanted route at a generation above the counter.
- [ ] G3 The listener: path from `RUNTIME_DIRECTORY` or `MJOLNIR_GATEWAY_SERVING_SOCKET`, none when neither is set; mode 0600; bound after the listeners and before the issuer; a stale file replaced and a live one left alone; peer rule; one request, one answer; the limits of D2 and D5 (D4, D5).
- [ ] G4 `mjolnir-gateway serving [HOST] [--socket PATH]` (D8).
- [ ] G5 Unit file: `RuntimeDirectory=mjolnir-gateway`, `RuntimeDirectoryMode=0750`.
- [ ] G6 Tests, each of which fails without the behaviour it names:
  - a burst of forty signals with a sampler: in every answer the digest and the hosts belong to the same configuration, the generation never goes down, and `finished` is `started` or one less;
  - a refused reload, by a bad file and by a missing file: generation, digest and table as before, `finished` advanced, `rejected` names that attempt with a reason, and the old route still answers;
  - a reload of unchanged files: new generation, same digest;
  - a restart: another instance, generation 0;
  - what is reported is what is served: for a route, a second declaration of the same name, an alias behind a route, a lone alias and a unix route, `serving` agrees with where a real request for that name goes;
  - `host`: the class equals the word `config classify` prints, for a local route, an alias, an Iroh fallthrough name, a parked name, a rejected name and a name under a nested apex;
  - an address written as IPv4-mapped IPv6 is reported as dotted IPv4, and a scoped address carries `scope`;
  - a request of 513 bytes, a client that sends nothing, and a client that never reads are each dropped inside their limit; while they hang, proxied requests are answered and a SIGHUP is applied;
  - two hundred connections opened at once: at most four are held, the others are closed, proxied requests are answered;
  - a peer with another user id gets no byte (needs root and a second user; runs in the VM), and the rule itself as a unit test;
  - an unknown `op`, a body that is not JSON, and `v: 2` get their error and change nothing;
  - no `RUNTIME_DIRECTORY`, a missing directory, and a path that is a directory: the gateway starts and serves, and logs it once;
  - a second gateway that cannot bind its ports leaves the first one's socket in place and answering;
  - the seven `t05_marker_*` tests pass unchanged: the previous controller still works against this gateway.

## Controller (`lib/mjolnir/gateway/`, `lib/mjolnir/deploy/runtime.ex`, `config/`, `test/`)

- [ ] C1 `Mjolnir.Gateway.Serving`: `fetch/1` with the limits and the whole-answer checks of D7, `:absent` only for a path that does not exist; the setting `:gateway_serving_query` and the socket path in `config/runtime.exs` (D7, D11).
- [ ] C2 `Publisher`: steps 2, 5 and the socket branch of step 7 of D6, the names left out judged on the gateway's answer, and one log line per publication saying how it was confirmed or why not (D6, D10, D11).
- [ ] C3 `Deploy.Runtime`: the second question at the stop (D9). The inference branch is the present code.
- [ ] C4 Acceptance. The cutover tests of `add-gateway-apex-certs` (`test/mjolnir/gateway/cutover_test.exs`, `controller_certs_test.exs`) run twice with the same expectations: on the inference path, and with confirmation taken from the socket, both driven by one simulated gateway behind the `:serving`, `:check`, `:reload` and `:read_applied` seams.
- [ ] C5 Tests that are new, each of which fails without the behaviour it names:
  - a deploy against a gateway that never reloads does not stop the previous VM, and names it; once with the simulated gateway and once with the real binary and a reload that sends no signal;
  - the live table already shows the wanted route from an older load while a held reload carries the file in between: not confirmed until an attempt above the noted counter has finished (real binary, `--include gateway_binary`). An implementation that judges content only, or that reads the counter before the rename, fails this test;
  - a reload refused after the rename: unconfirmed within two poll intervals, not at the deadline, with the gateway's reason in the log, and the previous VM kept;
  - the gateway restarts during the wait: confirmed on the new instance when its table has the route, unconfirmed when it has not;
  - the socket answers in step 5 and then goes silent: unconfirmed at the deadline, and the marker and the fresh check are never read;
  - the three settings: a missing socket under `auto` uses the inference and logs a warning, under `required` is unconfirmed with the inference never called, and `off` never asks the socket;
  - a socket that exists and refuses, times out, or answers with an error is unconfirmed under `auto`, with the inference never called;
  - answers that must count as no answer: another `v`, a missing field, a route with neither `tcp` nor `unix`, a generation above `finished`, two serving declarations for one name, a body over 8 MiB, truncated JSON;
  - at the stop: a declaration on the previous VM's address that appears after the confirmation keeps the VM; an answer from the same instance with a lower generation keeps it; no answer keeps it; an answer from another instance that satisfies the rule stops it;
  - a confirmation delivered to the deploy after the publication's deadline does not stop the VM unless the answer taken at the stop allows it;
  - an app left out for good: two retries in a row write nothing (same inode, same bytes) and call reload zero times; the same with a reload in flight, with a file that differs, and with a live table that lacks one generated route each take the normal path;
  - an unchanged publication confirms a waiting deploy, which then stops the previous VM on its own answer;
  - an answer with 2,100 routes is confirmed well inside the deadline.
- [ ] C6 The real binary without `RUNTIME_DIRECTORY` (how an older gateway looks from outside): a publication is confirmed by the marker (`--include gateway_binary`).

## Documents

- [ ] O1 ADR "the controller asks the running gateway" in `docs/decisions/` (number from the orchestrator).
- [ ] O2 `CLAUDE.md` and `docs/runbooks/application-releases.md`: the socket, `mjolnir-gateway serving`, the setting and its three values, and that `applied-config` is still written but no longer what the controller reads first.

## Rollout (design, section Rollout)

- [ ] R0 Save the gateway binary, unit, `gateway.toml` and `gateway.d`; record what every public host serves.
- [ ] ASK: R1 The owner confirms and runs the gateway deploy (`deploy.sh --gateway`), which restarts the public gateway. The checks of rollout step 1 pass.
- [ ] R2a Rehearsal in a Mjolnir VM: the new controller confirms a publication by inference against the saved binary `899b72c6` (`/var/lib/mjolnir/rollback/gateway-2026-12-29` on the host), and by the socket against the new one.
- [ ] ASK: R2 The owner confirms and runs the controller deploy (`--app-only`, with the call page artifact variables). The checks of rollout step 2 pass.
- [ ] R3 The node for `remove-gateway-route-inference` is filed under `mjolnir-08hs` with the conditions of D12 as its entry gate. Watching for one controller release belongs to that node, not to this change.

## Not owed by this change

- Deleting `applied-config`, the publication id and the inference path: `remove-gateway-route-inference` (D12).
- `mjolnir-08hs.4` and `mjolnir-08hs.5`.
- The two test follow-ups recorded on `mjolnir-n3w1`. Close `mjolnir-n3w1` for its main point when C2 and the "left out for good" test have landed, and leave the follow-ups on it or move them.
