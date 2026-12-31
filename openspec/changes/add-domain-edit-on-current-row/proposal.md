# add-domain-edit-on-current-row

> **PENDING**

> **Contract, second text (2026-12-31), not yet reviewed.** Split out of `add-serialised-vm-stop` by steer point 1 of that change (`../add-serialised-vm-stop/steer.md`; DECISION 50 on `mjolnir-08hs`). It is Part A of that change's first text (commit `c0dcf4ca`), made to stand alone. No fork is open. Written against `main` at `0bf37fbb`.

**Rigor:** architecture (registry writes, authorisation of a write)
**Capability:** app-domain-edit (new)
**Node:** `mjolnir-08hs.28`

## Why

Setting or removing an app's custom domain reads the app's registry row, and later writes a whole row back from what it read, the service VM among it. When a deploy replaces the app's VM in between, the edit puts the displaced VM back into the registry after the deploy has stopped it: the name loses its route and the new VM runs unnamed. The edit is also authorised against the row the router read, not the row it changes, so an owner who lost the app in between can still edit it. And every edit erases the four guest fields of a microkernel app. The schedule, step by step, is in design D1.

A wrong write here takes a live site down, and no question to the gateway can prevent it: the fault is in what the controller writes.

## What

One operation in the registry, `Registry.set_domain/4`, that changes the domain of the row as it is at that moment, after applying the app policy to that row for the requesting actor (design D1). The two domain functions and the router use it. Nothing else changes: not the stop of a previous VM, not the other writers of rows, not the file format (design D2).

## Facts this contract rests on

Checked in the code at `0bf37fbb`. Paths are under `lib/mjolnir/`.

1. A domain edit reads the row and later writes a full row of seven fields from what it read, with no lock: `api/domains.ex:84–90`, `126–133`, `260–271`.
2. A deploy that displaced a VM reads that VM's count last and stops the VM when the count has not moved: `deploy/runtime.ex:610–619`, `732–746`. A write raises the count of the VM its row names inside the registry process: `deploy/registry.ex:147–157`, `249–254`.
3. `Registry.put/2` takes an absent field as empty (`registry.ex:217–231`), and the edit gives it no guest field (`domains.ex:260–271`), so the edit erases `guest_kind`, `guest_pin`, `image_digest` and `image_path`.
4. The router authorises a domain edit against a row it reads first and discards (`api/authz.ex:117–135`), and is the only caller of the two functions in `lib` (`api/router.ex:1725`, `1771`).
5. The 404 of a refused authorisation and of a missing app have the same body: `authz.ex:196–201`, `router.ex:1730`, `1776`.
6. The app policy is one pure function of the action, the actor and the row: `policy/app.ex:51–76`. The operator on the unix socket is allowed first, a Sites token is refused, a row without an owner is closed to users.
7. An operator's forced adoption can give an app another owner: `api/adopt.ex:57–66`.
8. `test/mjolnir/gateway/veto_test.exs:21–30` holds `deploy/registry.ex` and `api/domains.ex` byte-equal to `87eec25f`; `:68` holds the router equal outside the hunks of the certificate store.
9. The controller half of `remove-elixir-gateway-parser` is on `main` and not yet deployed (`../remove-elixir-gateway-parser/rollout.md`, A2).

## Impact

- Capabilities: ADDED `app-domain-edit`.
- Code: `lib/mjolnir/deploy/registry.ex`, `lib/mjolnir/api/domains.ex`, `lib/mjolnir/api/router.ex` (two calls).
- Tests: `test/mjolnir/gateway/veto_test.exs` loses two entries of its byte comparison and gains two router hunks, on the condition of steer point 5 (design D3).
- Not edited: `lib/mjolnir/deploy/runtime.ex`, `lib/mjolnir/vm.ex`, `lib/mjolnir/deploy/vm_lock.ex`, `lib/mjolnir/api/adopt.ex`, everything under `lib/mjolnir/gateway/`, the gateway.
- Order: deployed after A3 of `remove-elixir-gateway-parser` and before `add-serialised-vm-stop`, whose argument about a later publication relies on design D1 here.

## User journey & surfaces

No new UI because the two API calls keep their requests and their answers. An edit by someone who may no longer edit the app gets the 404 of an app that is not found, as a request for another tenant's app does. An owner's edit that overlaps a deploy now lands on the deployed row.

## Out of scope

- The stop of a previous VM, its lock and its time bound (`add-serialised-vm-stop`).
- The other writers of registry rows, including the guest fields an adoption erases (design D2, point 2), and a VM adopted before its deploy committed (`mjolnir-k9rm`).
- Certificates for the edited domain, and the validation of the name.
