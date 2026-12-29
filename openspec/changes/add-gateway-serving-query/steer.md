# Steer: add-gateway-serving-query

Decisions by the orchestrator of campaign `mjolnir-08hs` (2026-12-29), on the five points the contract's author raised. The human granted the orchestrator decisions inside the epic's goal; each is also a DECISION line on bead `mjolnir-08hs`.

1. (orchestrator) **Nothing is deleted in this change.** The marker, the publication id and the digest comparison stay for one release, as design D12 says. Their removal is node `mjolnir-08hs.7` `remove-gateway-route-inference`, which may start only after this change has been live on production for one release. Task R3 is done by that bead.
2. (orchestrator) **`settle` stays.** Only the confirmation moves to the socket. The check before the rename cannot be answered by a gateway that has not loaded the file.
3. (orchestrator) **The setting with three values stays** (`auto`, `off`, `required`). A rollback of the controller's behaviour by one line in `/etc/mjolnir/env` is worth the extra configuration.
4. (orchestrator) **The stop asks the gateway again** (D9). It is inside the goal: the controller decides on what the gateway serves at that instant.
5. (orchestrator) **ADR number:** this change takes `docs/decisions/0025`. Change `add-one-certificate-store` takes `0026`.

## After review round 1 (2026-12-29)

6. (orchestrator) **Races fixed here** (DECISION 6): the stop decision is serialised with publication start, stale domain edits cannot write a displaced VM back, and the controller verifies the answering peer.
7. (orchestrator) **A kept VM is not stopped later by this change** (DECISION 9). Bead `mjolnir-migo` owns that. The reconciler may be held about 12 seconds per stop in the worst case.
8. (orchestrator) **The setting `off` governs publication confirmation only.** Design D11 says of `off` "The socket is never asked, also not in step 2"; that sentence is about confirming a publication. Other read-only operations added later (the `certificates` operation of `add-one-certificate-store`) still ask the socket under `off`. The next edit of design.md scopes the sentence.

## After review round 2 (2026-12-29)

Round 2 (`reviews/2026-12-29-advise-2.md`) settled four of the eight round-1 items and raised eight new ones. Several are races in the controller that exist today and that no read-only query can close. The orchestrator therefore fixes what the change promises, so the contract can be judged against a bounded claim.

9. (orchestrator) **What this change promises.** Two things. First, it is never weaker than the deployed controller: on any sequence of events where the controller of commit 87eec25f keeps the previous VM, this one keeps it. Second, it closes a named list of sequences (design D13 plus the items taken below). It does not promise that no sequence of events at all can stop a VM that is still routed; the spec says so, and lists what is excluded.
10. (orchestrator) **Taken in this change** (round-2 items 1, 2, 4, 6, 7, 8):
    - Item 1: the stop needs, besides the live answer at rest, that the configuration on disk holds no route to the previous VM's address (one `config check` inside the stop step, also on the inference path, where the marker is read again). A reload by anyone then loads nothing that points at the previous VM unless a file changes after the check.
    - Item 2: dispatch of the stop is the irreversible decision. Before dispatch a failure keeps the VM. After dispatch the outcome is unknown: the existing "may still be running" result is reported, the stop is never replayed, and the exclusion covers up to dispatch. Requests are bound to one incarnation of the reconciler; a caller that loses the reconciler gets a bounded pending result that names the VM.
    - Item 4: the edit of D15 carries the authorised actor and applies the existing policy to the current row inside the registry.
    - Item 6: bind, listen and cleanup of the socket path are done under an exclusive lock file in the runtime directory. The spec promises mode 0600 from bind and the kernel user-id check; it does not promise that the directory is unreachable for the group.
    - Item 7: the schema covers everything the loader accepts, including the `sites` fallthrough and long joined hostnames, and rejects impossible answers as the review lists them.
    - Item 8: the rehearsal forces a leftover socket instead of expecting one.
11. (orchestrator) **Stated limits, not fixed here.**
    - Item 3 (a new VM adopted by an operator before its deploy commits): bead `mjolnir-k9rm`.
    - Item 5, first part (peer identity across process-id reuse with an inherited listener): the proof holds under the unit invariant, which the contract states and the rollout checks: the gateway starts no process that keeps the listening socket (close-on-exec on the listener), default KillMode, no `Delegate=`. No pidfd mechanism is required. What is trusted is every process in the gateway unit's control group.
    - Item 5, second part (who wrote the marker on the inference path): stated as the weaker guarantee of the fallback; it is today's guarantee and goes away with the inference (`mjolnir-08hs.7`).
    - A file saved after the stop step's check, by an operator or any tool outside the controller.
    - A VM kept and not stopped later (`mjolnir-migo`); guest health, connection draining and address reuse.
12. (orchestrator) **Can-follow items of round 2** go into tasks where they are a test line or a bound (1, 3, 4); 2 and 5 are documented.

## After amend 2 (2026-12-29)

13. (orchestrator) **Reading of point 9, first promise.** "Never weaker" is stated over conditions, not over schedules: every condition the controller of commit 87eec25f requires before it stops a previous VM is still required, on evidence at least as current. On the socket path a deploy that the old controller kept only because its marker arrived late may now complete; that is intended and is not a weakening. On the inference path and under `off` the property holds literally.
14. (orchestrator) **The stop step may hold the reconciler up to 16 seconds** in the worst case (1 s lock, 2 s check, 1 s gateway, 2 s registry, up to 10 s stop wait). This replaces "about 12 seconds" in point 7.
15. (orchestrator) **Refusal kinds `listen` and `missing` are dropped** because today's gateway applies a listener change with a warning and reports a missing base file as invalid. The gateway exiting when its publisher ends is bead `mjolnir-zbz1`.
