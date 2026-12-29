# Steer: add-gateway-serving-query

Decisions by the orchestrator of campaign `mjolnir-08hs` (2026-12-29), on the five points the contract's author raised. The human granted the orchestrator decisions inside the epic's goal; each is also a DECISION line on bead `mjolnir-08hs`.

1. (orchestrator) **Nothing is deleted in this change.** The marker, the publication id and the digest comparison stay for one release, as design D12 says. Their removal is node `mjolnir-08hs.7` `remove-gateway-route-inference`, which may start only after this change has been live on production for one release. Task R3 is done by that bead.
2. (orchestrator) **`settle` stays.** Only the confirmation moves to the socket. The check before the rename cannot be answered by a gateway that has not loaded the file.
3. (orchestrator) **The setting with three values stays** (`auto`, `off`, `required`). A rollback of the controller's behaviour by one line in `/etc/mjolnir/env` is worth the extra configuration.
4. (orchestrator) **The stop asks the gateway again** (D9). It is inside the goal: the controller decides on what the gateway serves at that instant.
5. (orchestrator) **ADR number:** this change takes `docs/decisions/0025`. Change `add-one-certificate-store` takes `0026`.
