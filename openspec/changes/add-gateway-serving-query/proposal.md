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
2. The controller confirms a publication by asking. It notes the gateway's reload counter after it has put the route file in place, signals the reload, and accepts only an answer from a load that began after that.
3. A deploy stops the previous VM on an answer taken at the moment of the stop, not on one carried from the publication.
4. When the gateway already serves the routes the controller would write, the controller writes nothing and reloads nothing. This is the part of `mjolnir-n3w1` that the query makes free.
5. The earlier inference stays as a fallback, used only when the socket does not exist, so an older gateway can still be deployed against and each component can be rolled back alone. The gateway keeps writing `applied-config` and the controller keeps writing the publication id until the later change `remove-gateway-route-inference` deletes both.

How routes are written does not change: the controller writes `gateway.d/apps.toml`, validates it with `config check --replace` and sends SIGHUP.

## Impact

- Capabilities: ADDED `gateway-serving-query`. `gateway-certs` is unchanged: its rule "stop the previous VM only after the gateway has applied a configuration in which the domain points to the new VM" already says what must be true. This change settles how the controller knows it.
- ADRs: one new ADR, "the controller asks the running gateway" (next free number in `docs/decisions/`; lane B of the same campaign may take a number at the same time, so the orchestrator assigns it).
- Code: `native/mjolnir_gateway/` (new module `serving`, the publisher in `main.rs`, `CheckedHost` in `config.rs`), `systemd/mjolnir-gateway.service` (`RuntimeDirectory`), `lib/mjolnir/gateway/` (new module `Serving`, `Publisher`), `lib/mjolnir/deploy/runtime.ex` (the stop decision), `config/runtime.exs`.

## User journey & surfaces

Two existing surfaces and one new operator command.

- **Working**: a developer runs `mj deploy` for an app with a custom domain. The deploy output is the same as today. The previous VM stops as soon as the gateway reports the new route, which is typically a fraction of a second after the reload. An operator on the host runs `mjolnir-gateway serving app.example.com` as root and reads which file and backend serve that name, and at which generation.
- **Empty**: an app without a custom domain is deployed. Nothing asks the gateway. The cutover is the immediate one, as today.
- **Failed**: the gateway does not apply the reload (never reloads, refuses the configuration, or stops answering). `mj deploy` prints the existing line that the route is not confirmed, names the previous VM and leaves it running. When the gateway refused the configuration, the controller log carries the gateway's own reason, and the result arrives when the gateway reports the refusal, not after ten seconds.
- **Off**: the socket does not exist (older gateway, or `RUNTIME_DIRECTORY` not set). The controller confirms by the earlier inference and logs that it did. With `MJOLNIR_GATEWAY_SERVING_QUERY=off` it never asks. With `:gateway_routes_enabled` false (dev, tests) nothing in this change runs.

## Out of scope

- Changing how routes are written, or moving route generation into Forge: `mjolnir-l79.6` (DECISION 1 on `mjolnir-08hs`).
- `mjolnir-5lbe`: stays a separate issue (DECISION 1).
- The rest of `mjolnir-n3w1` that is not "no write and no reload when already served": its two test follow-ups and the reply-delivery note stay on that bead. The second one stops mattering for safety here (design D9).
- Deleting `applied-config`, the publication id and the inference code: the later change `remove-gateway-route-inference`, to be filed under `mjolnir-08hs` and started only after the conditions in design D12.
- Retiring the Elixir config parser (`mjolnir-08hs.4`) and moving the publisher glue out of `main.rs` (`mjolnir-08hs.5`). The design says what each will be able to delete.
- The time that VM enumeration takes inside a publication (review 10, finding 1 of the controller rounds). It is on the writing side.
- Certificates. The generation counts loads of the route configuration. Storing a certificate does not change it.
