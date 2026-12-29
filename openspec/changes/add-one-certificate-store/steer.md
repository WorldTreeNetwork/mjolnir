# Steer: add-one-certificate-store

Decisions by the orchestrator of campaign `mjolnir-08hs` (2026-12-29), on the four points the contract's author raised. The human granted the orchestrator decisions inside the epic's goal; each is also a DECISION line on bead `mjolnir-08hs`.

1. (orchestrator) **Manual certificates stay operator `[[cert]]` blocks.** DECISION 2 said the store records `manual` as an owner. The design's reading is accepted: the word is reserved in the `owner` vocabulary, and no import command is built. An origin certificate has several names, an import would be a second writer, and the deployed binary `899b72c6` understands `[[cert]]`, which keeps rollback simple.
2. (orchestrator) **Eleven names, not six, is right.** ADR 0024 D1 orders an exact base name even under a wildcard, and this change does not reopen it. With the pin removed, production orders five more certificates, all in a zone the Cloudflare token can write. Removing the pin is a named rollout step with its own undo, not a side effect.
3. (orchestrator) **The `certificates` operation is added to the serving socket by this change**, as an ADDED requirement on capability `gateway-serving-query`. Change `add-gateway-serving-query` keeps its one operation and states that later changes may add read-only operations; it never gains one that changes anything. This change is built and folded after that one.
4. (orchestrator) **ADR number:** `docs/decisions/0026`.

## After review round 1 (2026-12-29)

5. (orchestrator) **Limits, renewal during rollout, rollback** (DECISION 7 on the root bead): the first-issue limit is ten orders in any sixty minutes, counted in memory and promised within one process lifetime; the old nightly renewal runs until the handoff; new certificate installs are frozen for a bounded window instead of a per-host rollback manifest.
6. (orchestrator) **`MJOLNIR_CERT_INSTALLS` unset means `open`.** A default of `frozen` would make every new host refuse installs until someone finds the setting. The rollout sets `frozen` explicitly before the handoff, and the handoff does not proceed until the running controller reports that it is frozen.
7. (orchestrator) **The new controller is activated at the handoff itself.** One code path per release; a rollback of certificate behaviour restores the saved controller release and the handoff base file together.
8. (orchestrator) **A failed name is retried when its recorded wait ends** (one hour doubling to a day), for DNS-01 names too, in place of the twelve-hour tick.

## After review round 2 (2026-12-29)

9. (orchestrator) **The change is split**, as the second review recommends. This change, `add-one-certificate-store`, keeps: the gateway's issuer placing HTTP-01 orders for requested names into the store, authority and provenance, the requests file and its reconciliation, the `certificates` operation, and the API projection. The existing renewal (the nightly timer, `cert issue`, `[[cert]]` editing in `certs.ex`) stays untouched and keeps serving every existing certificate. On production the new path is admitted only for proof names named by the operator, until the second change.
10. (orchestrator) **Second change: `add-certificate-handover`** (bead `mjolnir-08hs.8`). It holds `cert adopt`, the handoff H1 to H5, the install freeze, procedure RB, retirement of the timer and the removal of the `[[cert]]` editor. It stays a provisional draft until this change has issued and renewed proof names on production. Round-2 items 5 to 9 belong to it.
11. (orchestrator) **Round-2 items 1 to 4 are fixed in this change.**

## After amend 3 (2026-12-29)

12. (orchestrator) **The allow-list is `MJOLNIR_CERT_STORE_NAMES`** as design D9 has it: exact hostnames, at most 16, read at controller start, empty by default. It gates admission and reads, never renewal.
13. (orchestrator) **A proof name is taken out by an operator call** to `CertRequests.withdraw/1`; no API route and no automatic deletion of the stored directory. The three rollback rows of D10 are accepted, including that a rollback to the saved gateway binary stops renewal of proof names and bounds them to the life of their certificate.
14. (orchestrator) **No Let's Encrypt staging leg for HTTP-01.** The production gateway answers every challenge path itself and has one ACME directory. Acceptance is the stand-in CA in the tests, then a proof name issued by Let's Encrypt production on the production gateway.
15. (orchestrator) **Renewal against the stand-in CA is enough for this change's acceptance.** What production evidence the handover needs before it starts is decided when `add-certificate-handover` is prepared; it will not be "wait sixty days".
16. (orchestrator) **`mjolnir-nq5x` stays separate here.** Whether it must land before the handover opens the new path to every name is decided with the handover.

17. (orchestrator) **The sibling's client entry point is `Serving.ask/2`**, not `Serving.fetch` (sibling amend 3, commit 4fd53cad): it answers questions inside a bounded process and returns a bounded result. Where this contract says `Serving.fetch`, read `Serving.ask/2`; a `certificates` reader runs inside that bounded process. The sibling no longer has a stop step in the reconciler. The builder aligns the wording when it builds on the sibling as landed (task P2).

## After review round 3 (2026-12-29)

Round 3 (`reviews/2026-12-29-advise-3.md`) found claim (a) true with qualifications, (c) true for serving, and three must-fix items.

18. (orchestrator) **One issuer per name, also across the switch back** (item 1). With this change's controller, the existing path (`Certs.issue`, `renew_due`) refuses a name that has a row in the requests file, with a clear error, until the request is withdrawn and the withdrawal is complete. Taking a name off the allow-list does not move it to the old path by itself. For a rollback to the saved controller release, which cannot know the requests file, the rollback procedure withdraws every proof name first; if that is not possible, duplicate orders for at most 16 names are accepted and stated as such: both certificates are valid, an exact `[[cert]]` block wins selection, and the stored one keeps renewing until withdrawn.
19. (orchestrator) **Items 2 and 3 are fixed as the review specifies**: a defined retry state for a transient DNS preparation failure that cannot starve later names, timing promises that account for preparation cost, serial execution and the sliding allowance; and completion evidence for a withdrawal that a delayed reload cannot undo, before another writer takes the name or stored files are deleted.
20. (orchestrator) **For the owner, recorded:** the first-issue count is persisted before admission is widened beyond proof names (owed by `add-certificate-handover`); each proof name gets an owner and a review date in the rollout record.

## After amend 4 (2026-12-29)

21. (orchestrator) **Accepted as designed**, the author's seven points beyond the three review items: a name with both a request and a `[[cert]]` block has no renewer and is listed as `outranked` for the operator (steer 18 taken literally); in the fault state the claimed set is the last one published joined with the allow-list; no forced withdrawal, with the by-hand procedure of D10; the two added rules of the answer shape; a name found held or blocked is not chosen again until a reload or twelve hours, and one log line at each hand-over; the empty-list claim reads "empty and no requests file".
22. (orchestrator) **A new Cloudflare token alone no longer ends an account hold** (point 7, test TG66 replaces the deployed test). Accepted: the hold is about the ACME account, not the DNS token. The runbook says that after the token is changed the operator restarts the gateway to end a hold at once; the build adds that line with the documents.

## After review round 4 (2026-12-29)

Round 4 (`reviews/2026-12-29-advise-4.md`) found the three round-3 items partly settled and four remaining points, all at the edges of the proof phase: transitions between the two paths, rotation of the allow-list, a theoretical postponement in the scheduler, and files replaced by hand. The orchestrator bounds the proof phase instead of generalising the mechanisms.

23. (orchestrator) **What the proof phase is.** An operator-run trial of at most 16 names in total, for the life of this change, chosen by the operator as names that have never had a certificate on the old path. The contract's claim (b) is made for that phase and says so. General admission, where any tenant name may arrive at any time, is `add-certificate-handover`.
24. (orchestrator) **Admission is refused, with a clear error,** when any of these holds: the name has a `[[cert]]` block (as now); the old path has files for it (`/etc/mjolnir/certs/<slug>/` or its one-shot output directory); a stored directory for it exists in the store without a request row (a withdrawn name is not requested again until the operator has removed its directory); or the requests file already holds 16 rows counting both requested and withdrawing names, whatever the allow-list says. This settles round-4 items 1 and 2: a one-shot of the old path cannot be in flight for a name that never was on it, and rotation of the allow-list cannot grow the exposure.
25. (orchestrator) **Scheduler promises are made for a fixed list** (round-4 item 3): a name added during a round takes its first turn after every name already waiting in that round; the twelve-hour recheck is promised as twelve hours plus at most one round. With at most 16 requested names and the DNS-01 names, a round is bounded, and the contract states the bound.
26. (orchestrator) **The requests file is written by the controller only** (round-4 item 4). Replacing or editing it by hand is outside the contract, with one exception: the by-hand procedure of D10, which ends with a restart of the gateway, so no earlier load can arrive afterwards. The contract says this where the file is defined, and the procedure says "restart", not "reload".
27. (orchestrator) **For the owner, recorded:** the rollout record keeps every proof name with its owner and review date from admission until its withdrawal is complete and its directory removed, also after it leaves the allow-list. The first production request is a real order against Let's Encrypt production and counts against its limits.

## After amend 5 (2026-12-29)

28. (orchestrator) **Accepted as designed**, the author's points beyond the four: the `certificates` answer gains `host.directory` (whether the store directory of the one named host exists at the moment of the answer); a new name is refused with `503 certificate_store_unobserved` when the gateway gives no usable answer, while a name already in the file still returns `pending`; a withdrawn name is refused until its directory is removed; the two corrected sentences of D10.
29. (orchestrator) **Two stated limits, not mechanisms.** The total of 16 names over the life of the change is the operator's count in the rollout record; the code bounds outstanding rows only. Between the start of an old-path one-shot and its creation of the output directory the file check sees nothing; the operator's check in A3 (no one-shot running) covers it.
