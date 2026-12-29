# add-serialised-vm-stop

> **PENDING**

> **PROVISIONAL. Not reviewed.** Split out of `add-gateway-serving-query` on 2026-12-29, after that change's third review (steer point 16 there, DECISION 14 on `mjolnir-08hs`). The design, tasks and spec delta here are the text of that change's revision 3 (commit `47784ee3`), moved and not reworked. Three reviews found open problems in it; they are listed in `design.md` under "Owed from the reviews" and are not solved. Nobody should build from this draft.

**Rigor:** architecture (deploy cutover, registry writes)
**Capability:** serialised-vm-stop (new)
**Node:** `mjolnir-08hs.9`

## Why

When a deploy replaces an app's VM, it stops the previous VM once the gateway routes the app's domain to the new one. Between the deploy's last look at the gateway and the stop, the controller itself, and others, can change what is routed. These sequences exist in the controller of commit `87eec25f`, and no read-only question to the gateway closes them:

- a later publication of the controller supersedes the evidence before the stop is sent;
- a domain edit that read the app's row before the deploy writes a displaced VM back into the registry afterwards, and it is authorised against the row it read, not the row it changes;
- a certificate install that read the gateway's base file earlier writes that older file back after the deploy's checks;
- a stop whose wait times out is still in the VM's mailbox and takes effect later.

`add-gateway-serving-query` narrows the distance between the last look and the stop with one more question to the gateway. It does not exclude anything. This change is where exclusion belongs.

## What

Provisional, as drafted in revision 3 of the parent change:

1. The stop of a previous VM is decided in one step of the route reconciler, the one process that starts publications, on evidence taken in that step, and sending the stop is the decision (design D14).
2. Setting or removing an app's domain changes the registry row as it is at that moment, and only when the policy allows the requesting actor that action on that row (design D15).

Whether these two mechanisms are the right ones is open. The reviews of the parent change found that the first one loses a check the deployed code makes, cannot bound its own duration, and does not say whose confirmation governs a delayed stop.

## Impact

- Capabilities: ADDED `serialised-vm-stop`.
- Code, as drafted: `lib/mjolnir/gateway/route_reconciler.ex`, `lib/mjolnir/deploy/runtime.ex`, `lib/mjolnir/deploy/registry.ex`, `lib/mjolnir/api/domains.ex`, `lib/mjolnir/api/router.ex`, `lib/mjolnir/vm.ex`. If base-file writes are serialised with the stop: `lib/mjolnir/gateway/certs.ex`, `lib/mjolnir/gateway/base_file.ex`.
- Depends on: `add-gateway-serving-query` being live (the `Serving` client, the path word of a confirmed publication). Simpler after `mjolnir-08hs.8` (certificate handover) has removed the controller's editor of `[[cert]]` blocks, which is the writer behind the third sequence above.
- Related: `mjolnir-k9rm` (a VM adopted before its deploy committed), `mjolnir-migo` (a kept VM is never stopped later).

## User journey & surfaces

No new UI because the deploy output keeps its existing lines: a stopped previous VM is silent, and a kept one, or one whose stop was sent and not seen to finish, is reported with the existing line that names it as possibly still running. A domain edit by someone who no longer may edit the app gets the existing 404 of an app that is not found.

## Out of scope

- Everything `add-gateway-serving-query` does: the socket, the client, confirmation by the gateway's answer, the veto before the stop, the unchanged pass.
- Stopping a kept VM later (`mjolnir-migo`) and a VM adopted before its deploy committed (`mjolnir-k9rm`), unless the orchestrator moves them here.
