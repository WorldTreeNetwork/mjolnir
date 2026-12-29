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
3. The controller uses an answer only when the kernel says it came from a process of the gateway's service unit. A second copy of the gateway, or another process at the socket path, is not believed.
4. The stop of a previous VM is decided and carried out in one step of the route reconciler, the one process that starts publications, on an answer taken in that step. No publication of the controller can change the table between that answer and the stop. This holds on the fallback path too, where it closes a gap that exists today.
5. Setting or removing an app's domain changes the registry row as it is at that moment. Today such an edit can write a replaced VM back into the registry after a deploy's last check.
6. When the gateway already serves the routes the controller would write, the controller writes nothing and reloads nothing. This is the part of `mjolnir-n3w1` that the query makes free.
7. The earlier inference stays as a fallback, used only when nothing exists at the socket path, so an older gateway can still be deployed against and each component can be rolled back alone. The gateway keeps writing `applied-config` and the controller keeps writing the publication id until node `mjolnir-08hs.7` (`remove-gateway-route-inference`) deletes both.

How routes are written does not change: the controller writes `gateway.d/apps.toml`, validates it with `config check --replace` and sends SIGHUP.

## Impact

- Capabilities: ADDED `gateway-serving-query`. `gateway-certs` is unchanged: its rule "stop the previous VM only after the gateway has applied a configuration in which the domain points to the new VM" already says what must be true. This change settles how the controller knows it.
- ADRs: one new ADR, `docs/decisions/0025`, "the controller asks the running gateway".
- Code: `native/mjolnir_gateway/` (new module `serving`, the publisher in `main.rs`, `CheckedHost` in `config.rs`), `systemd/mjolnir-gateway.service` (`RuntimeDirectory`), `lib/mjolnir/gateway/` (new module `Serving`, `Publisher`, the stop step in `RouteReconciler`), `lib/mjolnir/deploy/runtime.ex` (hands the stop to the reconciler), `lib/mjolnir/deploy/registry.ex` and `lib/mjolnir/api/domains.ex` (the domain edit), `lib/mjolnir/vm.ex` (stopping the one process that was read), `config/runtime.exs`.
- Other changes: the socket's request names an operation, and the sibling change `add-one-certificate-store` adds a second read-only one. The rules every operation must keep are in design D2.

## User journey & surfaces

Two existing surfaces and one new operator command.

- **Working**: a developer runs `mj deploy` for an app with a custom domain. The deploy output is the same as today. The previous VM stops as soon as the gateway reports the new route, which is typically a fraction of a second after the reload. An operator on the host runs `mjolnir-gateway serving app.example.com` as root and reads which file and backend serve that name, and at which generation.
- **Empty**: an app without a custom domain is deployed. Nothing asks the gateway. The cutover is the immediate one, as today.
- **Failed**: the gateway does not apply the reload (never reloads, refuses the configuration, or stops answering). `mj deploy` prints the existing line that the route is not confirmed, names the previous VM and leaves it running. When the gateway refused the configuration, the controller log names the refused attempt and the kind of refusal, the gateway's journal has the message, and the result arrives when the gateway reports the refusal, not after ten seconds. When two deploys of one app follow each other within one confirmation, the first can keep its previous VM and names it (design D14).
- **Off**: nothing exists at the socket path (older gateway, or `RUNTIME_DIRECTORY` not set). The controller confirms by the earlier inference and logs that it did. With `MJOLNIR_GATEWAY_SERVING_QUERY=off` it never asks. With `:gateway_routes_enabled` false (dev, tests) nothing in this change runs.

## Out of scope

- Changing how routes are written, or moving route generation into Forge: `mjolnir-l79.6` (DECISION 1 on `mjolnir-08hs`).
- `mjolnir-5lbe`: stays a separate issue (DECISION 1).
- The rest of `mjolnir-n3w1` that is not "no write and no reload when already served": its two test follow-ups and the reply-delivery note stay on that bead. The second one stops mattering for safety here (design D9).
- Deleting `applied-config`, the publication id and the inference code: node `mjolnir-08hs.7`, `remove-gateway-route-inference`, started only after the conditions in design D12.
- Retiring the Elixir config parser (`mjolnir-08hs.4`) and moving the publisher glue out of `main.rs` (`mjolnir-08hs.5`). The design says what each will be able to delete.
- The time that VM enumeration takes inside a publication (review 10, finding 1 of the controller rounds). It is on the writing side.
- Certificates. The generation counts loads of the route configuration. Storing a certificate does not change it. A certificate operation on this socket belongs to `add-one-certificate-store`.
- An operator's own edit and signal at the moment of a cutover, a gateway whose publisher task has died, and stopping a kept VM later. The design lists them under "Not fixed here".
