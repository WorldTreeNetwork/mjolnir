# add-domain-edit-on-current-row

> **ACTIVE BUILD**

> **Contract, second text of this change (2026-12-31), after advise round 1 (send-back, eight points) and steer 7 to 9; not yet reviewed again.** Split out of `add-serialised-vm-stop` by steer 1. The first text of this change is commit `ce2140bc`. No fork is open; one `decision` is reported with this text (design D6). Written against `main` at `d9698991`, whose code is that of `0bf37fbb`. Amended places carry "(second text, 2026-12-31)".

> **Third text (2026-12-31), after advise round 2 (send-back, seven points) and steer 10 to 13; not yet reviewed again.** A small amendment of `design.md`, `tasks.md` and the spec delta, marked "(third text, 2026-12-31)"; nothing else in this file changed. No fork is open and no `decision` is reported with it.

> **Fifth text (2026-12-31), after advise rounds 3 and 4 and steer 14 and 15; not yet reviewed again.** `deploy/registry.ex` stays compared with `87eec25f` by permitted hunks (design D3). In this file only the "Tests" line of the impact changed. One fork is reported with this text (design D3, hunk P4).

> **Sixth text (2026-12-31), after advise round 5 and steer 16; not yet reviewed again.** The fork is decided (hunk P4 as written). One mutant and its test changed (design D3, the writer on `put`'s path); nothing in this file changed otherwise. No fork is open.

> **Seventh text (2026-12-31), after advise round 6 and steer 17; not yet reviewed again.** Design D6 and the rollout tasks are rewritten: the rollout's rules are those of `add-registry-complete-load`, design D6, by reference. In this file only the "Order" line changed. No fork is open.

**Rigor:** architecture (registry writes, authorisation of a write)
**Capability:** app-domain-edit (new)
**Node:** `mjolnir-08hs.28`

## Why

Setting or removing an app's custom domain reads the app's registry row, and later writes a whole row back from what it read, the service VM among it. When a deploy replaces the app's VM in between, the edit puts the displaced VM back into the registry after the deploy has stopped it: the name loses its route and the new VM runs unnamed. The edit is also authorised against the row the router read, not the row it changes, so an owner who lost the app in between can still edit it. And every edit erases the four guest fields of a microkernel app. The schedule, step by step, is in design D1.

A wrong write here takes a live site down, and no question to the gateway can prevent it: the fault is in what the controller writes.

## What

One operation in the registry, `Registry.set_domain/4`, that changes the domain of the row as it is at that moment, after applying the app policy to that row for the requesting actor, and after checking that the file it replaces is still that app's (design D1). The two domain functions and the router use it. Nothing else changes: not the stop of a previous VM, not the other writers of rows, not the file format (design D2).

## Facts this contract rests on

Checked in the code at `d9698991`. Paths are under `lib/mjolnir/`. Advise round 1 confirmed facts 1 and 4 to 9 and found 2 and 3 wrong as stated; both are restated.

1. A domain edit reads the row and later writes a full row of seven fields from what it read, with no lock: `api/domains.ex:84–90`, `126–133`, `260–271`.
2. (Second text, 2026-12-31.) A deploy that displaced a VM asks before it stops only on the routed path: the stored row has a domain and routes are enabled (`deploy/runtime.ex:507–509`). There, after its other guards, it reads the VM's count and the registry's epoch last and stops the VM only when both are those of its write (`runtime.ex:586–626`, `732–746`). Without a domain, or with routes disabled, it stops the VM at once and reads neither (`runtime.ex:510–513`, `885–895`). A write raises the count of the VM its row names inside the registry process: `deploy/registry.ex:147–157`, `249–254`.
3. (Second text, 2026-12-31.) `Registry.put/2` writes `nil` for each of the four guest attributes it is not given (`registry.ex:226–229`), and the edit gives it none (`domains.ex:260–271`), so the edit erases `guest_kind`, `guest_pin`, `image_digest` and `image_path`. The domain is treated otherwise: a `put` that omits it inherits the row's, and one that gives `nil` clears it (`registry.ex:212–215`).
4. The router authorises a domain edit against a row it reads first and discards (`api/authz.ex:117–135`), and is the only caller of the two functions in `lib` (`api/router.ex:1725`, `1771`).
5. The 404 of a refused authorisation and of a missing app have the same body: `authz.ex:196–201`, `router.ex:1729–1730`, `1775–1776`.
6. The app policy is one pure function of the action, the actor and the row: `policy/app.ex:51–80`. The operator on the unix socket is allowed first, a Sites token is refused, a row without an owner is closed to users.
7. An operator's forced adoption can give an app another owner: `api/adopt.ex:57–66`.
8. `test/mjolnir/gateway/veto_test.exs:21–30` holds `deploy/registry.ex` and `api/domains.ex` byte-equal to `87eec25f`; `:68–106` holds the router equal outside the hunks of the certificate store.
9. The controller half of `remove-elixir-gateway-parser` is on `main` and not yet deployed (`../archive/2026-12-31-remove-elixir-gateway-parser/rollout.md`, A2).
10. (Second text, 2026-12-31.) The registry's table is keyed by the exact app name and its files by the name in lower case with other characters replaced (`registry.ex:147–155`, `311–318`), and `Shop` and `shop` both pass the validation of an app name (`api/validation.ex:22–36`). Two such apps are two rows and one file.

## Impact

- Capabilities: ADDED `app-domain-edit`.
- Code: `lib/mjolnir/deploy/registry.ex` (the operation, and one start option for tests), `lib/mjolnir/api/domains.ex`, `lib/mjolnir/api/router.ex` (two calls).
- Tests (fifth text, 2026-12-31; steer 14): `test/mjolnir/gateway/veto_test.exs` loses the entry of `api/domains.ex` in its byte comparison, on the condition of steer 2, and gains two router hunks. `deploy/registry.ex` stays compared with `87eec25f`, outside this change's permitted hunks and those of `add-registry-complete-load` (design D3). The earlier texts had both files leave the comparison.
- Not edited: `lib/mjolnir/deploy/runtime.ex`, `lib/mjolnir/vm.ex`, `lib/mjolnir/deploy/vm_lock.ex`, `lib/mjolnir/api/adopt.ex`, everything under `lib/mjolnir/gateway/`, the gateway, the deploy scripts.
- Order: deployed after A3 of `remove-elixir-gateway-parser`, not before `add-registry-complete-load` (after it or in the same controller deploy), and before `add-serialised-vm-stop`, whose argument about a later publication relies on design D1 here. Deployed only under the rules of `../archive/2026-12-31-add-registry-complete-load/rollout-plan.md`, which bind here by reference, and not before that plan is accepted (seventh text, 2026-12-31; steer 7, steer 17; design D6).

## User journey & surfaces

No new UI because the two API calls keep their requests and their answers. (Second text, 2026-12-31.) An edit that reaches the write for someone who may no longer edit the app gets the 404 of an app that is not found, as a request for another tenant's app does; a request that fails an earlier check of the name gets that check's answer, as today (design D1, "The order of the refusals does not change"). An owner's edit that overlaps a deploy now lands on the deployed row. An edit of an app whose registry file is held by an app of a colliding name gets the 500 of a failed write, which names nothing (design D1, step 4).

## Out of scope

- The stop of a previous VM, its lock and its time bound (`add-serialised-vm-stop`).
- The other writers of registry rows: the guest fields an adoption erases (bead `mjolnir-08hs.29`), two app names that share a file in a deploy or an adoption (bead `mjolnir-08hs.30`), and a VM adopted before its deploy committed (`mjolnir-k9rm`). Design D2.
- A guard in the activation against a restart under a sticky state of the certificate store (bead `mjolnir-08hs.24`; design D6).
- A fence against a row deleted and created again by the same owner (design D1).
- Certificates for the edited domain, and the validation of the name.
