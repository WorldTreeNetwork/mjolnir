# add-serialised-vm-stop

> **PENDING**

> **Contract, first text (2026-12-31), not yet reviewed. Six forks are pending** ([`design.md`](design.md), "Forks"): the mechanism for the older base file, the expiring stop request, bead `mjolnir-k9rm`, the comparison with `87eec25f`, the deploy's result, and a split into two changes. The text is written on the recommended option of each. It replaces the provisional draft that was moved here from `add-gateway-serving-query` at `47784ee3`; nothing of that draft's reconciler step remains. Written against `main` at `e92854c9`.

**Rigor:** architecture (deploy cutover, registry writes, VM stop)
**Capability:** serialised-vm-stop (new)
**Node:** `mjolnir-08hs.9`

## Why

When a deploy replaces an app's VM it stops the previous VM once the gateway serves the app's domain at the new one. A wrong stop takes a live site down. Four sequences were handed to this node as races that no read-only question to the gateway closes. Read against `main`, three are reachable and one is not what it was taken for:

1. *A later publication of the controller supersedes the evidence before the stop is sent.* By itself this stops no routed VM (Fact 4). What is harmful in it is a registry write that names the previous VM, which is sequence 2 and one case left out.
2. *A domain edit writes a displaced VM id back, and is authorised against the row it read.* Reachable.
3. *A certificate install writes an older base file back after the deploy's checks.* Reachable. It needs a hand edit of the base file on each side of the install.
4. *A stop whose wait times out is still in the VM's mailbox and takes effect later.* Reachable.

Besides these, the decision has no bound in time today (Fact 9), and a VM kept after a confirmed route is reported as "the route is not confirmed" (Fact 11).

## What

The stop stays where it is decided today, in the deploy and under the previous VM's lock; the route reconciler is not touched (design D1). The decision runs in one worker process the deploy starts (D3). Three rules that do not depend on each other close the sequences:

- A domain edit changes the registry row as it is, for whoever may change it then (D2). Sequence 2, and with it what is harmful in sequence 1.
- A stop request carries an expiry, and the VM refuses one it takes from its mailbox too late; the whole decision has one deadline (D4, D5). Sequence 4.
- Edits of the base file are counted, and a cutover that overlaps one keeps the VM (D6). Sequence 3.

The result of a cutover is one of stopped, kept and unknown, with a word for the reason and a true sentence for the deployer (D7).

The four sequences do not share one mechanism. A split into two changes is proposed as FORK 6: the registry rule first, then the stop.

## Facts this contract rests on

Checked in the code at `e92854c9`. Paths are under `lib/mjolnir/`.

1. The stop of a routed previous VM is decided in the deploy's process: `deploy/runtime.ex:586–628`, under `Deploy.VmLock.transact/2` (`:610`), through `VM.stop_if/2` (`vm.ex:506–534`). The conditions inside the lock are, in order: the state read from the one resolved process (`vm.ex:512–516`), the publication's check body (`runtime.ex:616–617`), the veto (`:618`, `632–680`), the registry count and epoch (`:619`, `732–746`), the registered process once more (`vm.ex:518`), then `GenServer.stop/3` (`vm.ex:519`).
2. `add-gateway-serving-query` and `remove-elixir-gateway-parser` are on `main`: the veto asks `Serving.ask/2` in a process of its own with a deadline of one second (`gateway/serving.ex:77–118`, `runtime.ex:706–707`), and the conditions read typed rows (`gateway/hosts.ex:137–155`). The pending requirement of `remove-elixir-gateway-parser` says the stop is decided "in the deploy's process and under the same lock".
3. Every route the controller publishes comes from a registry row with a domain, a port and a VM id, or from a configured extra domain: `gateway/routes.ex:90–111`.
4. Sequence 1 has no schedule of its own on `main` that stops a routed VM. A route to the previous VM needs a row or an extra that names it (Fact 3); an extra that names it keeps it from the displacement on (`deploy/registry.ex:256–290`, `runtime.ex:606–607`); a row that names it is a write that raises its count (`registry.ex:153–154`, `249–252`), read last. The writers of rows are the deploy (`runtime.ex:501`), adoption under the VM's lock (`api/adopt.ex:48–71`) and the domain edit (Fact 5). The reviews' own example, a successor that swaps between the last question and the stop, leaves the name at the successor and the previous VM named by nothing.
5. A domain edit reads the row and later writes a full row of seven fields from what it read, with no lock: `api/domains.ex:84–90`, `126–133`, `260–271`. `Registry.put/2` takes an absent field as empty (`registry.ex:217–231`), so the edit also erases the four guest fields.
6. The router authorises a domain edit against a row it reads first and discards (`api/authz.ex:117–135`), and is the only caller of the two functions (`api/router.ex:1725`, `1771`). The 404 of a refused authorisation and of a missing app are the same body (`authz.ex:196–201`, `router.ex:1730`).
7. Every edit of the base `gateway.toml` by the controller goes through `BaseFile.transact/1` (`gateway/certs.ex:120`, `190`, `227`, `264`; `gateway/base_file.ex:11–14`). An install reads the file at `certs.ex:366` and writes at `:389` and `428–441`; its reload is outside the lock (`:127`, `720–722`). Nothing in the stop or in the route worker looks at that lock. The controller reloads the gateway from three places: `gateway/publisher.ex:660`, `certs.ex:1191`, `gateway/cert_requests.ex:1245`.
8. `VM.stop_if/2` is called from `runtime.ex:775` only. A wait that times out is caught and returned as `not_confirmed` (`vm.ex:524–526`), which the deploy reports as a kept VM (`runtime.ex:622–625`) while the termination request stays queued.
9. Nothing bounds the decision: `:global.trans/3` with the default of endless retries (`deploy/vm_lock.ex:10–13`); then up to 10 s for the state, 1 s for the veto, 5 s for the count, 10 s for the stop.
10. `test/mjolnir/gateway/veto_test.exs:21–66` holds `vm.ex`, `deploy/vm_lock.ex`, `deploy/registry.ex` and `api/domains.ex` byte-equal to `87eec25f`, and `deploy/runtime.ex` equal outside permitted hunks; `:68` does the same for the router.
11. Every reason to keep gives one sentence, "the route is not confirmed; previous VM … may still be running" (`runtime.ex:782–809`), and `route: "pending"` (`:861–870`). The sentence reaches the deployer as a progress line (`deploy/orchestrator.ex:624–628`, `669–671`). Finding F1 of `openspec/changes/remove-elixir-gateway-parser/rehearsal.md` is this sentence after a confirmed route.
12. The certificate store is live with an empty allow-list; the old path in `gateway/certs.ex` serves every name. This contract does not depend on node `mjolnir-08hs.8`.

**Premises of the draft that no longer hold.**

- "The stop must move into the reconciler to exclude a later publication." Fact 4. The draft's sequence S1 is not a wrong stop.
- "On the socket path the stop judges the gateway's typed answer." It judges the check's body, tied by digest (DECISION 45).
- "`latest`, the path and marker that govern a delayed stop" (review 3, item 3). No stop is delayed behind another publication, so the question does not arise.
- "A stop that the VM accepts and that expires is not worth a new message in every VM process" (the draft's rejection). It is the only option found that closes sequence 4 and not merely names it. FORK 2.
- The draft's line numbers, which were those of `0b0029e3`.

## Impact

- Capabilities: ADDED `serialised-vm-stop`. At the fold, three sentences of the pending requirements of `gateway-serving-query` are rebased; the spec delta names them.
- Code. Part A: `lib/mjolnir/deploy/registry.ex`, `lib/mjolnir/api/domains.ex`, `lib/mjolnir/api/router.ex` (two calls). Part B: `lib/mjolnir/deploy/stop.ex` (new), `lib/mjolnir/deploy/runtime.ex`, `lib/mjolnir/vm.ex` (one call clause; `stop_if/2` leaves), `lib/mjolnir/gateway/base_file.ex`, `lib/mjolnir/application.ex` (one line).
- Not edited: `lib/mjolnir/gateway/route_reconciler.ex`, `publisher.ex`, `certs.ex`, `serving.ex`, `hosts.ex`, `lib/mjolnir/deploy/vm_lock.ex`, the gateway.
- Depends on: `add-gateway-serving-query` (live) and the controller half of `remove-elixir-gateway-parser` being deployed first (design D12).
- Related: `mjolnir-k9rm`, `mjolnir-migo`, both out (design D9).

## User journey & surfaces

No new UI because the deployer keeps the one progress line of today, and it now says what happened: the route is not confirmed, or the route is confirmed and the previous VM was kept and why, or a stop was sent and not seen to finish (design D7). The deploy's result gains three fields beside `route` and `route_detail`. A domain edit by someone who may no longer edit the app gets the 404 of an app that is not found, as a request for another tenant's app does.

## Out of scope

- Everything the two sibling changes do: the socket, the client, confirmation, the veto's question, typed rows.
- The route reconciler and the publisher.
- `Mjolnir.VM.stop/1`, `mj kill`, and the immediate cutover of an app without a routed domain.
- Stopping a kept VM later (`mjolnir-migo`); a VM adopted before its deploy committed (`mjolnir-k9rm`); the inference path's missing look at the gateway (node `mjolnir-08hs.7`); the `[[cert]]` editor itself (node `mjolnir-08hs.8`).
