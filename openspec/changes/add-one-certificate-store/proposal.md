# add-one-certificate-store

> **ACTIVE BUILD**

The contract review accepted this change in round 6 (`reviews/2026-12-29-advise-6.md`), and the orchestrator set ACTIVE BUILD on 2026-12-29 under the grant below. The build starts after `add-gateway-serving-query` has landed, because both change the gateway's `main.rs` and `config.rs`. The four "Builder must watch" items of round 6 bind the build.

Contract only. Node `mjolnir-08hs.2` of the campaign `mjolnir-08hs` (restructure-gateway-boundaries). The node asks for a human go-ahead before it is built; the grant recorded on `mjolnir-08hs` on 2026-12-29 lets the orchestrator flip this banner after an accepted review.

**Rigor:** architecture (public TLS, certificate ownership)
**Capabilities:** `gateway-certs`, `site-certs`, `gateway-serving-query`
**Depends on:** `add-gateway-serving-query` (node `mjolnir-08hs.1`). That change builds the query socket and lands first. This change adds one read-only operation, `certificates`, to the same socket.
**Followed by:** `add-certificate-handover` (node `mjolnir-08hs.8`), a provisional draft that waits for this change to issue and renew proof names on production.
**Revision:** 4. Review round 2 (`reviews/2026-12-29-advise-2.md`) sent revision 3 back and recommended a split; the orchestrator split the change (`steer.md`, points 9 to 11). This revision keeps the first half, fixes round-2 items 1 to 4 in it, and moves the migration of the existing certificates to `add-certificate-handover`. `design.md` ends with an answer to every item of the reviews. Amended after review round 3 (`reviews/2026-12-29-advise-3.md`; `steer.md`, points 12 to 20): the old path refuses a name that has a certificate request, the scheduler works in turns with a retry time for every failure, and a withdrawal is complete only on evidence from the gateway. Amended after review round 4 (`reviews/2026-12-29-advise-4.md`; `steer.md`, points 21 to 27): the proof phase is bounded and is what the claims are made for, admission refuses a name that has state on either path and a seventeenth row, the scheduler's promises are made for a list that does not change, and only the controller writes the requests file. Amended after review round 5 (`reviews/2026-12-29-advise-5.md`; `steer.md`, points 28 to 31): a first certificate has the round's promise and no deadline or order of its own, and in a rollback the gateway goes back last, after the withdrawals are verified on the gateway of this change.

## This change does not yet meet the node's original acceptance

The node `mjolnir-08hs.2` was accepted on three lines: a custom domain is issued and served with `gateway.toml` unchanged; nightly renewal writes only the store; no `[[cert]]` editing code is left in `lib/`.

After this change the first line holds for the names the operator puts on an allow-list, and for no other name. The second and the third do not hold: the nightly timer, `mjolnir-gateway cert issue`, the `[[cert]]` editing in `lib/mjolnir/gateway/certs.ex` and `Mjolnir.Gateway.BaseFile` are untouched and keep issuing and renewing every existing certificate. The one edit to that path is a refusal in `Mjolnir.API.Certs` for a name that has a certificate request (point 8 below). `add-certificate-handover` completes the node: it opens the new path to every name, adopts the existing certificates, retires the timer and removes the editor.

## Why

Certificates for the gateway are issued by two programs and stored in two places. The gateway issues six worldtree names over DNS-01 inside its own process and keeps them in a per-name store. The controller issues every other name over HTTP-01 by starting a second copy of the gateway binary each night, copies the result under `/etc/mjolnir/certs`, and edits `[[cert]]` blocks into the operator's `gateway.toml` as text. That second path carries three open bugs (`mjolnir-l2g1`, `mjolnir-v8g6`, `mjolnir-nq5x`), and it is why production cannot drop `[acme].domains` (`mjolnir-xies`): nothing says which issuer owns a name.

Replacing that path in one step means building a new issuer, a new controller flow and a migration of 27 live certificates, and switching all of it on together. Two reviews showed that the migration has hard problems of its own, and that none of them has to be solved to find out whether the issuer and its bookkeeping are right. So this change builds the new path complete and runs it on production for a handful of names the operator chooses, beside the old path, which it edits in one place only.

**The proof phase.** That run is an operator-run trial: at most 16 names in total for the life of this change, each chosen by the operator as a name that has never had a certificate on the old path. What this change claims about the new path, that a request is issued, served, renewed and withdrawn with one program ordering for the name at every moment, it claims for that phase, and not for a time in which any tenant's name may arrive at any moment. General admission is `add-certificate-handover` (`steer.md`, point 23; design D9).

## What

1. The gateway's issuer orders HTTP-01 certificates for requested names and keeps them in the per-name store, with the same attempt records, waits and replacement rule as its DNS-01 names. DNS-01 is unchanged except for the scheduling below and the rule in point 2.
2. Every wanted name has one declared issuer. The base configuration decides it for the operator's names: `[acme].domains`, a `[[cert]]` block (a manual certificate), or the new `certificates = "dns-01" | "http-01" | "none"` on `[[domain]]`. A requested name is HTTP-01 and never outranks a base declaration. Because a `[[cert]]` host is `manual`, the gateway never orders a name the old path installed.
3. The store records, for each name, who may replace its certificate (its authority), and separately what produced the certificate stored now (its provenance). Only authority decides anything. Decisions and commits have one ordering point: a store lock held from the last check through the rename, which a reload and the operator's `cert authority set` both respect.
4. The issuer works in turns, one name at a time and at most five minutes each, and gives no name a second turn before the other runnable names have had one. A name added while a round is running waits for the names already waiting in it. Every turn that fails leaves its name with a retry time, so one failing name, a failing zone lookup included, cannot keep the others from their turn. It treats a wait as the earliest time for another attempt and not as an appointment, wakes for future events only, and limits first certificates for requested names to ten in any sixty minutes of one process lifetime.
5. The controller writes one file, `cert-requests.json`, durably and with bytes that differ at every write, and keeps comparing it with the list the running gateway reports to be in force, for as long as it has requests, reloading the gateway whenever they differ. The controller is the file's only writer: an edit by hand is outside the contract, except one procedure for a controller that cannot run, which ends with a restart of the gateway. Because the gateway loads one configuration at a time, an agreement on the digest cannot be undone by an earlier reload. A withdrawal is complete only on that evidence and when no order for the name is still open.
6. The running gateway answers a read-only `certificates` operation on the query socket: its catalog, which entry it would hand out for a host, the issuer's state for every name, and the requests list in force.
7. An allow-list setting on the controller, `MJOLNIR_CERT_STORE_NAMES`, empty by default, names the hosts for which `POST /api/certs/issue`, `cert_present` and the certificate list use the new path. Every other name goes through the code of today. Admission is made for the proof phase: a name is refused when it has a `[[cert]]` block, files on the old path, or a directory in the store without a request, and when the requests file already holds 16 rows.
8. One issuer per name, also on the way back. While a name has a certificate request, or a withdrawal that is not complete, the old path refuses it: the one-shot issue answers `409 name_has_certificate_request` and the nightly renewal leaves it out. Taking a name off the allow-list does not move it to the old path. This is the only edit to the old path, and for a name without a request both functions do what they did before.

## Impact

- Capabilities: MODIFIED `gateway-certs` (names, per-name certificates; nothing is removed from it here), MODIFIED `site-certs` (the allow-listed path beside the existing one; nothing is removed), ADDED one requirement to `gateway-serving-query`, the capability that `add-gateway-serving-query` creates; this change is folded after that one.
- ADRs: one new ADR, `docs/decisions/0026`, "one certificate store". ADR 0024 stays as written; the new one changes its rule that a `[[cert]]` host does not remove a name.
- Configuration: one new key on `[[domain]]` (`certificates`), and one controller setting, `MJOLNIR_CERT_STORE_NAMES`.
- Commands: `mjolnir-gateway cert authority show | set`, `mjolnir-gateway config classify --json`, and two keys more in `config check --json`.
- Files: `cert-requests.json` beside the base configuration; in the gateway's state directory `acme/store.lock`, and `authority` and `provenance.json` in a name's directory. The previous gateway binary ignores all four.
- API: for a name on the allow-list, `POST /api/certs/issue` can answer 202 `pending`, 409 `name_managed_by_gateway`, 409 `certificate_withdrawal_in_progress`, 409 `name_has_old_path_files`, 409 `name_has_stored_directory` and several 503 refusals, and a domain status carries `cert_state` beside the boolean `cert_present`. `GET /api/certs` can carry `"partial": true`. For every other name the API answers as today, except that a name with a certificate request that is not on the allow-list is refused with 409 `name_has_certificate_request`. The `mj` client that is deployed keeps working against all of it.
- Code removed: none.
- Production: the gateway binary is replaced, which changes the scheduling of the six DNS-01 names (each due name still has its turn in a pass and one failure does not block the others, as today; a failed name is retried when its wait ends, a failed zone lookup after ten minutes; a new Cloudflare token alone no longer ends an account hold); the controller is replaced with the allow-list empty and no requests file, which changes nothing it answers.

## User journey & surfaces

No new UI because the outcome already reaches `mj cert issue`, `mj cert ls`, `mj domain` status (`cert_present`), and `mjolnir-gateway config check`.

- **Working, a proof name**: the operator puts `shop.example.com`, a name that never had a certificate on the old path, on the allow-list and restarts the controller. The app's owner runs `mj cert issue shop.example.com`. The command returns `installed` with the expiry once the gateway serves the certificate, usually within half a minute. `gateway.toml` is byte for byte what it was. Sixty days later the gateway renews the certificate by itself.
- **Working, every other name**: `mj cert issue` runs the one-shot and installs a `[[cert]]` block, and the nightly timer renews it, exactly as before this change.
- **Empty**: a name nobody asked for has no certificate of its own and is served by a covering wildcard or the default certificate, as today.
- **Failed**: the CA refuses a proof name, for example because its DNS does not point at this host. The command reports the failure with one word for its kind (`validation` in that example; the CA's own text stays in the gateway's journal), the name stays requested, and the gateway tries again after its recorded wait.
- **Pending**: the gateway has not finished within two minutes. The command returns `pending`; the domain status shows the certificate when it is served.
- **Off**: with the allow-list empty and no requests file, nothing of the new path runs in the controller. With `[acme].enabled = false`, or a gateway binary older than this change, a call for a proof name returns `503 certificate_requests_unsupported` and writes nothing. When the query socket gives no answer, a proof name that is not yet requested is refused with `503 certificate_store_unobserved` and nothing is written, and a name that is already requested returns `pending`; its domain status shows `cert_present` false with `cert_state` `unknown`.
- **Managed by the operator**: a proof name that the base configuration reserves, or that already has a `[[cert]]` block, is refused with `409 name_managed_by_gateway`. Its block keeps being served and renewed by the timer.
- **Taking a name out**: the operator withdraws the request by `rpc`, and the call says when the withdrawal is complete. The certificate stays served until it ends and is not renewed. Once the withdrawal is complete the name can be issued the old way; before that it is refused. It can be requested again only after the operator has removed its directory from the store.
- **Operator**: `CertRequests.status/0` shows the allow-list the running controller holds, the requests, and whether the gateway holds the same list. `config check --json` shows the issuer of every name. `cert authority show` shows who may replace a name's certificate and what the issuer will do next.

## Points the orchestrator decided

These were open in revision 4 and are decided in `steer.md`, points 12 to 16 and 23 to 27.

1. **No Let's Encrypt staging leg.** The production gateway answers every HTTP-01 challenge path on port 80 itself, and has one ACME directory, so staging cannot be exercised behind it or on it (design D10, "Rehearsal"). Acceptance is the stand-in CA in the tests and the rehearsal, then a proof name issued by Let's Encrypt production on the production gateway.
2. **Renewal against the stand-in CA is enough for this change.** A renewal on production comes sixty days after the first proof and is recorded then. What production evidence `add-certificate-handover` needs is decided when it is prepared.
3. **Emptying the allow-list stops admission, not renewal** (design D9), and since the amend after review round 3 it does not move a name to the old path either. A proof name keeps its request and its renewal until it is withdrawn, by the operator's call.
4. **The proof phase is bounded, and the mechanisms are not made general** (`steer.md`, points 23 to 27). At most 16 names in total, none of which has had a certificate on the old path; admission refuses whatever falls outside that; the scheduler's promises hold for a fixed list; the requests file has one writer; and the rollout record keeps every proof name, with its owner and review date, until its withdrawal is complete and its directory removed. The first request on production is a real order with Let's Encrypt production and counts against its limits.

## Out of scope

- Everything about the existing certificates: `cert adopt`, the handoff, the install freeze, procedure RB, retiring the timer, removing `lib/mjolnir/gateway/certs.ex` and `BaseFile.transact/1`. All of it is `add-certificate-handover`.
- Opening the new path to every name, and reading the certificate list and `cert_present` from the gateway for every name. Also `add-certificate-handover`.
- Dropping `[acme].domains` on production (`mjolnir-xies`).
- Hostname entitlement and per-owner quotas (`mjolnir-nq5x`). Design D11 says what the new path improves, what it changes for the worse, and what each request row carries so the check can attach.
- Uploading a manual certificate through the API (`mjolnir-gge.12.4`).
- The on-disk format of issuance state beyond the lock file and two small files per name (`mjolnir-08hs.3`).
- Whether issuance runs in its own process (`mjolnir-08hs.6`).
- Withdrawing a request automatically when an app domain or site alias goes away.
- The relay certificate, which keeps its own script and directory.
- A count of first certificates that survives a restart. It is owed by `add-certificate-handover` before admission is widened beyond proof names (`steer.md`, point 20).
