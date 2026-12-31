# add-serialised-vm-stop

> **PENDING**

> **Contract, second text (2026-12-31), not yet reviewed.** The six forks of the first text (`c0dcf4ca`) are decided in [`steer.md`](steer.md), points 1 to 8, and written in. The registry rule has moved to [`add-domain-edit-on-current-row`](../add-domain-edit-on-current-row/proposal.md) (node `mjolnir-08hs.28`), which ships first. Written against `main` at `0bf37fbb`.

**Rigor:** architecture (deploy cutover, VM stop)
**Capability:** serialised-vm-stop (new)
**Node:** `mjolnir-08hs.9`

## Why

When a deploy replaces an app's VM it stops the previous VM once the gateway serves the app's domain at the new one. A wrong stop takes a live site down. Four sequences were handed to this node as races that no read-only question to the gateway closes:

1. *A later publication of the controller supersedes the evidence before the stop is sent.* Not reachable by a later publication alone. The argument is in design D1 and nowhere else; this change adds no mechanism for it (steer point 7).
2. *A domain edit writes a displaced VM id back, and is authorised against the row it read.* Reachable. Closed by `add-domain-edit-on-current-row`, on which this change relies (design D2).
3. *A certificate install writes an older base file back after the deploy's checks.* Reachable. It needs a hand edit of the base file on each side of the install.
4. *A stop whose wait times out is still in the VM's mailbox and takes effect later.* Reachable.

Besides these, the decision has no bound in time today (Fact 5), and a VM kept after a confirmed route is reported as "the route is not confirmed" (Fact 7).

## What

The stop stays where it is decided today, in the deploy and under the previous VM's lock; the route reconciler is not touched (design D1). The decision runs in one worker process the deploy starts (D3).

- A stop request carries an expiry, and the VM refuses one it takes from its mailbox too late; the whole decision has one deadline (D4, D5). Sequence 4.
- Edits of the base file are counted, and a cutover that overlaps one keeps the VM (D6). Sequence 3.
- The result of a cutover is one of stopped, kept and unknown, with a word for the reason and a true sentence for the deployer (D7).

## Facts this contract rests on

Checked in the code at `0bf37fbb`. Paths are under `lib/mjolnir/`. The facts under design D1 are cited there, claim by claim, and are not repeated here.

1. The stop of a routed previous VM is decided in the deploy's process: `deploy/runtime.ex:586–628`, under `Deploy.VmLock.transact/2` (`:610`), through `VM.stop_if/2` (`vm.ex:506–534`). The conditions inside the lock are, in order: the state read from the one resolved process (`vm.ex:512–516`), the publication's check body (`runtime.ex:616–617`), the veto (`:618`, `632–680`), the registry count and epoch (`:619`, `732–746`), the registered process once more (`vm.ex:518`), then `GenServer.stop/3` (`vm.ex:519`).
2. `add-gateway-serving-query` and `remove-elixir-gateway-parser` are on `main`: the veto asks `Serving.ask/2` in a process of its own with a deadline of one second (`gateway/serving.ex:77–118`, `runtime.ex:706–707`), and the conditions read typed rows (`gateway/hosts.ex:137–155`). The pending requirement of `remove-elixir-gateway-parser` says the stop is decided "in the deploy's process and under the same lock".
3. Every edit of the base `gateway.toml` by the controller goes through `BaseFile.transact/1` (`gateway/certs.ex:120`, `190`, `227`, `264`; `gateway/base_file.ex:11–14`). An install reads the file at `certs.ex:366` and writes at `:389` and `428–441`; its reload is outside the lock (`:127`, `720–722`). Nothing in the stop or in the route worker looks at that lock. The controller reloads the gateway from three places: `gateway/publisher.ex:660`, `certs.ex:1191`, `gateway/cert_requests.ex:1245`.
4. `VM.stop_if/2` is called from `runtime.ex:775` only. A wait that times out is caught and returned as `not_confirmed` (`vm.ex:524–526`), which the deploy reports as a kept VM (`runtime.ex:622–625`) while the termination request stays queued.
5. Nothing bounds the decision: `:global.trans/3` with the default of endless retries (`deploy/vm_lock.ex:10–13`); then up to 10 s for the state, 1 s for the veto, 5 s for the count, 10 s for the stop.
6. `test/mjolnir/gateway/veto_test.exs:21–30` holds `vm.ex` and `deploy/vm_lock.ex` byte-equal to `87eec25f`, with two more files that `add-domain-edit-on-current-row` takes out; `:31–66` holds `deploy/runtime.ex` equal outside permitted hunks.
7. Every reason to keep gives one sentence, "the route is not confirmed; previous VM … may still be running" (`runtime.ex:782–809`), and `route: "pending"` (`:861–870`). The sentence reaches the deployer as a progress line (`deploy/orchestrator.ex:624–628`, `669–671`). Finding F1 of `openspec/changes/remove-elixir-gateway-parser/rehearsal.md` is this sentence after a confirmed route.
8. The certificate store is live with an empty allow-list; the old path in `gateway/certs.ex` serves every name. This contract does not depend on node `mjolnir-08hs.8`.

**Premises of the draft that no longer hold.**

- "The stop must move into the reconciler to exclude a later publication." Design D1.
- "On the socket path the stop judges the gateway's typed answer." It judges the check's body, tied by digest (DECISION 45).
- "`latest`, the path and marker that govern a delayed stop" (`add-gateway-serving-query` review 3, item 3). No stop is delayed behind another publication, so the question does not arise.
- "A stop that the VM accepts and that expires is not worth a new message in every VM process" (the draft's rejection). Decided otherwise by steer point 3.
- The draft's line numbers, which were those of `0b0029e3`.

## Impact

- Capabilities: ADDED `serialised-vm-stop`. At the fold, sentences of the pending requirements of `gateway-serving-query` are rebased; the spec delta names them.
- Code: `lib/mjolnir/deploy/stop.ex` (new), `lib/mjolnir/deploy/runtime.ex`, `lib/mjolnir/vm.ex` (one call clause; `stop_if/2` leaves), `lib/mjolnir/gateway/base_file.ex`, `lib/mjolnir/application.ex` (one line).
- Tests: `test/mjolnir/gateway/veto_test.exs` stops comparing `vm.ex` and `deploy/runtime.ex` with `87eec25f`, on the condition of steer point 5 (design D8).
- Not edited: `lib/mjolnir/gateway/route_reconciler.ex`, `publisher.ex`, `certs.ex`, `serving.ex`, `hosts.ex`, `lib/mjolnir/deploy/vm_lock.ex`, `lib/mjolnir/deploy/registry.ex`, `lib/mjolnir/api/domains.ex`, the router, the gateway.
- Depends on: `add-domain-edit-on-current-row` built and deployed (design D2, D12); through it, on the controller half of `remove-elixir-gateway-parser` being deployed; and on `add-gateway-serving-query` (live).
- Related: `mjolnir-k9rm`, `mjolnir-migo`, both out (steer point 4; design D9).

## User journey & surfaces

No new UI because the deployer keeps the one progress line of today, and it now says what happened: the route is not confirmed, or the route is confirmed and the previous VM was kept and why, or a stop was sent and not seen to finish (design D7). The deploy's result gains three fields beside `route` and `route_detail`.

## Out of scope

- Everything the two sibling changes do: the socket, the client, confirmation, the veto's question, typed rows.
- The domain edit and every registry write (`add-domain-edit-on-current-row`).
- The route reconciler and the publisher.
- `Mjolnir.VM.stop/1`, `mj kill`, and the immediate cutover of an app without a routed domain.
- Stopping a kept VM later (`mjolnir-migo`); a VM adopted before its deploy committed (`mjolnir-k9rm`); the inference path's missing look at the gateway (node `mjolnir-08hs.7`); the `[[cert]]` editor itself (node `mjolnir-08hs.8`).
