# add-registry-complete-load

> **ACTIVE BUILD**

> **Contract, second text (2026-12-31), after advise round 1 (send-back, seven points) and steer 8 to 12; not yet reviewed again.** Split out of `add-serialised-vm-stop` (node `mjolnir-08hs.9`) by point 15 of that change's `steer.md`; it ships first. The first text is commit `41aa736e`. The code is that of `0bf37fbb`. Amended places carry "(second text, 2026-12-31)". No fork is open.

> **Third text (2026-12-31), after advise round 2 (send-back, five points, all in the rollout and the recovery) and steer 14 to 20; not yet reviewed again.** The rule is confirmed and unchanged. The rollout of design D6 is rewritten; the operator's repair procedure left this contract for bead `mjolnir-08hs.33`. No fork is open.

> **Fourth text (2026-12-31), after advise round 3 and steer 21 and 22; not yet reviewed again.** The rollout left the contract for [`rollout-plan.md`](rollout-plan.md), which is advised and accepted by itself and serves three changes. The rule, its tests and the spec delta are unchanged. No fork is open.

**Rigor:** architecture (deploy cutover, VM stop)
**Capability:** registry-complete-load (new)
**Node:** `mjolnir-08hs.31`

## Why

(Second text, 2026-12-31: said of routed deploys only.) When a routed deploy replaces an app's VM, it stops the previous VM only if no other app's row names it and no row has come to name it since. Both are read from the deploy registry's table. The table is built at a start from one file per app, and a file that cannot be read or decoded is skipped with a warning. After such a start the table says less than the stored records do, and a routed deploy can stop a VM that a skipped record names. The wrong stop is reachable on today's controller. The schedule is in design D2.

## What

A registry records at its start whether every stored record was loaded. When not, it answers no write count until it is started again with a complete load, and a routed deploy that cannot read the count sends no stop to its previous VM, as it already does today for any failed read (design D1). Only `lib/mjolnir/deploy/registry.ex` is edited. A deploy without a routed domain is not reached (design D2).

## Facts this contract rests on

Checked in the code of `0bf37fbb`. Paths are under `lib/mjolnir/`. Advise round 1 confirmed all but Fact 4, which is corrected (second text, 2026-12-31).

1. A start of the registry creates its directory when absent, lists it, and loads each file whose name ends in `.json`. A file that cannot be read, is not JSON or is no valid record is skipped with the warning `Deploy.Registry skipping <path>: <problem>`, and the start goes on (`deploy/registry.ex:140–141`, `383–411`). A listing that fails with anything but "does not exist" logs `Deploy.Registry could not list …` and leaves an empty table (`:393–394`). Nothing records either.
2. `Registry.generation/1`, when it answers, answers `{:ok, %{count, epoch}}`: the count of writes whose row names that VM, zero when there is none, and a reference made at the start (`registry.ex:121–125`, `143`, `184–186`).
3. Its only reader in `lib` is the routed cutover: `deploy/runtime.ex:619`, `732–746`. It is read last among the conditions, under the previous VM's lock (`:610–620`), and any answer but a matching count and epoch, and any exit, keeps the previous VM (`:740–745`, `:622–625`).
4. (Second text, 2026-12-31.) Whether something else names the displaced VM is computed at the write, over the rows of the table and the configured extra domains (`registry.ex:256–303`). Only the routed cutover looks at the result (`runtime.ex:606–607`).
5. A deploy whose row has no stored domain, and any deploy with routes disabled, stops a distinct previous VM at once and reads neither (`runtime.ex:507–514`, `582–584`, `874–895`).
6. The registry is restarted by a supervisor of its own, apart from everything else (`deploy/supervisor.ex:24–29`). A later start can therefore load a file an earlier one skipped.
7. A distinct previous VM kept by the routed cutover is reported as "the route is not confirmed; previous VM … may still be running", with `route: "pending"` (`runtime.ex:782–809`, `861–863`).
8. `test/mjolnir/gateway/veto_test.exs:21–30` holds `deploy/registry.ex` byte-equal to commit `87eec25f`. `add-domain-edit-on-current-row` edits the same file and keeps it compared, with permitted hunks (second text, 2026-12-31).

## Impact

- Capabilities: ADDED `registry-complete-load`.
- Code: `lib/mjolnir/deploy/registry.ex`.
- Tests: `test/mjolnir/gateway/veto_test.exs` compares `deploy/registry.ex` with `87eec25f` outside this change's hunks (design D3); new tests of the rule (design D4).
- Not edited: `lib/mjolnir/deploy/runtime.ex`, `vm.ex`, `deploy/vm_lock.ex`, `api/domains.ex`, the router, the gateway, the deploy scripts.
- Depends on: the controller half of `remove-elixir-gateway-parser` being deployed and recorded (`rollout-plan.md`, "Order"). On no code of `add-domain-edit-on-current-row`; the two meet in one test file and on one line of `init/1` (design D3).
- Relied on by: `add-serialised-vm-stop`, whose argument about later publications needs a registry that loaded completely, and which gives the kept VM its word and its sentence.

## User journey & surfaces

No new UI because nothing is added to what a deployer reads. On a host where every registry file loads, nothing changes. On a host with a file that cannot be loaded, a routed redeploy sends no stop to its previous VM and says so in the sentence of today, which names no reason (steer 6); the journal says why at the registry's start. Repairing such a registry is bead `mjolnir-08hs.33` and no part of this change (third text, 2026-12-31; steer 14).

## Out of scope

- The word and the sentence for a VM kept for this reason, and everything else about the stop decision (`add-serialised-vm-stop`).
- (Second text, 2026-12-31.) The immediate stop of a deploy without a stored domain or with routes disabled (bead `mjolnir-08hs.32`); a kept VM that nothing stops later (`mjolnir-migo`); what a complete load does not detect (design D2).
- Repairing a registry, during a rollout or at any other time (steer 10, 14; `rollout-plan.md`, "A finding"; bead `mjolnir-08hs.33`).
- A guard in the activation against a restart under a sticky state of the certificate store (`mjolnir-08hs.24`).
