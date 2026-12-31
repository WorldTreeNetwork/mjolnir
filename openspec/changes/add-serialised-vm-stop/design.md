# Design

First text, 2026-12-31, written against `main` at `e92854c9`. It replaces the provisional draft (D14 and D15 of `add-gateway-serving-query` at `47784ee3`). Every rule is stated here once; [`proposal.md`](proposal.md), [`tasks.md`](tasks.md) and the [spec delta](specs/serialised-vm-stop/spec.md) cite decisions by number.

Words used below. **A** is the previous VM of a deploy, **B** the new one. **The decision** is everything from taking A's lock to sending the stop. **Fact n** is a numbered fact of the proposal. `SQ` is `add-gateway-serving-query`, `RP` is `remove-elixir-gateway-parser`. Line numbers are those of `e92854c9`.

Six forks are open. They are listed under "Forks" at the end, each with its options and a recommendation. The text is written on the recommended option of each and says where another option would change it.

## D1. The stop stays where it is decided today, and the reconciler is not touched

The draft moved the decision into `RouteReconciler`, so that no publication could start between the last look at the gateway and the stop. This design does not. The decision stays in the deploy, under A's lock, on the deploy's own publication, as the pending requirement of `RP` says. Two reasons.

**A later publication cannot route to A by itself.** Every route the controller publishes is built from a registry row or from a configured extra domain (`gateway/routes.ex:90–111`, Fact 3). So a publication after B's confirmation can point a name at A only when a row or an extra names A. Extras that name A are found when A is displaced and keep it for good (`deploy/registry.ex:256–290`, `deploy/runtime.ex:606–607`). A row that names A afterwards is a registry write, every such write raises A's count inside the registry process (`registry.ex:153–154`, `249–252`), and the count is read last (`runtime.ex:611–619`). What remains is a write that lands after the count read, or that names A without having read the row as it is. Those are the domain edit (D2) and one case left out (D9, bead `mjolnir-k9rm`). Adoption holds A's lock for its read and write (`api/adopt.ex:48–71`), and the decision holds the same lock to its end (D3).

The first review's schedule for this race was: B replaced A, C then replaced B, and C's swap happens after B's last question and before B's stop of A (`SQ` review 1, item 1; the draft's S1). In it the name is served at C and nothing names A. Stopping A there is the wanted result. (When C is already served at the veto's question, the veto keeps A, as on `main`; that kept VM is limit 2 of D9.) No schedule was found on `main` in which a later publication of the controller alone makes a stop wrong (Fact 4).

**Moving the decision is what three reviews failed on.** Three of the five must-fix items of `SQ` review 3 exist only because the stop was moved (DECISION 14 on `mjolnir-08hs`): whose confirmation path governs a delayed stop (item 3), the state read taken before queueing (item 1, second half), and a reconciler held by unbounded work (item 4). None of them arises here: a deploy decides on its own publication, the state is read under the lock, and slow work is cut off by D5 without holding publications.

So `lib/mjolnir/gateway/route_reconciler.ex` and `lib/mjolnir/gateway/publisher.ex` are not edited by this change.

*Not chosen: the stop as a step of the reconciler* (the draft). It adds a waiting set, expiries, a second owner of the VM lock and up to 16 s without publications per stop, to exclude a sequence that does no harm.
*Not chosen: keep A whenever a publication is in flight at the decision.* A deploy's own VM events ask for a render, so nearly every deploy would keep its previous VM (the draft said so too).

## D2. A domain edit changes the row as it is, for whoever may change it then

This is the draft's D15, which `SQ` review 3 found sound, with that review's four conditions written in.

**The race on `main` (reachable).** A domain edit runs in the API request's process. It reads the app's row (`api/domains.ex:86`, `130`), and later writes a complete row built from seven fields of what it read, the VM id among them (`domains.ex:88–89`, `131–132`, `260–271`), through `Registry.put/2`. It takes no lock. The router authorises against a row it read still earlier and discards (`api/authz.ex:117–135`, `api/router.ex:1722–1725`, `1770–1771`).

1. The edit reads the row, which names A.
2. A deploy writes the row with B. A is displaced with count *n*.
3. The publication is confirmed, the deploy takes A's lock, reads A's state, asks the veto, reads A's count: still *n*. It stops A.
4. The edit writes its row. The row names A again, and A's count rises too late. The next render finds A not running and publishes no route for the name. B runs, named by nothing.

With an operator's forced adoption between the authorisation and step 4 (`api/adopt.ex:57–66`), the former owner's edit is applied to a row that is no longer theirs.

**The rule.** The registry gains one operation, `Registry.set_domain(app, domain_or_nil, action, actor)`. It runs inside the registry process, in this order:

1. `action` is `:set_domain` with a non-empty domain, or `:remove_domain` with `nil`. Anything else is refused by the function head.
2. The row as it is at that moment. No row: `{:error, :not_found}`, for the operator too. No row is created.
3. `Mjolnir.Policy.App.authorize(action, actor, row)` (`policy/app.ex:51–76`), the function the router used. `:error` gives `{:error, :not_found}`.
4. The new row is the current row with `custom_domain` and `updated_at` replaced. Every other field stays, the VM id, the URL and the four guest fields among them.
5. The file is written and renamed. Only then the table is changed and the count of the VM the row names is raised. A failed write leaves table and count as they were and returns the error.

`Domains.set_domain/3` and `Domains.remove_domain/2` take the actor in their options (`:actor`, required) and call this in place of their read and write. Their validation, its order and their other errors do not change; the row they read first serves only to answer `not_found` early. The router passes `%{user_id: conn.assigns[:user_id]}`, the value it authorised (`authz.ex:118`). These are the only two callers (Fact 6). The API answers a `not_found` from the registry with the 404 it gives today (`router.ex:1729–1730`, `1775–1776`), whose body is the one of a refused authorisation (`authz.ex:196–201`).

So a domain edit never writes a VM id it read earlier, and never changes a row its caller may not change at that moment. After the edit, the scenario above ends with the row naming B and A stopped.

Two things this repairs on the way. `Registry.put/2` takes every field it is not given as empty (`registry.ex:217–231`), so today a domain edit erases `guest_kind`, `guest_pin`, `image_digest` and `image_path` of the app. And the URL of a microkernel app stays the one of its deploy, as today (`registry.ex:236–247`).

*Not chosen: a version on the row.* Every caller would need a retry, and the edit has no reason to carry a row.
*Not chosen: the VM lock in the edit.* The edit would have to read the row to learn which VM, which is the race again.

## D3. The order of the decision

The deploy's steps before the decision are those of `main` and stay in the deploy's process: the publication's result, the new VM's address, the name served alone at B in the publication's check, nothing displaced, and `named` (`runtime.ex:559–607`). One line is added: before it asks for the publication (`runtime.ex:560`), the deploy notes the base-file activity (D6).

The decision then runs in one process, **the stop worker**, which the deploy starts for this one decision and which does nothing else. Its home is a new module, `Mjolnir.Deploy.Stop`. In this order:

1. Take A's lock (`Mjolnir.Deploy.VmLock.transact/2`, unchanged). The worker holds it until it exits.
2. Resolve A's registered process once. Read the state from that process. It must be `running` with a normalised address, and that process must still be the registered one. *(as `vm.ex:506–516`)*
3. In the body of the publication's check: the name served alone at B, and no route that points to A's address. *(as `runtime.ex:616–617`, `748–753`)*
4. Read the clock: *t_e*. Ask the veto. *(as `runtime.ex:632–680`: only for a `socket` or `unchanged` confirmation, not under `off`)*
5. The base-file activity equals the note, and the note shows none in flight (D6).
6. A's registry count and epoch equal those of the displacement. *(as `runtime.ex:732–746`; read last among the evidence, as the living requirement says)*
7. A's registered process is still the one of step 2. *(as `vm.ex:518`)*
8. Read the clock: *t_c*. It must be before the send limit, and less than the evidence window after *t_e* (D5).
9. Tell the deploy `dispatching`. Then send the stop request to that one process, with the expiry *t_c* plus the accept window (D4).
10. Wait for the VM's answer and for its end (D4, D5), and report.

A failed condition ends the worker with `kept` and the word of D7; nothing was sent. Steps 2, 3, 4, 6 and 7 are the conditions of `main` in the order of `main`. Steps 5 and 8 are new and can only keep. Step 9 replaces `GenServer.stop/3`. The worker never calls `Mjolnir.VM.stop/1`, whose fallback kills the hypervisor by id (`vm.ex:469–495`).

**The single place where "send the stop" is decided** is step 9 of the stop worker. While deciding it holds A's lock and nothing else: not the base-file lock, not the reconciler. What bounds it in time is D5.

The immediate cutover of an app without a routed domain (`runtime.ex:510–513`, `874–895`) is not touched.

## D4. A stop request expires in the VM

**The race on `main` (reachable).** `VM.stop_if/2` sends the stop with `GenServer.stop(pid, :normal, timeout)` (`vm.ex:519`). When A's process is busy in a long call, for example a snapshot (`vm.ex:2084`), the wait ends after ten seconds with an exit, which is caught and reported as `not_confirmed` (`vm.ex:524–526`); the deploy reports A as kept (`runtime.ex:622–625`). The termination request is still in A's mailbox. A stops when its process is free again, at any later time, on evidence of any age, after the lock has gone and after an operator may have adopted A back.

**The rule.** The worker sends a call `{:stop_by, expiry}`, where `expiry` is a reading of the node's monotonic clock in milliseconds. `Mjolnir.VM` handles it as an ordinary call, in mailbox order:

- its own clock reads at most `expiry`, and its state is `running`: it answers `:accepted` and stops with reason `:normal`, through the `terminate/2` every stop takes today;
- otherwise it answers `{:refused, :expired}` or `{:refused, :not_running}` and goes on.

A request taken from the mailbox after its expiry does nothing. So this request can begin to stop A only until the expiry, which D5 puts at most 17 s after the worker started and at most 5 s after the evidence. That is the whole claim. It does not say the deploy always learns which of the two happened (D7, `unknown`).

The worker monitors A's process before it sends, sends once, and never sends a second request. It waits for an answer until one second after the expiry. After `:accepted` it waits for the end of the process for `:vm_stop_timeout_ms` (10 s, the wait of today).

`VM.stop_if/2` has no other caller in `lib` (Fact 8) and leaves with its last caller. `Mjolnir.VM.stop/1` and `mj kill` are not changed.

FORK 2 is whether to take this rule at all.

## D5. One deadline

On `main` nothing bounds the decision: `:global.trans/3` retries without limit (`deploy/vm_lock.ex:10–13`), and OTP's lock primitive waits without limit even for one attempt (`SQ` review 3, item 4). The state read may take 10 s, the count read 5 s, the wait for the stop 10 s.

The numbers, each an application setting so that tests can shorten them:

| Name | Default | Meaning |
|---|---|---|
| `:stop_decide_ms` | 15 000 | from the worker's start *t0* to the **send limit** *t0* + 15 s |
| `:stop_evidence_ms` | 3 000 | the **evidence window**: *t_c* − *t_e* must be less |
| `:stop_accept_ms` | 2 000 | the **accept window**: the expiry is *t_c* + 2 s |
| `:vm_stop_timeout_ms` | 10 000 | the wait for A's end after `:accepted` (existing) |

**Who owns what.** The worker owns the lock, the evidence and the send. The deploy owns the deadline. The deploy monitors the worker and waits for its report until the **end**: send limit + accept window + 1 s + `:vm_stop_timeout_ms` + 1 s, 29 s with the defaults. At the end, or when the worker dies, the deploy kills the worker, waits for its `DOWN`, and then looks once in its own mailbox for `dispatching`. Not found: `kept`, word `deadline` (or `internal` for a worker that died by itself). Found: `unknown`. The `DOWN` of a process arrives after every message it sent to the same receiver, so this look is exact. `dispatching` is sent before the request, so a worker that died between the two gives `unknown` with nothing sent, which errs to the safe side.

**How late work is kept from sending.** Step 8 makes one clock reading serve twice: the send is allowed only before the send limit, and the expiry is computed from that same reading. A worker that stalls anywhere before step 8 fails step 8. A worker that stalls between step 8 and the send delivers a request that has expired. A killed worker sends nothing. So no stall of any primitive, the lock, a file read or a call, can make A begin to stop after send limit + accept window.

**Cleanup.** The lock belongs to the worker's process and goes when that process ends or is killed (OTP releases the locks of a dead holder; the test of D11 asserts it, it is not taken on trust). Every sub-step keeps its own timeout of today, cut to what is left before the send limit.

The deploy's wait for its publication (up to 45 s, `route_reconciler.ex:76`) is before all this and unchanged.

## D6. A base-file edit in flight keeps the VM

**The race on `main` (reachable).** A certificate install runs in the process of the API request or of the nightly renewal. Under the base-file lock it reads the whole `gateway.toml` (`gateway/certs.ex:120`, `366`), does its work, and writes its edited copy back (`certs.ex:389`, `428–441`); the reload follows outside the lock (`certs.ex:127`, `720–722`). Neither the route worker nor the stop looks at that lock (`gateway/base_file.ex:11–14`).

1. Someone outside the controller saves a `[[route]]` from name J to A's address in the base file, without a reload.
2. An install reads the base file, with J in it.
3. The same someone removes J from the base file.
4. A deploy displaces A. Its publication's check reads the disk: no J. It is confirmed. The veto finds the live table clean. A is stopped.
5. The install writes its copy, with J, and reloads. J is routed to a stopped VM.

Steps 1 and 3 need a person who edits the base file twice within the seconds of one install. The writer of step 5 is the controller, which is why this is not under the campaign's exclusion of files saved by others.

**The rule.** `BaseFile.transact/1` counts. Two counters, `began` and `finished`, live in one `:atomics` reference that `Mjolnir.Application` creates before it starts any child. Once `transact/1` holds the lock it sets `finished` to `began` (a holder that was killed left them apart, and under the lock nobody else is in flight), adds one to `began`, runs the function, and on every way out sets `finished` to `began`. `BaseFile.activity/0` returns `{began, finished}`, or `:unknown` when the reference does not exist.

The deploy notes the activity before it asks for its publication (D3). Step 5 of the decision passes only when the note is a pair of equal numbers and the activity read now is the same pair. `:unknown` keeps.

**Why this is enough.** The publication's check reads the disk after the note. Take any base-file edit of the controller:

- it began before the note and had not finished: the note's numbers differ. Kept.
- it began after the note and before step 5: `began` has moved. Kept.
- it finished before the note: its write is on disk before the check, so J is in the check's body and step 3 keeps, or J is already live and the veto keeps.
- it begins after step 5: it reads the disk after the check. What it writes back has J only if somebody saved J after the check, which is the campaign's standing exclusion (D9).

The cost is a kept VM whenever a deploy's cutover overlaps any base-file edit: an install, a renewal that has blocks to renew, or one of the three other edits (`certs.ex:190`, `227`, `264`). The rule holds on every confirmation path and under every value of the serving setting.

`lib/mjolnir/gateway/certs.ex` is not edited. When node `mjolnir-08hs.8` removes the `[[cert]]` editor, the counter stays correct for the edits that remain.

FORK 1 is the choice of this mechanism.

## D7. Three results, and what the deployer and the journal are told

The cutover of an app with a routed domain ends in exactly one of:

| Result | When | Deploy's result | Journal |
|---|---|---|---|
| **stopped** | A's process was seen to end after `:accepted`; or nothing was displaced | no `route` field, as today | info `Deploy.Runtime: <app> previous VM <id> stopped` (no line when nothing was displaced) |
| **kept** | nothing was sent, or the VM answered `refused` | `route: "pending"`, `route_detail`, `previous_vm: "kept"`, `previous_vm_id`, `previous_vm_reason` | warning `Deploy.Runtime: <app> previous VM <id> kept (<word>)`, then the sentence |
| **unknown** | `dispatching` was sent and neither a refusal nor the end of the process was seen in time | the same with `previous_vm: "unknown"` | warning `Deploy.Runtime: <app> previous VM <id> unknown (<word>)`, then the sentence |

`route: "pending"` keeps its place and from here on means that the cutover is not complete; the sentence says what is. `route_detail` reaches the deployer as a progress line, as today (`deploy/orchestrator.ex:624–628`, `669–671`). The existing lines `Deploy.Runtime: veto kept the previous VM (<word>)` stay as they are, because the runbook counts them.

**The words.** A closed list. A word outside it is logged as `internal`.

| Word | Condition that failed | Sentence |
|---|---|---|
| `route` | the publication was not confirmed, or the new VM's address is unknown | S1 |
| `omitted` | the name is among those the publication left out | S1, with the conflicting file as today |
| `served` | the name is not served alone at B in the publication's check | S1, with the conflicting file as today |
| `named` | another row or an extra named A at the displacement | S2 |
| `state` | A's state could not be read, is not `running`, or has no address | S2 |
| `untyped` | step 3, and the check's routes carry no endpoint (`Hosts.untyped?/1`, `gateway/hosts.ex:129–132`) | S2 |
| `points` | step 3, a route in the check points to A's address | S2 |
| `veto` | step 4; the veto's own word is in the veto's line | S2 |
| `base` | step 5 | S2 |
| `count` | step 6 | S2 |
| `process` | A's registered process changed (steps 2 and 7) | S2 |
| `stale`, `deadline` | step 8, or the deploy's end | S2 |
| `expired`, `not_running` | the VM refused | S2 |
| `internal` | the worker died by itself, or an unknown word | S2 |
| `no_answer`, `ending` | `unknown`: no answer by expiry + 1 s; accepted and not ended in time | S3 |

- **S1**, unchanged from today (`runtime.ex:798–809`): "the route is not confirmed; previous VM `<id>` may still be running. Check that no route or app still uses it before mj kill `<id>`. Until then both versions can run, including scheduled jobs against a shared database."
- **S2**: "the route is confirmed; previous VM `<id>` was kept (`<word>`) and is still running. Check that no route or app still uses it before mj kill `<id>`. Until then both versions can run, including scheduled jobs against a shared database."
- **S3**: "the route is confirmed; a stop was sent to previous VM `<id>` and it was not seen to end (`<word>`). It may be ending or may still be running: see mj info `<id>`. Check that no route or app still uses it before mj kill `<id>`."

This corrects finding F1 of the `RP` rehearsal: a VM kept for an untyped check, and every other VM kept after a confirmed route, is no longer reported as "the route is not confirmed". The deployer reads S2 with the word `untyped`.

FORK 5 is how far the deploy's result changes.

## D8. The comparison with `87eec25f` ends for the files this change edits

`test/mjolnir/gateway/veto_test.exs:21–66` asserts that `vm.ex`, `deploy/vm_lock.ex`, `deploy/registry.ex` and `api/domains.ex` are byte-equal to commit `87eec25f` and that `deploy/runtime.ex` is equal outside permitted hunks; `veto_test.exs:68` does the same for the router with the hunks of the certificate store. `RP` D8 and D11 hold those files still for every node but this one, which owns the stop.

- `deploy/vm_lock.ex` is not edited. Its comparison stays.
- The router gains two permitted hunks, the two calls that pass the actor (D2). Its comparison stays, so the certificate store's hunks remain guarded.
- `deploy/registry.ex` and `api/domains.ex` leave the comparison in the commit that edits them (D2); `vm.ex` in the commit that adds the request of D4; `deploy/runtime.ex` in the commit that moves the decision into the worker (D3).

What takes the comparison's place is behaviour: each condition of D3 has a test that fails when the condition is removed, and one test asserts the order of D3 by recording the reads of a clean stop (D11). The cases of the earlier controller's keeps (`SQ` spec, "Every keep of the earlier controller") stay and must pass unchanged in meaning; where they assert the sentence, they assert S1 or S2 by the table of D7.

FORK 4 is whether to compare against a new base instead.

## D9. What this change does not close

Each with its owner. The spec delta repeats none of the reasons.

1. **A VM adopted before its deploy committed** (`mjolnir-k9rm`). Deploy X starts A and has not yet written its row; an operator force-adopts A into app Y while Y deploys B; Y displaces and stops A; X's write then names a stopped VM. It is the one registry write that introduces a VM id without that VM's lock (`runtime.ex:501`). Out, FORK 3.
2. **A kept VM is not stopped later** (`mjolnir-migo`). Out. A later stop is a decision without a deploy watching it and needs its own evidence and its own record that survives a restart. This change adds reasons to keep (`base`, `deadline`, `stale`, `expired`), each rare, and gives every kept VM a word in the journal, which is what a later retry would start from.
3. **Confirmation by inference.** There is no veto on that path, so a reload that somebody else caused and that is in flight at the decision is not seen (`SQ` review 3, item 2, second part). D2, D4, D5 and D6 hold on that path as on the others. Owner: node `mjolnir-08hs.7`, which removes the path. Until then production uses it only while no entry exists at the socket path.
4. **A file saved by someone outside the controller after the publication's check**, and any reload that loads it. The campaign's standing exclusion (DECISION 11).
5. **The health of B**, connections opened under an earlier table, the reuse of an address, an app without a routed domain. As in the `SQ` requirement.
6. **A stop that was accepted and is slow to finish.** After `unknown` with the word `ending`, A is terminating. Nothing here shortens `terminate/2`.

## D10. Order of commits

One invariant binds, not a list (DECISION 46): **every commit compiles with no warning that is not in `openspec/changes/remove-elixir-gateway-parser/logs/warnings-4acf8ce9.txt`, and passes the gateway, deploy and API suites on its own. A test, a fixture or a caller is changed in the commit that breaks it.** A missing entry in the inventories below is a should-change of the review, not a reason to send the contract back.

Two parts. Part A can be built, reviewed and deployed without Part B. Part B's claim about a later publication (D1) rests on Part A.

**Part A, the registry.**

1. `Registry.set_domain/4` with its tests. No caller yet. *Breaks:* the comparison of `registry.ex` in `veto_test.exs:21–30`.
2. `Domains` and the router call it and pass the actor. *Breaks, not exhaustive:* the comparison of `domains.ex`; the router comparison (two hunks added, `veto_test.exs:68–106`); every test that gives `Domains` a `registry_put` (`test/mjolnir/api/domains_test.exs`, `router_test.exs`, `cert_store_test.exs`, `authz_app_test.exs`); `test/support/old_cert_path.ex` if it sets a domain.

**Part B, the stop.**

3. `BaseFile` counts, and `Mjolnir.Application` creates the counters. No reader yet. *Breaks:* nothing expected; tests that start `BaseFile` users without the application get `:unknown`.
4. `Mjolnir.VM` answers `{:stop_by, expiry}`. `stop_if/2` still exists. *Breaks:* the comparison of `vm.ex`.
5. `Mjolnir.Deploy.Stop`, the worker of D3 to D5, with its own tests against stand-ins. No caller yet.
6. `Deploy.Runtime` notes the activity, starts the worker, and reports by D7; `VM.stop_if/2` and the helpers that moved leave. *Breaks, not exhaustive:* the comparison of `runtime.ex` and the string assertions beside it (`veto_test.exs:31–66`, `299–end`); `Mjolnir.Test.StandInVm` and the cutover support (`test/support/gateway_cutover.ex`), which must answer the request; every test that injects `stop_if` (`cutover_test.exs`, `veto_deploy_test.exs`, `path_split_test.exs`, `serving_query_test.exs`, `veto_test.exs`); every assertion of the sentence or of a bare `:pending` for a VM kept after a confirmed route (`cutover_test.exs`, `cutover_paths_test.exs`, `veto_deploy_test.exs`, `serving_real_test.exs`, `publication_test.exs`, `no_answer_test.exs`); `runtime_test.exs`, `runtime_guest_test.exs`, `runtime_registry_integration_test.exs`.

## D11. Tests

A rule that guards a stop or a registry write has a test that fails when the rule is broken; the task names the wrong implementation. Races are forced with gates, not with sleeps: a gate is a function the test passes through the existing `ops` seam, which blocks until the test releases it. The worker takes one more seam for this, `:at`, called with the step's name before steps 4, 5, 6, 7, 8 and 9; it is absent in production. The clock of the worker and of the stand-in is the seam `:now`. Where a test must outlast a window, it shortens the setting of D5; it does not wait the default.

The tests against the real gateway need the hooked binary (`cargo test --no-run` in `native/mjolnir_gateway`, then `MJOLNIR_REQUIRE_GATEWAY_BINARY=1`; FACT 27 and 28 of the campaign). Which tests those are is in the tasks.

## D12. Rehearsal, rollout and the way back

**Nothing on disk changes shape.** A registry row written by this change has the fields of today; the counters and the request live in memory. So the way back is the controller release that was live before, and it reads everything this change wrote.

**The restart preflight.** Immediately before every step that restarts the controller, in rehearsal and on production: `CertRequests.status/0`. Under `value: {:unresolved, :unreadable}` or `{:unresolved, :lost}` there is no restart and no deploy; the runbook's "Withdraw by hand" comes first. Before a rollback of the controller the same, and zero claims.

**Order with the sibling node.** The controller half of `RP` is on `main` and waits for its soak (`RP` rollout, A2 and A3). A controller deploy of this change carries it. So this change's first controller deploy comes after `RP` A3 is done and recorded, never in its place.

**Deploy command.** `MJOLNIR_CALL_ARTIFACT=/var/lib/mjolnir/call-artifacts/<build_id> MJOLNIR_CALL_ARTIFACT_SHA256=<sha256> MJOLNIR_REQUIRE_CALL_PAGE=1 ./scripts/deploy.sh root@45.76.77.97 --app-only`, with build and digest from `clients/call-crypto/logs/artifacts/`. The gateway is not deployed by this change. The campaign's test VM is killed before it (`mjolnir-08hs.20`).

The lines themselves are in the tasks. The previous VM of the rehearsal is a stand-in process, as in the `RP` rehearsal: the test VM has no KVM.

## Forks

Not decided here. The orchestrator decides and records in `steer.md`.

**FORK 1. Race 3, the older base file (D6).**
- *(a) Count base-file edits and keep on any overlap.* Recommended. About twenty lines in `base_file.ex` and one condition. No lock and no wait in the decision. Costs a kept VM when a cutover overlaps an edit.
- *(b) The decision takes the base-file lock and checks the disk under it.* What `SQ` review 3 named first. It needs a `config check` inside the decision on both paths (the decision on `main` reads no file), a second lock with an order, and a bound on a lock that an install may hold through a ten-second validation. Closes the same schedules as (a).
- *(c) Leave it to node `mjolnir-08hs.8`.* Nothing to build. Until `.8` lands, what protects production is that the schedule needs a hand edit of `gateway.toml` that adds a route to a deploy's VM and removes it again within one install; the runbook would gain the rule "no `[[route]]` by hand in the base file while deploys or installs can run". `.8` waits on the owner and has no date.

**FORK 2. Race 4, the expiring request (D4).**
- *(a) The request expires in the VM.* Recommended. One call clause in `vm.ex`. The stop can no longer take effect later than 17 s after the decision began.
- *(b) Keep `GenServer.stop`, name the result `unknown`.* The draft, and what DECISION 11 took for `SQ`. Nothing changes in `vm.ex`. The race is then reported, not closed: after `unknown` the VM may stop at any later time. The node's goal lists this race as one to close, which is why (a) is recommended against an earlier decision.

**FORK 3. `mjolnir-k9rm` (D9, limit 1).**
- *(a) Out.* Recommended. It is the one exception to "a later publication cannot route to A", it needs an operator's forced adoption of a VM in the middle of two deploys, and closing it properly means a check of the new VM under its lock in `commit/5`, which every deploy test with a fake `spawn` would have to supply.
- *(b) In.* `commit/5` takes the new VM's lock around its write and refuses when that VM no longer answers as running. Open question it brings: what a refused deploy does with a VM that now belongs to another app.

**FORK 4. The comparison with `87eec25f` (D8).**
- *(a) End it for the edited files; behaviour tests and an order test take its place.* Recommended. `vm.ex` has been frozen for every other piece of work since the comparison was written.
- *(b) Compare against this change's base commit with a list of permitted hunks per commit.* Guards against unplanned edits during the build. The list is long (the decision moves to another module) and is worthless once the change has landed.

**FORK 5. The deploy's result (D7).**
- *(a) Three sentences, `route: "pending"` kept for every incomplete cutover, three `previous_vm` fields added.* Recommended. The sentence the deployer reads becomes true; no test that matches on `pending` alone changes.
- *(b) Also `route: "confirmed"` for a VM kept after a confirmed route.* Cleaner to read by machine. It changes the meaning of an absent `route` field and some hundred assertions on `pending`.
- *(c) Journal words only, and a sentence in the runbook.* What the `RP` rehearsal suggested for F1. The deployer still reads "the route is not confirmed" for a confirmed route.

**FORK 6. One change or two.**
The four races do not share one mechanism. They share one decision (D3) and are closed by three rules that do not depend on each other's code: the registry operation (race 2, and what is harmful in race 1), the expiring request with the deadline (race 4), and the counter (race 3).
- *(a) Two changes: Part A first as its own change (registry: D2), then this one (the stop: D3 to D7).* Recommended. Part A was found sound by a review already and can be built and deployed while Part B is reviewed; Part B holds everything that is new. The cost is a second controller restart.
- *(b) One change, as this directory stands.* One review, one restart. The reviewed part waits for the unreviewed one.

The text is laid out so that (a) is a move of D2, its requirement, and tasks A1 to A4 into a new directory, with no rewording.

## Answers to what the draft owed

| Owed (draft, "Owed from the reviews") | Answer |
|---|---|
| Review 3, item 1: the final check of the registered process; the body the conditions judge; the state read taken before the lock | Not moved: steps 2, 3 and 7 of D3 are those of `main`, the state is read under the lock |
| Review 3, item 2: the base file restored by the controller | D6 |
| Review 3, item 2, second part: inference has no observation at rest | D9, limit 3 |
| Review 3, item 3: whose confirmation path governs a delayed stop | Does not arise: no stop waits behind another publication (D1) |
| Review 3, item 4: the bound rests on unbounded operations | D5 |
| Review 2, item 1: reloads the controller causes outside the route worker | D6 for the base file; a reload of files nobody in the controller changed loads what the check read |
| Review 2, item 2: "kept" cannot be promised for a failed stop | D4, D7 |
| Review 2, item 3: a VM adopted before its deploy committed | D9, limit 1; FORK 3 |
| Review 2, item 4: a domain edit authorised on the row it changes | D2, with the four conditions of review 3 as steps 1, 2, 3 and 5 |
| Review 3, note 3: message and lock semantics | D5: monitor, one send, `DOWN` before the look for `dispatching`; D3: never `VM.stop/1` |

## Unverified

Read from the code and the reviews, not run. No suite, build or host was used for this text.

- That OTP releases a `:global` lock when its holder is killed is from OTP's documentation. D5 depends on it; task TB4 tests it.
- That a call answered with `:accepted` and a `:normal` stop runs the same `terminate/2` as `GenServer.stop/3` in every state of `Mjolnir.VM` was read at `vm.ex:2566` only. The builder checks the detach branch (`vm.ex:2569–2577`) before task B2.
- That no function inside a `BaseFile.transact/1` body calls `transact/1` again was read from the four call sites (`certs.ex:120`, `190`, `227`, `264`), not traced through every helper. D6's counter assumes it; task TB6 asserts it for `ensure/2`.
- The number of assertions FORK 5 (b) would change is an estimate from a count of `pending` in `test/`.
