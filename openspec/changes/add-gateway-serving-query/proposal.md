# add-gateway-serving-query

> **PENDING**

The campaign grant on `mjolnir-08hs` ("ok orchestrate the restructuring", Duke, 2026-12-29) covers this node. The orchestrator sets ACTIVE BUILD when the contract review accepts it. Production deploys stay with the owner (the `ASK` boxes in `tasks.md`).

**Rigor:** architecture (public TLS endpoint, deploy cutover)
**Capability:** gateway-serving-query (new)
**Node:** `mjolnir-08hs.1`

## Why

Before a deploy stops the VM it replaced, the controller must know that the running gateway routes the app's hostname to the new VM and nothing to the old one (the cutover rule, design D8 of `add-gateway-apex-certs`). The gateway's interface is files plus SIGHUP, so the controller cannot ask. It infers the answer from three things: a second run of the gateway binary over the files on disk (`config check --json`), a digest that the gateway writes to the file `applied-config`, and a publication id that the controller writes as a comment into `apps.toml` so that two publications never share a digest. Ten review rounds of the controller found a new gap in that inference each time: a route that another declaration shadows, a file that changes between the check and the reload, a marker that is out of date, an apex missing for one read, a confirmation that arrives after its deadline. The gateway knows the answer exactly. It should give it.

## What

1. The running gateway answers on a local unix socket, read-only, what it serves: every route and alias declaration with hostname, source file and backend, which one is first choice for its hostname, and which reload attempt loaded that table (capability `gateway-serving-query`).
2. The controller confirms a publication by asking. It notes the gateway's reload counter after it has put the route file in place, signals the reload, and accepts only an answer, taken when the gateway is at rest, from a load that the same process began after that.
3. The controller uses an answer only when the kernel says the listener was created by a process of the gateway unit's control group. A second copy of the gateway, or another process at the socket path, is not believed. The unit is kept to one process, and that is checked by a test and at every rollout.
4. The stop of a previous VM is decided in one step of the route reconciler, the one process that starts publications. In that step the controller checks the files on disk for a route to the previous VM, then asks the gateway (or, on the fallback path, reads the marker again), reads the registry, and sends the stop. No publication of the controller can start between the check and the sending. Sending is the decision: before it, every failure keeps the VM; after it, a stop that is not seen to finish is reported as "may still be running" and is never sent again.
5. Setting or removing an app's domain changes the registry row as it is at that moment, and only when the policy allows the requesting actor that action on that row. Today such an edit can write a replaced VM back into the registry after a deploy's last check.
6. When the gateway already serves the routes the controller would write, the controller writes nothing and reloads nothing. This is the part of `mjolnir-n3w1` that the query makes free.
7. The earlier inference stays as a fallback, used only when nothing exists at the socket path, so an older gateway can still be deployed against and each component can be rolled back alone. The gateway keeps writing `applied-config` and the controller keeps writing the publication id until node `mjolnir-08hs.7` (`remove-gateway-route-inference`) deletes both.

How routes are written does not change: the controller writes `gateway.d/apps.toml`, validates it with `config check --replace` and sends SIGHUP.

## What is promised, and what is not

Two reviews of this contract each found races in the controller that exist in production today and that no read-only question to the gateway can close. The claim is therefore bounded (steer, point 9). The design states it in the section "What this change promises", and the spec in the requirements "A stop needs every condition the earlier controller needed" and "The sequences this change closes".

- **Never weaker.** Every condition on which the controller of commit `87eec25f` keeps a previous VM still keeps it. With the setting `off`, and whenever a publication is confirmed by the fallback, these are the same checks on the same kind of evidence. When the gateway is asked, one piece of evidence changes, how the controller knows that the files were applied, and every other condition stands.
- **Closed.** A named list of sequences in which the deployed controller stops a VM that is still routed, each with its test: a later publication already running when the stop is decided; a domain edit that began before the deploy; a route to the previous VM that sits on disk and is loaded by a reload nobody asked for on purpose, such as a certificate install; on the fallback path, a reload after the confirmation; and a domain edit by someone who lost the app in the meantime.
- **Not promised.** That no sequence of events can stop a VM that is still routed. Excluded, and listed with reasons in the design under "Excluded": a route saved by an operator or an outside tool after the stop step has checked the files; a VM adopted before its deploy committed (bead `mjolnir-k9rm`); a stop that was sent and not seen to finish; who wrote the marker on the fallback path, which is today's guarantee; a listener inherited from a dead process whose number the gateway now has; and a kept VM, which nothing stops later (bead `mjolnir-migo`).

## Impact

- Capabilities: ADDED `gateway-serving-query`. `gateway-certs` is unchanged: its rule "stop the previous VM only after the gateway has applied a configuration in which the domain points to the new VM" already says what must be true. This change settles how the controller knows it.
- ADRs: one new ADR, `docs/decisions/0025`, "the controller asks the running gateway".
- Code: `native/mjolnir_gateway/` (new module `serving`, the publisher in `main.rs`, `CheckedHost` in `config.rs`), `systemd/mjolnir-gateway.service` (`RuntimeDirectory`), `lib/mjolnir/gateway/` (new module `Serving`, `Publisher`, the stop step in `RouteReconciler`), `lib/mjolnir/deploy/runtime.ex` (hands the stop to the reconciler), `lib/mjolnir/deploy/registry.ex`, `lib/mjolnir/api/domains.ex` and the two domain routes of `lib/mjolnir/api/router.ex` (the domain edit and its actor), `lib/mjolnir/vm.ex` (stopping the one process that was read), `config/runtime.exs`.
- Other changes: the socket's request names an operation, and the sibling change `add-one-certificate-store` adds a second read-only one. The rules every operation must keep are in design D2.

## User journey & surfaces

Two existing surfaces and one new operator command.

- **Working**: a developer runs `mj deploy` for an app with a custom domain. The deploy output is the same as today. The previous VM stops as soon as the gateway reports the new route, which is typically a fraction of a second after the reload. An operator on the host runs `mjolnir-gateway serving app.example.com` as root and reads which file and backend serve that name, and at which generation.
- **Empty**: an app without a custom domain is deployed. Nothing asks the gateway. The cutover is the immediate one, as today.
- **Failed**: the gateway does not apply the reload (never reloads, refuses the configuration, or stops answering). `mj deploy` prints the existing line that the route is not confirmed, names the previous VM and leaves it running. When the gateway refused the configuration, the controller log names the refused attempt and the kind of refusal, the gateway's journal has the message, and the result arrives when the gateway reports the refusal, not after ten seconds. When two deploys of one app follow each other within one confirmation, the first can keep its previous VM and names it (design D14). When a stop was sent and the VM did not end in time, the output is the same line; the VM may still stop later, and the stop is not sent again.
- **Off**: nothing exists at the socket path (older gateway, or `RUNTIME_DIRECTORY` not set). The controller confirms by the earlier inference and logs that it did. With `MJOLNIR_GATEWAY_SERVING_QUERY=off` it never asks. With `:gateway_routes_enabled` false (dev, tests) nothing in this change runs.

## Out of scope

- Changing how routes are written, or moving route generation into Forge: `mjolnir-l79.6` (DECISION 1 on `mjolnir-08hs`).
- `mjolnir-5lbe`: stays a separate issue (DECISION 1).
- The rest of `mjolnir-n3w1` that is not "no write and no reload when already served": its two test follow-ups and the reply-delivery note stay on that bead. The second one stops mattering for safety here (design D9).
- Deleting `applied-config`, the publication id and the inference code: node `mjolnir-08hs.7`, `remove-gateway-route-inference`, started only after the conditions in design D12.
- Retiring the Elixir config parser (`mjolnir-08hs.4`) and moving the publisher glue out of `main.rs` (`mjolnir-08hs.5`). The design says what each will be able to delete.
- The time that VM enumeration takes inside a publication (review 10, finding 1 of the controller rounds). It is on the writing side.
- Certificates. The generation counts loads of the route configuration. Storing a certificate does not change it. A certificate operation on this socket belongs to `add-one-certificate-store`.
- Everything the design lists under "Excluded": among others an operator's own edit after the stop step's check, a VM adopted before its deploy committed (`mjolnir-k9rm`), stopping a kept VM later (`mjolnir-migo`), and a gateway whose publisher task has died.
