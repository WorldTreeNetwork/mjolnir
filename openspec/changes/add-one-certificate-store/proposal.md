# add-one-certificate-store

> **PENDING**

Contract only. Node `mjolnir-08hs.2` of the campaign `mjolnir-08hs` (restructure-gateway-boundaries). The node asks for a human go-ahead before it is built; the grant recorded on `mjolnir-08hs` on 2026-12-29 lets the orchestrator flip this banner after an accepted review.

**Rigor:** architecture (public TLS, certificate ownership)
**Capabilities:** `gateway-certs`, `site-certs`, `gateway-serving-query`
**Depends on:** `add-gateway-serving-query` (node `mjolnir-08hs.1`). That change builds the query socket and lands first. This change adds one read-only operation, `certificates`, to the same socket.
**Followed by:** `add-certificate-handover` (node `mjolnir-08hs.8`), a provisional draft that waits for this change to issue and renew proof names on production.
**Revision:** 4. Review round 2 (`reviews/2026-12-29-advise-2.md`) sent revision 3 back and recommended a split; the orchestrator split the change (`steer.md`, points 9 to 11). This revision keeps the first half, fixes round-2 items 1 to 4 in it, and moves the migration of the existing certificates to `add-certificate-handover`. `design.md` ends with an answer to every item of both reviews.

## This change does not yet meet the node's original acceptance

The node `mjolnir-08hs.2` was accepted on three lines: a custom domain is issued and served with `gateway.toml` unchanged; nightly renewal writes only the store; no `[[cert]]` editing code is left in `lib/`.

After this change the first line holds for the names the operator puts on an allow-list, and for no other name. The second and the third do not hold: the nightly timer, `mjolnir-gateway cert issue`, the `[[cert]]` editing in `lib/mjolnir/gateway/certs.ex` and `Mjolnir.Gateway.BaseFile` are untouched and keep issuing and renewing every existing certificate. `add-certificate-handover` completes the node: it opens the new path to every name, adopts the existing certificates, retires the timer and removes the editor.

## Why

Certificates for the gateway are issued by two programs and stored in two places. The gateway issues six worldtree names over DNS-01 inside its own process and keeps them in a per-name store. The controller issues every other name over HTTP-01 by starting a second copy of the gateway binary each night, copies the result under `/etc/mjolnir/certs`, and edits `[[cert]]` blocks into the operator's `gateway.toml` as text. That second path carries three open bugs (`mjolnir-l2g1`, `mjolnir-v8g6`, `mjolnir-nq5x`), and it is why production cannot drop `[acme].domains` (`mjolnir-xies`): nothing says which issuer owns a name.

Replacing that path in one step means building a new issuer, a new controller flow and a migration of 27 live certificates, and switching all of it on together. Two reviews showed that the migration has hard problems of its own, and that none of them has to be solved to find out whether the issuer and its bookkeeping are right. So this change builds the new path complete and runs it on production for a handful of names the operator chooses, beside the old path, which it does not touch.

## What

1. The gateway's issuer orders HTTP-01 certificates for requested names and keeps them in the per-name store, with the same attempt records, waits and replacement rule as its DNS-01 names. DNS-01 is unchanged except for the scheduling below and the rule in point 2.
2. Every wanted name has one declared issuer. The base configuration decides it for the operator's names: `[acme].domains`, a `[[cert]]` block (a manual certificate), or the new `certificates = "dns-01" | "http-01" | "none"` on `[[domain]]`. A requested name is HTTP-01 and never outranks a base declaration. Because a `[[cert]]` host is `manual`, the gateway never orders a name the old path installed.
3. The store records, for each name, who may replace its certificate (its authority), and separately what produced the certificate stored now (its provenance). Only authority decides anything. Decisions and commits have one ordering point: a store lock held from the last check through the rename, which a reload and the operator's `cert authority set` both respect.
4. The issuer chooses its next name after every attempt, treats a wait as the earliest time for another attempt and not as an appointment, wakes for future events only, and limits first certificates for requested names to ten in any sixty minutes of one process lifetime.
5. The controller writes one file, `cert-requests.json`, durably, and keeps comparing it with the list the running gateway reports to be in force, for as long as it has requests, reloading the gateway whenever they differ.
6. The running gateway answers a read-only `certificates` operation on the query socket: its catalog, which entry it would hand out for a host, the issuer's state for every name, and the requests list in force.
7. An allow-list setting on the controller, `MJOLNIR_CERT_STORE_NAMES`, empty by default, names the hosts for which `POST /api/certs/issue`, `cert_present` and the certificate list use the new path. Every other name goes through the code of today, unchanged.

## Impact

- Capabilities: MODIFIED `gateway-certs` (names, per-name certificates; nothing is removed from it here), MODIFIED `site-certs` (the allow-listed path beside the existing one; nothing is removed), ADDED one requirement to `gateway-serving-query`, the capability that `add-gateway-serving-query` creates; this change is folded after that one.
- ADRs: one new ADR, `docs/decisions/0026`, "one certificate store". ADR 0024 stays as written; the new one changes its rule that a `[[cert]]` host does not remove a name.
- Configuration: one new key on `[[domain]]` (`certificates`), and one controller setting, `MJOLNIR_CERT_STORE_NAMES`.
- Commands: `mjolnir-gateway cert authority show | set`, `mjolnir-gateway config classify --json`, and two keys more in `config check --json`.
- Files: `cert-requests.json` beside the base configuration; in the gateway's state directory `acme/store.lock`, and `authority` and `provenance.json` in a name's directory. The previous gateway binary ignores all four.
- API: for a name on the allow-list, `POST /api/certs/issue` can answer 202 `pending`, 409 `name_managed_by_gateway` and several 503 refusals, and a domain status carries `cert_state` beside the boolean `cert_present`. `GET /api/certs` can carry `"partial": true`. For every other name the API answers as today. The `mj` client that is deployed keeps working against all of it.
- Code removed: none.
- Production: the gateway binary is replaced, which changes the scheduling of the six DNS-01 names (a failed name is retried when its wait ends); the controller is replaced with the allow-list empty, which changes nothing it answers.

## User journey & surfaces

No new UI because the outcome already reaches `mj cert issue`, `mj cert ls`, `mj domain` status (`cert_present`), and `mjolnir-gateway config check`.

- **Working, a proof name**: the operator puts `shop.example.com` on the allow-list and restarts the controller. The app's owner runs `mj cert issue shop.example.com`. The command returns `installed` with the expiry once the gateway serves the certificate, usually within half a minute. `gateway.toml` is byte for byte what it was. Sixty days later the gateway renews the certificate by itself.
- **Working, every other name**: `mj cert issue` runs the one-shot and installs a `[[cert]]` block, and the nightly timer renews it, exactly as before this change.
- **Empty**: a name nobody asked for has no certificate of its own and is served by a covering wildcard or the default certificate, as today.
- **Failed**: the CA refuses a proof name, for example because its DNS does not point at this host. The command reports the failure with one word for its kind (`validation` in that example; the CA's own text stays in the gateway's journal), the name stays requested, and the gateway tries again after its recorded wait.
- **Pending**: the gateway has not finished within two minutes. The command returns `pending`; the domain status shows the certificate when it is served.
- **Off**: with the allow-list empty, nothing of the new path runs in the controller. With `[acme].enabled = false`, or a gateway binary older than this change, a call for a proof name returns `503 certificate_requests_unsupported` and writes nothing. When the query socket gives no answer, a request for a proof name is still added and the command returns `pending`; its domain status shows `cert_present` false with `cert_state` `unknown`.
- **Managed by the operator**: a proof name that the base configuration reserves, or that already has a `[[cert]]` block, is refused with `409 name_managed_by_gateway`. Its block keeps being served and renewed by the timer.
- **Taking a name out**: the operator withdraws the request by `rpc`. The certificate stays served until it ends and is not renewed; the name can then be issued the old way or requested again.
- **Operator**: `CertRequests.status/0` shows the allow-list the running controller holds, the requests, and whether the gateway holds the same list. `config check --json` shows the issuer of every name. `cert authority show` shows who may replace a name's certificate and what the issuer will do next.

## Open points for the orchestrator

1. **The Let's Encrypt staging run needs a host of its own.** The production gateway answers every HTTP-01 challenge path on port 80 itself, and has one ACME directory, so staging cannot be exercised behind it or on it (design D10, "Rehearsal"). The run needs a temporary public host, or the acceptance is met by the stand-in CA in a VM plus the production proof against Let's Encrypt itself.
2. **A renewal on production is sixty days after the first proof**, with the default lead. `add-certificate-handover` waits for it. Bringing it forward means raising `[acme].renew_before` for the whole gateway for a while, which also renews the six DNS-01 names early.
3. **Emptying the allow-list stops admission, not renewal** (design D9). A proof name keeps its request and its renewal until it is withdrawn. The alternative, in which the controller prunes the requests file to the allow-list, was rejected there and is one decision to reverse.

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
- A count of first certificates that survives a restart (`mjolnir-08hs.3` may make it durable).
