# Design

Revision 1. Written for a reader who has not seen the campaign. Earlier decisions it builds on are in ADR `0024` and the archived design of `add-gateway-apex-certs`; where this design changes one of them it says so.

## Terms

- **The store** is `<state>/acme/names/<name>/` (production `/var/lib/mjolnir-gateway/acme/names/`). One directory per name, `*.` written as `_wildcard.`. Today it holds `bundle.pem` (key and chain in one file), `attempt.json` and `txt.json`.
- **An issuer** is how a certificate comes to exist: `dns-01` (the gateway, through Cloudflare), `http-01` (the gateway, through port 80), or `manual` (the operator supplies the files).
- **The base configuration** is `gateway.toml`. Only the operator writes it after this change. Drop-ins in `gateway.d` are not part of it.
- **The requests file** is `cert-requests.json` beside the base configuration (production `/etc/mjolnir/cert-requests.json`). Only the controller writes it.
- **The pin** is `[acme].domains`.

## What exists today (measured, not changed by this design until the rollout)

`POST /api/certs/issue` and the nightly `mjolnir-cert-renew.timer` both end in `Mjolnir.API.Certs.issue/2`. It runs `mjolnir-gateway cert issue --out /var/lib/mjolnir-gateway/issued/<slug>` as user `mjolnir`, reads the two PEM files back as root, writes them under `/etc/mjolnir/certs/<slug>/`, and `Mjolnir.Gateway.Certs.ensure/2` writes or retargets a `[[cert]]` block in `gateway.toml` under `BaseFile.transact/1`. Each `issued/<slug>` directory holds its own ACME account. The renewal pass reissues one certificate a day, always the soonest due. Production has 27 `[[cert]]` blocks. One at least is a Cloudflare origin certificate that no ACME issuer produced.

The brief for this node says the 27 blocks point under `/var/lib/mjolnir-gateway/issued`. The code writes them under `/etc/mjolnir/certs/<slug>/` and uses `issued/<slug>` only as the output directory of the one-shot. Nobody connected to production for this contract. The design does not depend on which is true: every step reads the paths from the blocks themselves.

## D1. One issuer and one writer: the gateway's issuer thread

The issuer thread of the running gateway is the only program that creates an ACME order for a name the gateway serves, and the only writer of the store. HTTP-01 becomes a second challenge method of the pass that already exists. An HTTP-01 name uses the same attempt record written before the order, the same wait after an incomplete attempt, the same five-minute limit per attempt, the same rule that a bundle is replaced only by a newer valid certificate for that single name, and the same hand-over to the publisher. One ACME account, `acme/account.json`, serves both methods.

The one exception is the adoption command of D9. It runs once per host during the rollout, by the operator's hand, and it only creates a bundle where the store has none.

*Rejected: the controller keeps running `cert issue`, and a new `cert install` subcommand writes the result into the store.* Two processes would write the store and would need a lock between a one-shot and the daemon. Renewal scheduling would stay in the controller, where `mjolnir-l2g1` lives, together with the timer, the rpc and the `systemd-run` chain. Each name would keep its own ACME account.

*Rejected: the controller writes bundle files into the store itself.* It is root and could, but the rules for replacing a bundle would then exist in two languages, which is the double ownership the campaign removes.

## D2. Every wanted name has one declared issuer

The gateway's loader decides the issuer of each name, and nothing else does. For a name N, the first rule that applies wins:

1. The pin is set and lists N: `dns-01`.
2. The base configuration has a `[[cert]]` whose host is N: `manual`.
3. N is a name the base configuration yields for an apex under ADR 0024 D1 (the suffix, `*.suffix` when `wildcard` is on, the hostname of a base `[[route]]` or `[[alias]]` under it): the value of that apex's new key `certificates`.
   - `"dns-01"` is the default and is today's behaviour. When the pin is set it replaces the whole DNS-01 list, as it does today, so a name of this kind that the pin does not list has no issuer.
   - `"http-01"` makes the exact names HTTP-01 names. The wildcard is never ordered, because HTTP-01 cannot prove it.
   - `"none"` gives those names no issuer.
4. N is listed in the requests file: `http-01`.
5. Otherwise N has no issuer. A certificate already stored for it is served until it is unusable and is not renewed.

The DNS-01 list is every name whose declared issuer is `dns-01`. The HTTP-01 list is every name whose declared issuer is `http-01`. A name is on at most one list. `manual` names are on neither: the gateway serves the files of the block and orders nothing.

Three consequences follow, and each is a decision.

**A `[[cert]]` host is no longer a DNS-01 name (unless the pin lists it).** ADR 0024 D1 said a `[[cert]]` does not remove a name. That rule guarded against blocks the controller wrote on behalf of app owners. After this change only the operator writes a block, so a block is the operator saying "I supply this certificate". With the pin set nothing changes, which is the state of production during the whole rollout.

**The pin keeps its exact meaning.** With the pin set, the DNS-01 list is the pin and nothing else, whatever `certificates` and `[[cert]]` say. Deploying the new gateway with an unchanged configuration therefore orders exactly what the previous one ordered.

**The requests file is last.** A name the base configuration declares cannot be taken by a request. This is what stops a tenant from obtaining a second certificate for `sites.worldtree.network`, or from using up the CA's weekly limit for a name the operator renews.

*Rejected: ownership decided by whichever issuer stores a certificate first.* The owner would depend on timing, and a tenant request that arrives before the first DNS-01 issue would win an operator name.

*Rejected: a boolean `dns01 = false` on `[[domain]]`, with every HTTP-01 name of the operator kept in the requests file.* The operator's names would then live in a file the controller writes from tenant requests, and losing that file would stop their renewal. With `certificates = "http-01"` the operator's names are derived from the operator's file, as DNS-01 names are.

*Rejected: importing manual certificates into the store with a recorded issuer `manual`.* A Cloudflare origin certificate has several names and a fifteen-year life and does not fit a store of single-name bundles; importing needs a second writer; and a `[[cert]]` block is a declaration the previous gateway binary also understands, which the rollback relies on. The campaign decision (DECISION 2 on `mjolnir-08hs`) says the store records `manual` as an owner. This design keeps the word in the record's vocabulary (D3) and declares manual certificates in the base configuration. The orchestrator should confirm this reading.

### Old and new binaries read the same file

The production binary (`899b72c6`) ignores unknown keys on `[[domain]]` and `[[cert]]` and unknown top-level tables, and refuses unknown keys inside `[acme]` (checked in its source). The new key is therefore on `[[domain]]`, and nothing is added to `[acme]`. The previous binary started on the new file ignores `certificates`, so the pin must stay in place for as long as that binary is a rollback target.

### The list on production

Without the pin, production yields 22 names today. With the operator's edit of rollout step R3 (`certificates = "http-01"` on seven foreign apexes and on `park.worldtree.network`, `"none"` on `startupcentral.build`), the names fall out as follows.

| Names | Declared issuer | Why |
|---|---|---|
| `worldtree.network`, `mimir.worldtree.network`, `vm.worldtree.network`, `*.vm.worldtree.network`, `sites.worldtree.network`, `*.sites.worldtree.network` | `dns-01` | the six pinned names; unchanged |
| `alice`, `api`, `bob`, `conduit-web`, `downloads` under `vm.worldtree.network` | `dns-01` once the pin is dropped; none while it is set | base routes or aliases of a `dns-01` apex |
| `identikey.me`, `identikey.io`, `zine.identikey.io`, `hypersigil.world`, `intentional.agency`, `mutualdream.net`, `provisions.coop`, `taskmaster.dev`, `park.worldtree.network` | `http-01` | apex set to `"http-01"`; `mjolnir-xies` says these are served by HTTP-01 `[[cert]]` pairs today, and the adoption plan (D9) confirms each before it is moved |
| `*.identikey.me` | none | no issuer can order it; it has none today either |
| `startupcentral.build` | `manual` while its block stays, otherwise none | Cloudflare origin certificate |

So the derived DNS-01 list is **eleven names, not six**: the six of the pin and the five exact names under `vm.worldtree.network`. The difference is right under a rule this change does not reopen: ADR 0024 D1 orders an exact name even when a wildcard covers it, so that no name's renewal depends on another's, and it named these five. All five are in a zone the token writes, and `mjolnir-xies` mentions a `[[cert]]` for `park.worldtree.network` only, not for these five; if one of them does have a block it is `manual` and leaves the list. None of the ten names in foreign zones is on the list, which is what `mjolnir-xies` needed. If the campaign wants exactly six, the pin stays (it remains supported), or ADR 0024 D1 is changed in `mjolnir-xies`; that is not decided here. Which of the nine HTTP-01 names really are HTTP-01 certificates today is read from the adoption plan (D9) on the host, not assumed.

## D3. The store records the issuer of each certificate

Each name directory gains one file, `owner`, holding one word and a newline: `dns-01` or `http-01`. A directory without the file is `dns-01`; that is every directory on production today, so nothing existing is rewritten. The word `manual` is reserved for `mjolnir-gge.12.4` and nothing in this change writes it. An unreadable file or an unknown word means no issuer may replace that bundle; it is still served.

The file is written durably before the first attempt record of an HTTP-01 name and before an adopted bundle, so no crash leaves an HTTP-01 bundle that reads as `dns-01`.

An issuer orders a name only when it is the name's declared issuer (D2). Before the order it compares itself with the record:

| Record | Declared by | What happens |
|---|---|---|
| same issuer, or no directory | any | order |
| another issuer | the base configuration (D2 rule 1 or 3) | the operator reassigned the name: rewrite `owner`, then order. The stored bundle is served until the new one replaces it |
| another issuer | the requests file (rule 4) | **held**: no order, the bundle is untouched and served, the state is logged once and reported |
| unreadable or unknown | any | no order, logged once |

A held name stays held until an operator removes its directory from the store and reloads. That is a deliberate manual step: a requested name never replaces a certificate it did not produce.

*Rejected: no record, declared issuer only.* A base name the operator stops declaring would leave a DNS-01 bundle that the next tenant request for the same host silently replaces. The record makes that an operator decision.

*Rejected: the record inside `attempt.json`.* That file is removed after a successful issue.

## D4. The controller asks through one file

`cert-requests.json` sits beside the base configuration and is found from its path, so no configuration key names it and no old binary can trip over one.

```json
{"version": 1,
 "names": [{"name": "shop.example.com", "binding": "app", "requested_unix": 1798675200}]}
```

`binding` is `app`, `site` or `operator`. The gateway reads `version` and each `name` and ignores everything else. The controller owns the other fields; they are where `mjolnir-nq5x` attaches (D11).

The gateway reads the file at startup, on reload and through `config check`. It accepts a file of at most 1 MiB and at most 1,000 names, in file order. A name must be a canonical lowercase ASCII hostname of at most 253 bytes with no wildcard, no trailing dot and no empty label; anything else is skipped and logged once. A missing file is an empty list. A file that cannot be read or parsed never stops a start or a reload: at startup the list is empty, on reload the previous list stays in force, and routes and certificates are published as usual. The file is not part of the configuration digest, so a request never disturbs the confirmation of a route publication.

One controller process, `Mjolnir.Gateway.CertRequests`, owns the file and replaces it whole through a unique temporary file and a rename, mode 0644. Nothing else in the controller writes it, so there is no read-modify-write between processes and no lock on any gateway file.

*Rejected: a write command on a socket of the running gateway.* The socket of `add-gateway-serving-query` is read-only by design, and the campaign keeps files plus reload for what the controller tells the gateway.

*Rejected: issuing for every app domain and site alias without a request.* It removes an explicit step, multiplies orders by the number of aliases, and makes `mjolnir-nq5x` worse.

*Rejected: a `[[certificate]]` table in `gateway.d/apps.toml`.* Drop-ins may hold routes and aliases only, a boundary ADR 0024 keeps, and it would put certificate requests into the route digest.

## D5. HTTP-01 inside the pass

For an HTTP-01 name the issuer opens an order, takes the HTTP-01 challenge, and gives the serving side the token and its key authorization through one shared in-memory table. The existing handler for `/.well-known/acme-challenge/<token>` looks in that table first and then in the webroot directory, as it does today. The entry is removed when the attempt ends, on every path. Nothing is written to disk for the challenge.

An HTTP-01 name needs no Cloudflare token. A pass with no readable token skips the DNS-01 names and still works through the HTTP-01 names.

*Rejected: the issuer plants a file in the webroot.* A killed process would leave key authorizations on disk that nothing owns, and the directory is shared with `cert issue`. The handler keeps reading the webroot, so a separate issuer process (`mjolnir-08hs.6`) can use it later without a change on the serving side.

`mjolnir-gateway cert issue` stays as it is. It still refuses to write inside the store.

## D6. Bounds, order and file names

**Order of one pass.** (1) Names the base configuration declares, missing certificates before renewals, soonest expiry first. (2) Renewals of requested names. (3) Requested names that have no certificate, in file order. A tenant can only delay another tenant's first certificate, never an operator name or a renewal.

**Bounds on HTTP-01 orders.** One order runs at a time, shared with DNS-01. A name with a usable certificate outside its renewal lead is not ordered. Any incomplete attempt makes that name wait at least one hour, doubling to a day, written to disk before the order, so a restart cannot order again at once. At most ten orders in any sixty minutes go to requested names that have no certificate; the count is held in memory and a restart clears it, while the per-name waits on disk remain. The requests file holds at most 1,000 names.

**`mjolnir-l2g1` is fixed by construction.** There is no "soonest due host" any more. Every due name gets its turn in every pass, a failure records that name's own wait, and the pass moves on. The living requirement that one name's failure delays the names after it by at most five minutes now covers HTTP-01 names.

**`mjolnir-v8g6` is fixed by construction.** The directory is the name itself; `_wildcard.` cannot collide because a hostname has no underscore; and only canonical names are accepted, so two names never share a directory and no name can leave `names/`. Key and chain are one file and one rename.

## D7. What the controller still does

`Mjolnir.API.Certs.issue/2` keeps its lookup (app, then live site alias, then 404) and every refusal it has today. Then:

1. It asks `config check --json` for the name's declared issuer. A gateway that does not report `"http01": true` gives `503 certificate_requests_unsupported`. A name the base configuration declares, and that is not already in the requests file, gives `409 name_managed_by_gateway`. Nothing is written in either case.
2. `CertRequests.request/2` adds the name. A full file gives `503 certificate_requests_full`.
3. If the file changed, it reloads the gateway (`systemctl reload mjolnir-gateway`).
4. It asks the running gateway once a second, for at most 120 seconds, until `host` in the answer is `covered` and `exact`. Result: `200` with `status` `installed` (or `unchanged` when it was already served before step 2) and `not_after`; `500 cert_issue_failed` when the name's `wanted` entry carries an error from an attempt that began after step 2; `202` with `status: "pending"` and `not_after: null` when the time runs out. The request stays in the file in the last two cases and the gateway retries after its recorded wait.

`cert_present` in the domain status is `covered` for that host, and the entries of `GET /api/certs` are `certificates`. This is how the controller learns a custom domain's certificate is served before it reports the domain as ready; it no longer infers it from a block in a file.

The controller no longer starts `cert issue`, reads PEM files, writes under `/etc/mjolnir/certs`, edits `gateway.toml`, or renews. `Mjolnir.Gateway.Certs`, `renew_due`, `BaseFile.transact/1` and the timer units are removed. `remove_acme_pin/1` goes with them; dropping the pin becomes an operator edit checked with `config check` (`mjolnir-xies`).

### Dependency on `add-gateway-serving-query`: one more read operation on its socket

This design invents no second channel. It uses the socket of `add-gateway-serving-query` (read at commit `c76cf5b8`): its path, its framing of one JSON line each way, its check of the peer's user id, and its limits. That contract answers routes only and says certificates are out of its scope, and its prepared answer is built once per load, while the certificate catalog also changes when a certificate is stored. So this change adds one operation to that socket. It reads, like the first.

Request: `{"v":1,"op":"certificates"}` or `{"v":1,"op":"certificates","host":"shop.example.com"}`. Answer:

```json
{"v": 1,
 "instance": "<as in the serving answer>",
 "certificates": [
   {"names": ["shop.example.com"], "source": "stored", "issuer": "http-01",
    "not_before": 1798000000, "not_after": 1805776000,
    "sha256": "<64 lowercase hex of the leaf>", "issued_by": "Let's Encrypt"}],
 "wanted": [
   {"name": "shop.example.com", "issuer": "http-01", "declared_by": "request",
    "state": "ok", "last_attempt_unix": 1798000100, "last_error": "", "next_permitted_unix": null}],
 "host": {"name": "shop.example.com", "covered": true, "exact": true,
          "served": {"source": "stored", "issuer": "http-01", "not_after": 1805776000, "sha256": "<64 hex>"}}}
```

- `certificates` is the catalog at the instant of the answer: every `[[cert]]` entry (`source: "cert"`, `issuer: "manual"`), every stored bundle (`stored`, with its recorded issuer), the previous combined certificate (`combined`) and the static one (`static`). No key material and no file path is in the answer.
- `wanted` is one entry for each name with a declared issuer other than `manual`, with the issuer's last word on it: `ok`, `due`, `waiting`, `failed`, `held`, `zone_not_visible` or `blocked` (an unreadable record). `last_error` is the CA's or the issuer's message for the last attempt, at most 512 bytes, and is empty after a success. `last_attempt_unix` and `last_error` are held in memory and are empty after a restart; `next_permitted_unix` comes from the attempt record.
- `host` is present when the request named one. `served` is what the TLS listener would select for that server name at this instant, computed by the same selection function, not by a copy of its rule. `covered` is false when that is only the default certificate. `exact` is true when the certificate was selected as an exact `[[cert]]` or an exact stored name.

A certificate the issuer stores appears in the next answer without a reload; the generation of the serving answer does not change, as that contract says. The answer reads the catalog the way the TLS listener does and takes no lock the proxy path takes. The issuer publishes its per-name state as a value that only it writes.

A gateway without this change answers `bad_request` to the operation, which the controller treats as no answer. There is no inference fallback for certificates. When the controller gets no answer (no socket, the setting `off`, an older gateway): a request that was added returns `pending`, `cert_present` is `null`, and `GET /api/certs` is `503`.

The serving-query contract says "there is one operation". Its author has to accept a second reading operation, and its requirement "The socket only reads" already allows one. The serving query lands first (the campaign builds lane A before this node), so this change edits the module that one adds.

## D8. `config check` reports issuers

`config check --json` keeps `version: 1` and gains two keys, which the deployed controller ignores:

```json
"http01": true,
"certificates": [{"name": "zine.identikey.io", "issuer": "http-01", "declared_by": "domain"}]
```

`http01` is true when ACME is enabled. `certificates` has one entry for every name with a declared issuer; `declared_by` is `pin`, `cert`, `domain` or `request`. A requested name that a base declaration outranks appears once, under the base declaration. `names` keeps its meaning: the DNS-01 list. `--requests FILE` substitutes a candidate requests file, as `--replace` does for a drop-in.

## D9. Adoption: the existing certificates move by copy

`mjolnir-gateway cert adopt` has three verbs and reads `[[cert]]` paths from the configuration it is given.

- `plan` writes nothing. One row for each base `[[cert]]`: host, paths, names in the certificate, issuing organisation, `not_after`, the issuer the name would have **if its block were removed**, and a verdict. `adopt` needs a certificate that is valid now, whose only name is the host, whose key matches, and an issuer after removal of `http-01`. Everything else is `keep` with the reason: several names, a wildcard host, not valid, key mismatch, unreadable, `dns-01` after removal (the block is redundant), or **no issuer after removal**.
- `apply` runs as the gateway's user. For each `adopt` row it writes `owner` and then `bundle.pem` through the store's own writer. A directory that already holds the same certificate is left alone, so a second run does nothing. A directory that holds a different certificate is refused and reported, and its bytes do not change. It never touches the files of the block, the configuration, or `issued/`.
- `verify --candidate FILE` compares the live base configuration with an edited one. For every `[[cert]]` host that the candidate no longer has, the store must hold a usable bundle with the same leaf or a later one, and the name must have an issuer in the candidate. It exits non-zero and names each host that fails.

"No issuer after removal" is the row that prevents the loss of renewal that review 1 of `add-gateway-apex-certs` found (its finding 3): the operator acts until no row says it, by setting `certificates` on the apex, by seeding the request (R3), or by keeping the block.

*Rejected: the daemon adopts a block when the requests file names its host.* A tenant request could then make the gateway copy the key of an operator's manual certificate into the store.

*Rejected: ordering fresh certificates instead of copying.* About 25 orders at one moment, each needing its name to reach port 80 right then, for certificates that are already valid.

## D10. Rollout, one order

Nothing in R1 to R5 deletes or rewrites a file that exists today, apart from the operator's own edits of `gateway.toml`, which is saved in R0.

| Step | Change | Who serves a `[[cert]]` name | Who renews it | Undo |
|---|---|---|---|---|
| R0 | Save binary, unit, `gateway.toml`, `gateway.d`, the controller release. Record `not_after` and leaf fingerprint of every public host. Run `plan`; no name being moved has under 7 days left | block | nightly timer | |
| R1 | New gateway, configuration unchanged | block | nightly timer (the old controller still runs `cert issue`) | restore the binary |
| R2 | New controller; the timer is disabled | block | nobody, until R5 | previous release, enable the timer |
| R3 | Seed the requests file by rpc (`CertRequests.seed/0` adds each `[[cert]]` host that is an app domain or a live site alias). Operator sets `certificates` on the apexes of D2 and reloads | block | nobody. A base name set to `http-01` that has no block and no certificate is ordered now | remove the keys; the seeded entries are inert while blocks exist |
| R4 | `plan` until no row says "no issuer after removal", then `apply`, then reload | block (the copy in the store is shadowed) | nobody | nothing to undo; the copies are inert |
| R5 | `verify --candidate`, remove the adopted blocks, `config check`, reload. Every host must serve the fingerprint recorded in R0 | store, same certificate | the gateway's issuer | restore the saved `gateway.toml`, reload |
| R6 | Later, a bead of its own: delete `/etc/mjolnir/certs/<slug>` of adopted names and `issued/`, once a requested name has been renewed by the issuer and the saved releases are no longer rollback targets | store | issuer | none; this is the deletion |
| R7 | `mjolnir-xies`: drop the pin, after the previous gateway binary is no longer a rollback target | | | restore the pin |

R2 to R5 are done on one day; the 7-day check in R0 is the margin if they are not.

**What survives a partial rollback after R5.** The previously deployed gateway and controller each start and serve from what is on disk:

- *Controller back, gateway new.* The old controller issues as before and writes a `[[cert]]` block; a block outranks a request, so it is served. The moved names are still renewed by the gateway. Enable the timer again. The old controller reads `cert_present` from blocks, so it reports a moved name as absent although it is served.
- *Gateway back, controller and configuration new.* The old binary ignores `certificates`, the requests file and `owner`; the pin still gives it its six names. It serves every single-name bundle it finds in `names/`, so the moved names stay served, but it renews only the six. Restoring the saved `gateway.toml` and the old controller must follow before the earliest `not_after` in the plan.
- *Everything back.* The restored blocks point at files nobody touched. Where such a file has meanwhile expired, the old binary passes it over and serves the fresher bundle in the store, by its existing selection order.

A new controller beside a gateway without the socket, or without the `certificates` operation, gets no certificate answer and behaves as D7 says for that case. The rollback of route confirmation itself belongs to `add-gateway-serving-query`.

## D11. `mjolnir-nq5x` stays separate and does not get worse

- A tenant can no longer obtain a certificate for a name the base configuration declares (D2 rule order, enforced in the gateway; the 409 of D7 is only the early answer). Today the same request retargets the operator's `[[cert]]` block.
- A requested name cannot replace a certificate another issuer produced (D3).
- First certificates for requested names are limited to ten an hour and cannot delay operator names or renewals (D6). Today orders are not limited at all.
- Not changed: an app owner can still bind a hostname that no route claims and request its certificate if no base declaration covers it.

The entitlement check attaches in one place: `CertRequests.request/2`, the only function through which a tenant name enters the file, which already records the binding of every entry. A per-owner quota and withdrawal when a binding ends attach there too.

## D12. What the next nodes inherit

**`mjolnir-08hs.3` (single issuance state).** It inherits, per name: the issuer word, the bundle, the attempt record, the TXT ids. This change adds exactly one file per name and one ordering rule (the word is durable before the first attempt record or adopted bundle) and no new directory level. Every write, the adoption command's included, goes through the store module, so .3 changes one place. Left to .3: one file or SQLite, the single commit point, merging `owner` with the attempt record, making the ten-an-hour count durable, and the crash tests A1, A2, A5, A6. The requests file is input written by the controller and is not issuance state; it stays its own file.

**`mjolnir-08hs.6` (separate issuer process).** Not decided here, and not closed off. The issuer still takes a snapshot in and hands certificates out. HTTP-01 names need no Cloudflare token, so the token is read for DNS-01 names only. The one new thing that crosses from issuer to server is the challenge answer, and the server already reads the webroot directory a separate process could write.

## Review questions this design expects

1. The gateway, a public endpoint, parses a file tenants influence. It is size-limited, count-limited, read with the same name check as the configuration, and can neither stop a start nor a reload (D4).
2. A base reassignment lets one issuer replace another's bundle (D3 row 2). Only an operator edit of `gateway.toml` causes it, and the bundle rule (newer, valid, that single name) still holds.
3. Between R2 and R5 nobody renews the names being moved (D10). The 7-day check bounds it.
4. `apply` copies private keys. Source and destination are both mode 0600 files of the gateway's user on the same host; no key leaves the host or enters the controller.
5. The challenge table answers any token for any Host. So does the webroot today; tokens come from the CA and are not guessable.
6. The query socket gains a second operation (D7). It reads memory only, returns no key and no path, and is behind the same peer check and limits; what an allowed peer learns is which names have certificates, their expiry and the CA's last error text.
