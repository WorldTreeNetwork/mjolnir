# Steer: add-one-certificate-store

Decisions by the orchestrator of campaign `mjolnir-08hs` (2026-12-29), on the four points the contract's author raised. The human granted the orchestrator decisions inside the epic's goal; each is also a DECISION line on bead `mjolnir-08hs`.

1. (orchestrator) **Manual certificates stay operator `[[cert]]` blocks.** DECISION 2 said the store records `manual` as an owner. The design's reading is accepted: the word is reserved in the `owner` vocabulary, and no import command is built. An origin certificate has several names, an import would be a second writer, and the deployed binary `899b72c6` understands `[[cert]]`, which keeps rollback simple.
2. (orchestrator) **Eleven names, not six, is right.** ADR 0024 D1 orders an exact base name even under a wildcard, and this change does not reopen it. With the pin removed, production orders five more certificates, all in a zone the Cloudflare token can write. Removing the pin is a named rollout step with its own undo, not a side effect.
3. (orchestrator) **The `certificates` operation is added to the serving socket by this change**, as an ADDED requirement on capability `gateway-serving-query`. Change `add-gateway-serving-query` keeps its one operation and states that later changes may add read-only operations; it never gains one that changes anything. This change is built and folded after that one.
4. (orchestrator) **ADR number:** `docs/decisions/0026`.
