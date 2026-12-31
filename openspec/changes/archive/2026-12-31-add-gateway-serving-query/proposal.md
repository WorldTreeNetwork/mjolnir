# add-gateway-serving-query

> **ACTIVE BUILD, FOLDED 2026-12-31** into living spec [`gateway-serving-query`](../../../specs/gateway-serving-query/spec.md); archived here.
>
> Fold reconciliation. The text below is the original proposal. Live on production since 2026-12-29: gateway and controller from `980bce60`, setting `auto`. The test redeploy of rollout step 2 was made on 2026-12-31 (`identikey-website`, confirmed by socket, previous VM stopped). A VM kept because a reload was made to fail was not tried on production.

The campaign grant on `mjolnir-08hs` ("ok orchestrate the restructuring", Duke, 2026-12-29) covers this node. The contract review accepted it in round 5 (`reviews/2026-12-29-advise-5.md`), and the orchestrator set ACTIVE BUILD on 2026-12-29. The owner granted production deploys for this epic on 2026-12-29 ("deploy each change once it's accepted & tested"); the `ASK` boxes in `tasks.md` are answered by that grant.

**Rigor:** architecture (public TLS endpoint, deploy cutover)
**Capability:** gateway-serving-query (new)
**Node:** `mjolnir-08hs.1`

## Why

Before a deploy stops the VM it replaced, the controller must know that the running gateway routes the app's hostname to the new VM and nothing to the old one (the cutover rule, design D8 of `add-gateway-apex-certs`). The gateway's interface is files plus SIGHUP, so the controller cannot ask. It infers the answer from three things: a second run of the gateway binary over the files on disk (`config check --json`), a digest that the gateway writes to the file `applied-config`, and a publication id that the controller writes as a comment into `apps.toml` so that two publications never share a digest. Ten review rounds of the controller found a new gap in that inference each time: a route that another declaration shadows, a file that changes between the check and the reload, a marker that is out of date, an apex missing for one read, a confirmation that arrives after its deadline. The gateway knows the answer exactly. It should give it. This change makes it give the answer, and uses it for the two facts that need no change to how a stop is decided: that the gateway has applied the files, and what is live at the moment of the stop.

## What

After its third review this change was returned to its goal (steer, points 16 to 19). It does five things.

1. The running gateway answers on a local unix socket, read-only, what it serves: every route and alias declaration with hostname, source file and backend, which one is first choice for its hostname, the digest of the files it loaded, and which reload attempt loaded them (capability `gateway-serving-query`).
2. The controller has one client for that socket. It uses an answer only when the kernel says the listener was created by a process of the gateway unit's control group, checks the answer whole, and asks its questions inside a bounded process. What that identity proves and where it ends is design D16.
3. A publication is confirmed with the gateway's answer in place of the marker file. The controller notes the gateway's reload counter after it has put the route file in place, signals the reload, and waits for an answer at rest from a load that the same process began after that. It then compares that answer's digest with the digest of a fresh `config check`, exactly as it compares the marker today. The body it hands to the deploy is still the body of that check.
4. One veto. Just before the deploy sends the stop of a previous VM, and only when its publication was confirmed by the gateway, it asks once more. The stop goes ahead only if the gateway, at rest, serves the domain at the new VM and routes nothing to the previous VM's address. Anything else keeps the VM, with the existing pending result. The veto replaces no existing condition, and it is not an exclusion: the answer can be superseded right after the instant it describes.
5. When the gateway already serves the routes the controller would write, and a `config check` run after its answer has the digest the gateway loaded (design D10), the controller writes nothing and reloads nothing. This is the part of `mjolnir-n3w1` that the query makes free. It applies under the settings `auto` and `required`, not under `off`.

The earlier inference stays as the fallback for confirming a publication that has written its file: under `auto` when nothing exists at the socket path at that moment, and always when the setting is `off`. Under `auto` such a pass may already have asked the socket once, to see whether anything had to be written. So an older gateway can still be deployed against, and each component can be rolled back alone. The gateway keeps writing `applied-config` and the controller keeps writing the publication id.

What does not change: how routes are written (the controller writes `gateway.d/apps.toml`, validates it with `config check --replace` and sends SIGHUP), and the stop of a previous VM. The stop stays in the deploy's process, under the same lock, with every condition of the controller of commit `87eec25f` evaluated by the same code on the same input. The registry and the domain API are not touched.

## What is promised, and what is not

The design states the claim in the section "What this change promises", and the spec in the requirements "A stop needs every condition the earlier controller needed" and "One more look before the stop can only keep the VM".

- **Never weaker, by construction.** Every condition on which the controller of `87eec25f` sends a stop is still evaluated, unchanged; the design lists each with its file and lines. One term changes its source: the digest the gateway says it applied is read from the gateway process and not from a file. One condition is added, the veto. With the setting `off`, and whenever a publication is confirmed by the fallback, nothing differs.
- **Closed by the socket.** Six sequences, each with its test: a marker that is late or missing; a marker that does not describe the live table; a live table loaded before the rename; a refused reload, reported at once; a reload that changed the live table, or is in flight, between the confirmation and the stop (the veto); and a pass that would change nothing.
- **Not promised.** That no sequence of events can stop a VM that is still routed. The design lists what is excluded under "Excluded", each with its owner. Owned by `mjolnir-08hs.9` (`add-serialised-vm-stop`, a provisional draft split out of this change): anything that changes after the veto's answer, a later publication that supersedes the evidence, a stale domain edit and its authorisation, a certificate install that writes an older base file back, and a stop that times out and takes effect later. Owned elsewhere: a VM adopted before its deploy committed (`mjolnir-k9rm`), a kept VM that nothing stops later (`mjolnir-migo`), who wrote the marker on the fallback path (`mjolnir-08hs.7`).

## Impact

- Capabilities: ADDED `gateway-serving-query`. `gateway-certs` is unchanged: its rule "stop the previous VM only after the gateway has applied a configuration in which the domain points to the new VM" already says what must be true. This change settles how the controller knows it.
- ADRs: one new ADR, `docs/decisions/0025`, "the controller asks the running gateway".
- Code: `native/mjolnir_gateway/` (new module `serving`, the publisher in `main.rs`, `CheckedHost` in `config.rs`), `systemd/mjolnir-gateway.service` (`RuntimeDirectory`), `lib/mjolnir/gateway/` (new module `Serving`; `Publisher`; the result patterns of `RouteReconciler`), `lib/mjolnir/deploy/runtime.ex` (the veto inside the existing decision, and the result pattern), `config/runtime.exs`. Not touched: `lib/mjolnir/vm.ex`, `lib/mjolnir/deploy/vm_lock.ex`, `lib/mjolnir/deploy/registry.ex`, `lib/mjolnir/api/domains.ex`.
- Other changes: the socket's request names an operation, and the sibling change `add-one-certificate-store` adds a second read-only one. The rules every operation must keep are in design D2.

## User journey & surfaces

Two existing surfaces and one new operator command.

- **Working**: a developer runs `mj deploy` for an app with a custom domain. The deploy output is the same as today. An operator on the host runs `mjolnir-gateway serving app.example.com` as root and reads which file and backend serve that name, and at which generation.
- **Empty**: an app without a custom domain is deployed. The deploy does not wait for a route and stops the previous VM at once, as today. A render still runs in the background afterwards, and it asks the gateway like any other.
- **Failed**: the gateway does not apply the reload (never reloads, refuses the configuration, or stops answering). `mj deploy` prints the existing line that the route is not confirmed, names the previous VM and leaves it running. When the gateway refused the configuration, the controller log names the refused attempt and the kind of refusal, the gateway's journal has the message, and the result arrives when the gateway reports the refusal, not after ten seconds. When the veto keeps a VM (the gateway was reloading, had restarted, did not answer, or routes something to the previous VM), the output is that same line, and the controller log has the reason as one word.
- **Off**: nothing exists at the socket path (older gateway, or `RUNTIME_DIRECTORY` not set): the controller confirms by the earlier inference and logs that it did. With `MJOLNIR_GATEWAY_SERVING_QUERY=off` it uses the inference always and never asks, for a publication or before a stop. A socket that exists and does not answer, or an answer that is too large for the client's budgets, is not "off": publications are then unconfirmed and VMs kept until the setting is changed (design D7, D11). With `:gateway_routes_enabled` false (dev, tests) nothing in this change runs.

## Out of scope

- Rebuilding or moving the stop of a previous VM, and the domain edit: `add-serialised-vm-stop` (`mjolnir-08hs.9`), a provisional draft.
- Judging the conditions of a stop on the gateway's typed answer in place of a `config check` body. Earlier revisions of this change did; three reviews sent it back. Until some change does, the fresh check after a reload and the controller's backend parser stay (design D12). Owner: node `mjolnir-08hs.4` (steer, point 21).
- Changing how routes are written, or moving route generation into Forge: `mjolnir-l79.6` (DECISION 1 on `mjolnir-08hs`).
- `mjolnir-5lbe`: stays a separate issue (DECISION 1).
- The rest of `mjolnir-n3w1` that is not "no write and no reload when already served": its two test follow-ups and the reply-delivery note stay on that bead.
- Deleting `applied-config` and the marker branch: node `mjolnir-08hs.7`, `remove-gateway-route-inference`, started only after the conditions in design D12.
- Retiring the Elixir config parser (`mjolnir-08hs.4`) and moving the publisher glue out of `main.rs` (`mjolnir-08hs.5`).
- The time that VM enumeration takes inside a publication (review 10, finding 1 of the controller rounds). It is on the writing side.
- Certificates. The generation counts loads of the route configuration. Storing a certificate does not change it. A certificate operation on this socket belongs to `add-one-certificate-store`.
- Everything else the design lists under "Excluded".
