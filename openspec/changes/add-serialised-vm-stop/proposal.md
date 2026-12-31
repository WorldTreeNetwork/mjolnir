# add-serialised-vm-stop

> **ACTIVE BUILD**

> **Contract, second text after its review (2026-12-31): advise round 1 (send-back, eleven points) and steer 9 to 14 are written in; not yet reviewed again.** The text the review read is commit `ce2140bc`. The registry rule for a domain edit is in [`add-domain-edit-on-current-row`](../archive/2026-12-31-add-domain-edit-on-current-row/proposal.md) (node `mjolnir-08hs.28`), which ships first. Written against `main` at `57d0f93d`, whose code is that of `0bf37fbb`. Amended places carry "(second text, 2026-12-31)". One fork is reported with this text (whether the registry's load rule ships as its own change).

> **Third text (2026-12-31): the split of steer 15; not yet reviewed again.** The fork is decided: the load rule is [`add-registry-complete-load`](../archive/2026-12-31-add-registry-complete-load/proposal.md) (node `mjolnir-08hs.31`), which ships first. This change relies on it (design D2) and no longer edits `deploy/registry.ex`. Amended places carry "(third text, 2026-12-31)". No fork is open here.

> **Fourth text (2026-12-31): advise round 2 (send-back, seven points, five of them repeats) and steer 17 to 23 are written in; not yet reviewed again.** `vm.ex` and `deploy/runtime.ex` stay compared with `87eec25f`, by permitted hunks (design D8); the result is one total table (D7); the guard and the deploy's own bound are restated (D5). Amended places carry "(fourth text, 2026-12-31)". One fork is reported with this text: where the checks of steps 3 and 4 live (design D8, "The division").

> **Fifth text (2026-12-31): advise round 3 (send-back, six points) and steer 26 to 32 are written in; not yet reviewed again.** The contract is narrowed to four promises (design, "What this change promises"). The deploy classifies and writes the journal line; the guard is a keeper of the worker's lifetime. The rollout's rules are `../archive/2026-12-31-add-registry-complete-load/rollout-plan.md`. Amended places carry "(fifth text, 2026-12-31)". No fork is open; one reading is reported.

> **Sixth text (2026-12-31): advise round 4 (send-back, five points) and steer 33 to 35 are written in; not yet reviewed again.** Nothing of this change ends a worker while its request can still be accepted, and the deploy has one cutoff. Amended places carry "(sixth text, 2026-12-31)".

> **Seventh text (2026-12-31): advise round 5 (send-back, five points) and steer 36 to 40 are written in; not yet reviewed again.** The deploy's wait is one armed wake-up; the mutant list is a floor; a registry write that commits after its lock is excluded as bug `mjolnir-08hs.35`.

**Rigor:** architecture (deploy cutover, VM stop)
**Capability:** serialised-vm-stop (new)
**Node:** `mjolnir-08hs.9`

## Why

When a deploy replaces an app's VM it stops the previous VM once the gateway serves the app's domain at the new one. A wrong stop takes a live site down. Four sequences were handed to this node as races that no read-only question to the gateway closes:

1. *A later publication of the controller supersedes the evidence before the stop is sent.* Not reachable by a later publication alone, on a registry that loaded completely. The argument is in design D1 and nowhere else. (Second text, 2026-12-31.) The review found one way around it that needs no publication of a new kind: a registry that skipped a row at its start and loads it at a later restart. That is closed by one rule in the registry (steer 9), which is `add-registry-complete-load` (third text, 2026-12-31; design D2).
2. *A domain edit writes a displaced VM id back, and is authorised against the row it read.* Reachable. Closed by `add-domain-edit-on-current-row`, on which this change relies (design D2).
3. *A certificate install writes an older base file back after the deploy's checks.* Reachable. It needs a hand edit of the base file on each side of the install.
4. *A stop whose wait times out is still in the VM's mailbox and takes effect later.* Reachable.

Besides these, the decision has no bound in time today (Fact 5), and a VM kept after a confirmed route is reported as "the route is not confirmed" (Fact 7).

## What

The stop stays where it is decided today, in the deploy and under the previous VM's lock; the route reconciler is not touched (design D1). The decision runs in one worker process. The deploy monitors it and classifies what it sees; a keeper process ends the worker at the end, and nothing of this change ends it earlier (D3, D5; sixth text, 2026-12-31; steer 34).

- (Third text, 2026-12-31.) A registry whose load was incomplete answers no count: that rule is `add-registry-complete-load`'s. Here the deploy says so, with the word `registry` (D2, D7). Sequence 1.
- A stop request carries an expiry, and the VM refuses one it takes from its mailbox too late; it answers that it accepted before it begins to stop (D4). Sequence 4.
- The whole decision has one deadline. Its bounds are bounds on the VM's acceptance, not on a physical send (D5).
- Edits of the base file are counted, and a cutover that overlaps one keeps the VM (D6). Sequence 3.
- For a distinct displaced VM, the result of a cutover is one of stopped, kept and unknown, by what the deploy observed, with a word for the reason and a true sentence for the deployer (D7). Every decision has exactly one row there; the journal line is the deploy's and is best effort (fifth text, 2026-12-31).

## Facts this contract rests on

Checked in the code at `57d0f93d`. Paths are under `lib/mjolnir/`. The facts under design D1 are cited there, claim by claim, and are not repeated here. Advise round 1 confirmed all eight; its qualifications are written in (second text, 2026-12-31).

1. The stop of a routed previous VM is decided in the deploy's process: `deploy/runtime.ex:586–628`, under `Deploy.VmLock.transact/2` (`:610`), through `VM.stop_if/2` (`vm.ex:506–534`). The conditions inside the lock are, in order: the state read from the one resolved process (`vm.ex:512`); that process still registered, the state `running` (`vm.ex:515`); the address and the publication's check body (`runtime.ex:614–617`), the veto (`:618`, `632–680`), the registry count and epoch (`:619`, `732–746`); the registered process once more (`vm.ex:518`); then `GenServer.stop/3` (`vm.ex:519`).
2. `add-gateway-serving-query` and `remove-elixir-gateway-parser` are on `main`: the veto asks `Serving.ask/2` in a process of its own with a deadline of one second (`gateway/serving.ex:77–118`, `runtime.ex:706–707`), and the conditions read typed rows (`gateway/hosts.ex:137–155`). The pending requirement of `remove-elixir-gateway-parser` says the stop is decided "in the deploy's process and under the same lock".
3. Every edit of the base `gateway.toml` by the controller goes through `BaseFile.transact/1` (`gateway/certs.ex:120`, `190`, `227`, `264`; `gateway/base_file.ex:11–14`). An install reads the file at `certs.ex:366` and writes at `:389` and `428–441`; its reload is outside the lock (`:127`, `720–722`). Nothing in the stop or in the route worker looks at that lock. With routes enabled the controller reloads the gateway from three places: `gateway/publisher.ex:660`, `certs.ex:1191`, `gateway/cert_requests.ex:1245`; with routes disabled there is also the legacy reload of `gateway/routes.ex:281–290`, and then no deploy reaches this decision.
4. `VM.stop_if/2` is called from `runtime.ex:775` only. A wait that times out is caught and returned as `not_confirmed` (`vm.ex:524–526`), which the deploy reports as a kept VM (`runtime.ex:622–625`) while the termination request stays queued: the timeout drops the monitor and does not withdraw the request.
5. Nothing bounds the decision: `:global.trans/3` with the default of endless retries (`deploy/vm_lock.ex:10–13`); then up to 10 s for the state, 1 s for the veto, 5 s for the count, 10 s for the stop. Those limits do not bound the whole.
6. `test/mjolnir/gateway/veto_test.exs:21–30` holds `vm.ex` and `deploy/vm_lock.ex` byte-equal to `87eec25f`, with two more files: `add-domain-edit-on-current-row` takes `api/domains.ex` out, and it and `add-registry-complete-load` keep `deploy/registry.ex` compared by permitted hunks (fifth text, 2026-12-31); `:31–66` holds `deploy/runtime.ex` equal outside permitted hunks.
7. For a distinct displaced VM, every reason to keep gives one sentence, "the route is not confirmed; previous VM … may still be running" (`runtime.ex:782–809`), sometimes with a conflicting file named, and `route: "pending"` (`:861–870`). Without a distinct displacement the result is a bare `pending` (`:785–786`, `:793–794`, `:865–870`). The sentence reaches the deployer as a progress line (`deploy/orchestrator.ex:669–671`), and the orchestrator copies only `route` and `route_detail` into its result (`:624–628`). Finding F1 of `openspec/changes/archive/2026-12-31-remove-elixir-gateway-parser/rehearsal.md` is this sentence after a confirmed route.
8. The certificate store is live with an empty allow-list; the old path in `gateway/certs.ex` serves every name. This contract does not depend on node `mjolnir-08hs.8`.
9. (Second text, 2026-12-31.) A start of `Deploy.Registry` skips a file it cannot read or decode, with a warning, and goes on (`deploy/registry.ex:383–411`); the registry is restarted by a supervisor of its own (`deploy/supervisor.ex:24–29`). A later start can therefore load a row an earlier one skipped. (Third text, 2026-12-31: `add-registry-complete-load` rests on this fact and closes it.)

**Premises of the draft that no longer hold.**

- "The stop must move into the reconciler to exclude a later publication." Design D1.
- "On the socket path the stop judges the gateway's typed answer." It judges the check's body, tied by digest (DECISION 45).
- "`latest`, the path and marker that govern a delayed stop" (`add-gateway-serving-query` review 3, item 3). No stop is delayed behind another publication, so the question does not arise.
- "A stop that the VM accepts and that expires is not worth a new message in every VM process" (the draft's rejection). Decided otherwise by steer 3.
- (Second text, 2026-12-31.) "Past the send limit no stop is sent" (this change's first reviewed text). The bound is on the VM's acceptance (steer 10; design D5).
- (Fourth text, 2026-12-31.) "`vm.ex` and `deploy/runtime.ex` leave the comparison with `87eec25f`" (the second and third text). They stay, by permitted hunks (steer 17; design D8).
- (Fifth text, 2026-12-31.) "A guard classifies, forwards and writes the journal" (the second to fourth text). The deploy does, and the contract promises four things only (steer 27, 28; design D5, D7).

## Impact

- Capabilities: ADDED `serialised-vm-stop`. At the fold, sentences of the pending requirements of `gateway-serving-query` are rebased; the spec delta names them.
- Code: `lib/mjolnir/deploy/stop.ex` (new), `lib/mjolnir/deploy/runtime.ex`, `lib/mjolnir/deploy/orchestrator.ex` (the result's fields), `lib/mjolnir/vm.ex` (one call clause, one lookup; `stop_if/2` leaves: hunks W1 to W3 of design D8), `lib/mjolnir/gateway/base_file.ex`, `lib/mjolnir/application.ex` (one line). (Second text, 2026-12-31: the orchestrator is new in this list. Third text, 2026-12-31: `lib/mjolnir/deploy/registry.ex` left it again, steer 16.)
- Tests: `test/mjolnir/gateway/veto_test.exs` goes on comparing `vm.ex` and `deploy/runtime.ex` with `87eec25f`, outside the hunks design D8 names; what is inside them, and the new module, has tests and named mutants (fourth text, 2026-12-31; steer 17).
- Not edited: `lib/mjolnir/gateway/route_reconciler.ex`, `publisher.ex`, `certs.ex`, `serving.ex`, `hosts.ex`, `lib/mjolnir/deploy/vm_lock.ex`, `lib/mjolnir/deploy/registry.ex`, `lib/mjolnir/api/domains.ex`, the router, the gateway, the deploy scripts.
- Depends on: `add-domain-edit-on-current-row` and `add-registry-complete-load` built and deployed (design D2, D12; third text, 2026-12-31); through them, on the controller half of `remove-elixir-gateway-parser` being deployed; and on `add-gateway-serving-query` (live). Deployed only under `../archive/2026-12-31-add-registry-complete-load/rollout-plan.md`, after that plan is accepted (design D12; fifth text, 2026-12-31).
- Related: `mjolnir-k9rm`, `mjolnir-migo`, both out (steer 4; design D9); bug `mjolnir-08hs.34`, the allocator's fallback address, and bug `mjolnir-08hs.35`, a registry write that commits after its lock, each out with its premise stated (steer 26, 37; design D1).

## User journey & surfaces

No new UI because the deployer keeps the one progress line of today, and it now says what the deploy observed: the route is not confirmed; or the publication is confirmed and the name is not verified at the new VM; or the route is confirmed and the previous VM was not stopped, and why; or a stop may have been sent and was not seen to end cleanly (design D7). For a distinct displaced VM the deploy's result, and the last line of the deploy API's answer, gain three fields beside `route` and `route_detail`. A first deploy and a redeploy onto the same VM read as they do today (steer 12).

## Out of scope

- Everything the two sibling changes do: the socket, the client, confirmation, the veto's question, typed rows.
- The domain edit and every registry write (`add-domain-edit-on-current-row`).
- (Third text, 2026-12-31.) The registry's load and what an incomplete one does (`add-registry-complete-load`).
- The route reconciler and the publisher.
- `Mjolnir.VM.stop/1`, `mj kill`, and the immediate cutover of an app without a routed domain.
- Stopping a kept VM later (`mjolnir-migo`); a VM adopted before its deploy committed (`mjolnir-k9rm`); the inference path's missing look at the gateway (node `mjolnir-08hs.7`); the `[[cert]]` editor itself (node `mjolnir-08hs.8`); a guard in the activation against a restart under a sticky state of the certificate store (`mjolnir-08hs.24`).
