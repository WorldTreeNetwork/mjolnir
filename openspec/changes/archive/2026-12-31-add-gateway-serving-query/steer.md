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

## After review round 3 (2026-12-29)

Round 3 (`reviews/2026-12-29-advise-3.md`) found five must-fix items. Three of them (the missing final process check, whose confirmation path governs a delayed stop, the unbounded operations inside the stop step) exist only because this change moved the stop into the route reconciler, and the fourth is another controller race that exists today. Three rounds show that rebuilding the stop inside this change does not converge. The orchestrator therefore reverses its own DECISION 6 and returns the change to its goal.

16. (orchestrator) **The stop is not moved and not rebuilt in this change.** D14 (the stop as a step of the reconciler) and D15 (the domain edit on the current row) leave this change. They become the provisional draft of change `add-serialised-vm-stop`, bead `mjolnir-08hs.9`. The races they were to close are listed as Excluded here and are owned by that bead.
17. (orchestrator) **What this change does to the stop, exactly.** The deploy's stop stays where it is in the controller of commit 87eec25f, in the same process, under the same lock, with every predicate evaluated by the same code on the same kind of input (the publication's `config check` body, the registry count, the registered process). Two things change and nothing else:
    - *How a publication is confirmed as applied.* The comparison of the check's digest with the `applied-config` marker file is replaced, on the socket path, by the gateway's answer: a generation above the count noted after the rename (or another instance, re-baselined), at rest, and a digest equal to the check's digest, so that the checked body still describes what the gateway loaded, as it does today. The publication id comment and the marker stay written for the fallback.
    - *One added veto.* Immediately before the stop is sent, at the place where the deployed code does its last checks, the deploy asks the socket once more (only if its publication was confirmed by the socket). The stop goes ahead only if the answer is valid and shows the domain served by the new VM's endpoint and no route to the previous VM's address. No answer, a bad answer or a busy gateway keeps the VM. This veto can only keep a VM that the deployed predicates would stop; it never replaces one of them.
18. (orchestrator) **Promise (a) then holds by construction**: every deployed stop condition is still evaluated, unchanged, and the applied-proof is at least as current. Promise (b) shrinks to the sequences the socket itself closes: a marker that is stale or late, a file changed between check and reload, a reload that was never caused by this publication, an apex missing for one read of the marker path, deadline accounting between confirmation and stop (the veto), and the unchanged pass of D10.
19. (orchestrator) **Round-3 item 5** (backend text longer than 1,024 bytes; honest answers beyond the frame or heap budget) is fixed here: say which limits define compatibility, never drop a declaration to fit, and give the safe unavailable result. Round-3 item 1's port-zero and IPv6-scope differences disappear because the predicates run on the check body as they do today; say so and keep a test.

## After amend 3 (2026-12-29)

20. (orchestrator) **The digest tie and its consequences are accepted.** On the socket path the fresh `config check` and the controller's backend parser still run, and confirmation still rests on that check; the earlier claims "no process after the rename" and "no backend text parsed" are withdrawn. The closed sequences are the six of the design (T1 to T6). "A file changed between check and reload" and "an apex missing for one read" are handled as they are today.
21. (orchestrator) **Moving the stop conditions onto the gateway's typed answer** (which is what lets the fresh check and the Elixir parser go) belongs to node `mjolnir-08hs.4` retire-elixir-gateway-parser. Node `mjolnir-08hs.7` then removes the marker and its branch.
22. (orchestrator) **Accepted as designed:** D10's seventh condition (the answer's digest equals the digest of that pass's check); the veto asks once and keeps on a busy gateway, another instance or a refused reload, with rollout step 3 counting keeps by reason; the publication-id check stays on the socket path; the client entry point is `Serving.ask/2`, which answers inside its bounded process and returns a small head.

## After review round 4 (2026-12-29)

Round 4 (`reviews/2026-12-29-advise-4.md`) found promise (a) true for normal publications, the veto purely additive, and the six closed sequences sound. One must-fix remains.

23. (orchestrator) **The unchanged pass (D10) keeps the deployed order of observation.** After the gateway's snapshot is taken, the pass runs a fresh `config check`; the result is `unchanged` only if that check's digest equals the answer's digest, and the body handed to a waiting deploy is the body of that later check. This is done on every unchanged pass, with or without a waiting deploy, so there is one path. A pass that fails this takes the normal path (write, reload, confirm).
24. (orchestrator) **Test T3 must fail when the counter comparison is removed**, as the review specifies.
25. (orchestrator) **Veto keeps are counted by reason** in the rollout (step 3) and reported to the owner; a VM kept by a transient veto is not stopped later by this change (`mjolnir-migo`).

## Accepted (2026-12-29)

26. (orchestrator) **Round 5 accepts the contract** (`reviews/2026-12-29-advise-5.md`). ACTIVE BUILD. The builder reads that review's four "Builder must watch" items together with the Watch lines in `tasks.md`: keep C3's exceptions auditable; separate the C5a deadline and success runs; observe the actual reads in C5f; follow D10's seven explicit conditions over the explanatory shorthand.
27. (owner) **Production deploys are granted** for this epic: "yeah deploy each change once it's accepted & tested." (Duke, 2026-12-29). The orchestrator deploys this change after the code review accepts and the Linux tests pass, with the rollback prepared first.
