# Design

Revision 3. Revision 2 answered review round 1 (`reviews/2026-12-29-advise-1.md`) under the orchestrator's decisions (`steer.md`, and DECISION 7 on bead `mjolnir-08hs`). Revision 3 applies `steer.md` points 5 to 8 and brings this contract in line with the amended contract of `add-gateway-serving-query` (commit `3e226057`). Written for a reader who has not seen the campaign. Earlier decisions it builds on are in ADR `0024` and the archived design of `add-gateway-apex-certs`; where this design changes one of them it says so. The last section, "Answers to review round 1", lists what changed for each review item and where. This change's own ADR is `docs/decisions/0026`.

## Terms

- **The store** is `<state>/acme/names/<name>/` (production `/var/lib/mjolnir-gateway/acme/names/`). One directory per name, `*.` written as `_wildcard.`. Today it holds `bundle.pem` (key and chain in one file), `attempt.json` and `txt.json`.
- **A declared issuer** is how the configuration says a name's certificate comes to exist: `dns-01` (the gateway, through Cloudflare), `http-01` (the gateway, through port 80), or `manual` (the operator supplies the files in a `[[cert]]` block).
- **Authority** is the durable record, in the store, of who may replace a name's certificate. **Provenance** is the record of what produced the certificate that is stored now. They are two records and D3 keeps them apart.
- **The base configuration** is `gateway.toml`. Only the operator writes it after this change. Drop-ins in `gateway.d` are not part of it.
- **The requests file** is `cert-requests.json` beside the base configuration (production `/etc/mjolnir/cert-requests.json`). Only the controller writes it.
- **The pin** is `[acme].domains`.
- **An inventory row** is one `[[cert]]` block of the base configuration as it stands at the handoff (D10). The old nightly renewal serves every row whose host is not a wildcard.

## What exists today (measured, not changed by this design until the rollout)

`POST /api/certs/issue` and the nightly `mjolnir-cert-renew.timer` both end in `Mjolnir.API.Certs.issue/2`. It runs `mjolnir-gateway cert issue --out /var/lib/mjolnir-gateway/issued/<slug>` as user `mjolnir`, reads the two PEM files back as root, writes them under `/etc/mjolnir/certs/<slug>/`, and `Mjolnir.Gateway.Certs.ensure/2` writes or retargets a `[[cert]]` block in `gateway.toml` under `BaseFile.transact/1`. Each `issued/<slug>` directory holds its own ACME account. The renewal pass (`renew_due/1`) lists every `[[cert]]` block, leaves out wildcard hosts, and reissues one certificate a day, always the soonest due. Production has 27 `[[cert]]` blocks. One at least is a Cloudflare origin certificate that no ACME issuer produced.

The brief for this node says the 27 blocks point under `/var/lib/mjolnir-gateway/issued`. The code writes them under `/etc/mjolnir/certs/<slug>/` and uses `issued/<slug>` only as the output directory of the one-shot. Nobody connected to production for this contract. The design does not depend on which is true: every step reads the paths from the blocks themselves.

## D1. One issuer and one writer: the gateway's issuer thread

The issuer thread of the running gateway is the only program that creates an ACME order for a name the gateway serves, and the only program that writes a bundle, an attempt record or a provenance record in the store. HTTP-01 becomes a second challenge method of the pass that already exists. An HTTP-01 name uses the same attempt record written before the order, the same wait after an incomplete attempt, the same five-minute limit per attempt, the same rule that a bundle is replaced only by a newer valid certificate for that single name, and the same hand-over to the publisher. One ACME account, `acme/account.json`, serves both methods.

Two operator commands also touch the store, both run by hand as the gateway's user, and neither can replace a bundle:

- `mjolnir-gateway cert adopt apply` (D9) creates a name directory that does not exist yet, complete, in one step that fails if the directory exists.
- `mjolnir-gateway cert authority set` (D3) replaces the one-word authority record of a name and nothing else.

The serving gateway still starts no child process and its unit file is not edited by this change: no command is added to it, `KillMode` stays at its default and there is no `Delegate=`. The check of `add-gateway-serving-query` D16, which believes an answer only from a process in the unit's control group, rests on exactly that. The two commands above are run by hand outside the unit and never listen on anything.

*Rejected: the controller keeps running `cert issue`, and a new `cert install` subcommand writes the result into the store.* Two processes would write bundles and would need a lock between a one-shot and the daemon. Renewal scheduling would stay in the controller, where `mjolnir-l2g1` lives, together with the timer, the rpc and the `systemd-run` chain. Each name would keep its own ACME account.

*Rejected: the controller writes bundle files into the store itself.* It is root and could, but the rules for replacing a bundle would then exist in two languages, which is the double ownership the campaign removes.

## D2. Every wanted name has one declared issuer

The gateway's loader decides the issuer of each name, and nothing else does. For a name N, the first rule that applies wins:

1. The pin is set and lists N: `dns-01`.
2. The base configuration has a `[[cert]]` whose host is N: `manual`.
3. The base configuration yields N for an apex under ADR 0024 D1 (the suffix, `*.suffix` when `wildcard` is on, the hostname of a base `[[route]]` or `[[alias]]` under it): the value of that apex's new key `certificates` decides.
   - `"dns-01"` is the default and is today's behaviour. When the pin is set it replaces the whole DNS-01 list, as it does today, so a name of this kind that the pin does not list has no issuer.
   - `"http-01"` makes the exact names HTTP-01 names. The wildcard is never ordered, because HTTP-01 cannot prove it.
   - `"none"` gives those names no issuer.
4. N is listed in the requests file: `http-01`, on behalf of that request.
5. Otherwise N is undeclared and has no issuer. A certificate already stored for it is served until it is unusable and is not renewed.

**Rule 3 names are reserved even when they end up without an issuer.** A name the base configuration yields is the operator's, whatever its apex says. A name left without an issuer by rule 3 (not in the pin, `"none"`, or the wildcard of an `"http-01"` apex) is *reserved*: rule 4 does not reach it, and a request for it orders nothing. Reserved and undeclared are different answers, and the gateway reports them differently (D8).

**One tie rule when two apexes yield the same name.** A subdomain may have several labels, and an apex may sit under another apex, so the same name can be the suffix of one `[[domain]]` and a route or alias of a parent. The apex with the longest suffix decides, in whichever order the blocks appear; the suffix of a `[[domain]]` is therefore always decided by that block's own key. Two blocks with the same suffix keep today's rule: the first one counts and the second is logged. The wildcard `*.S` is yielded by apex `S` only. `config check` prints a warning naming both apexes when they would have given the name different values, so the operator sees which one decided.

The DNS-01 list is every name whose declared issuer is `dns-01`. The HTTP-01 list is every name whose declared issuer is `http-01`. A name is on at most one list. `manual` names are on neither: the gateway serves the files of the block and orders nothing.

Three consequences follow, and each is a decision.

**A `[[cert]]` host is no longer a DNS-01 name (unless the pin lists it).** ADR 0024 D1 said a `[[cert]]` does not remove a name. That rule guarded against blocks the controller wrote on behalf of app owners. After this change only the operator writes a block, so a block is the operator saying "I supply this certificate". With the pin set nothing changes, which is the state of production during the whole rollout.

**The pin keeps its exact meaning.** With the pin set, the DNS-01 list is the pin and nothing else, whatever `certificates` and `[[cert]]` say. Deploying the new gateway with an unchanged configuration therefore orders exactly what the previous one ordered.

**The requests file is last.** A name the base configuration declares or reserves cannot be taken by a request. This is what stops a tenant from obtaining a second certificate for `sites.worldtree.network`, or from using up the CA's weekly limit for a name the operator renews.

*Rejected: refusing a configuration in which two apexes give one name different values.* A refusal at startup would stop the gateway for a conflict that has an obvious winner, and the previous binary would accept the same file. The tie rule is deterministic and the check shows it.

*Rejected: ownership decided by whichever issuer stores a certificate first.* The owner would depend on timing, and a tenant request that arrives before the first DNS-01 issue would win an operator name.

*Rejected: a boolean `dns01 = false` on `[[domain]]`, with every HTTP-01 name of the operator kept in the requests file.* The operator's names would then live in a file the controller writes from tenant requests, and losing that file would stop their renewal. With `certificates = "http-01"` the operator's names are derived from the operator's file, as DNS-01 names are.

*Rejected: importing manual certificates into the store.* A Cloudflare origin certificate has several names and a fifteen-year life and does not fit a store of single-name bundles; importing needs a second writer of bundles; and a `[[cert]]` block is a declaration the previous gateway binary also understands, which the rollback relies on. The orchestrator confirmed this reading (`steer.md`, point 1): the word `manual` is reserved in the authority vocabulary and nothing writes it.

### Old and new binaries read the same file

The production binary (`899b72c6`) ignores unknown keys on `[[domain]]` and `[[cert]]` and unknown top-level tables, and refuses unknown keys inside `[acme]` (checked in its source). The new key is therefore on `[[domain]]`, and nothing is added to `[acme]`. The previous binary started on the new file ignores `certificates`, so the pin must stay in place for as long as that binary is a rollback target.

### The list on production

Without the pin, production yields 22 names today. With the operator's edit of rollout step H3 (`certificates = "http-01"` on seven foreign apexes and on `park.worldtree.network`, `"none"` on `startupcentral.build`), the names fall out as follows.

| Names | Declared issuer | Why |
|---|---|---|
| `worldtree.network`, `mimir.worldtree.network`, `vm.worldtree.network`, `*.vm.worldtree.network`, `sites.worldtree.network`, `*.sites.worldtree.network` | `dns-01` | the six pinned names; unchanged |
| `alice`, `api`, `bob`, `conduit-web`, `downloads` under `vm.worldtree.network` | `dns-01` once the pin is dropped; reserved without an issuer while it is set | base routes or aliases of a `dns-01` apex |
| `identikey.me`, `identikey.io`, `zine.identikey.io`, `hypersigil.world`, `intentional.agency`, `mutualdream.net`, `provisions.coop`, `taskmaster.dev`, `park.worldtree.network` | `http-01`, or `manual` for as long as the name keeps a `[[cert]]` block | apex set to `"http-01"`; `mjolnir-xies` says these are served by HTTP-01 `[[cert]]` pairs today, and the adoption plan (D9) confirms each before it is moved |
| `*.identikey.me` | reserved, no issuer | no issuer can order it; it has none today either |
| `startupcentral.build` | `manual` while its block stays, otherwise reserved | Cloudflare origin certificate |

So the derived DNS-01 list is **eleven names, not six**: the six of the pin and the five exact names under `vm.worldtree.network`. The orchestrator accepted this (`steer.md`, point 2). It holds on two conditions the review named: the base file declares those routes and aliases as this table assumes, and none of the eleven has a `[[cert]]` block, which would make it `manual`. Both are read from `config check --json` on the host before the pin is touched, together with the same comparison for Mimir, and removing the pin is its own rollout step with its own undo (`mjolnir-xies`). None of the ten names in foreign zones is on the list. Which of the nine HTTP-01 names really are HTTP-01 certificates today is read from the adoption plan (D9) on the host, not assumed.

## D3. Authority and provenance are two records

Review round 1 showed that one word per directory cannot be both "who may replace this certificate" and "who produced the certificate being served": the word has to change before the new certificate exists, so after a refusal or a crash the two disagree. This design keeps two records and uses only the first for decisions.

### Authority: who may replace this name's certificate

Each name directory has a file `authority` holding one word and a newline:

- `dns-01`: the gateway's DNS-01 issuer, for a name the base configuration declares.
- `http-01`: the gateway's HTTP-01 issuer, for a name the base configuration declares.
- `request`: the gateway's HTTP-01 issuer, on behalf of a name in the requests file.
- `manual` is reserved for `mjolnir-gge.12.4`. Nothing in this change writes it.

A base HTTP-01 name and a requested name have different words on purpose. With one word, a name the operator stops declaring would pass to the next tenant request without anybody deciding it.

How the record is read:

| What the directory holds | Reading |
|---|---|
| no directory | unclaimed |
| a directory with no `authority` and no `bundle.pem` (empty, or only an attempt record or TXT ids) | unclaimed. This is the state a crash leaves between creating the directory and writing the record, and it is not read as DNS-01 |
| `bundle.pem` and no `authority` | `dns-01`. This is every directory on production today, all written by the DNS-01 issuer before this change, so nothing existing is rewritten |
| `authority` holds one of the three words | that word |
| `authority` cannot be read, is not a regular file, is larger than 64 bytes, or holds anything else | blocked |

The issuer acts on a name only when it is the name's declared issuer (D2), and compares the record with the declaration:

| Record | The name is declared by | What happens |
|---|---|---|
| unclaimed | anything | claim: write the issuer's own word durably (file synced, renamed, directory synced), then the attempt record, then the order |
| the issuer's own word | anything | order |
| another word | the base configuration (rule 1 or 3) | transfer: the operator moved the name. Rewrite the word durably, then order |
| `request` | the base configuration | the same transfer; a base declaration outranks a request |
| `dns-01` or `http-01` | the requests file only (rule 4) | **held**: no order. Logged once and reported |
| blocked | anything | no order. Logged once and reported |

**The incumbent is served through every row.** No row removes, renames or rewrites `bundle.pem`. A transfer changes one small file; the stored certificate stays in the catalog until a newer valid certificate for that single name replaces it under the existing rule.

**A failed transfer.** If the word cannot be written, the name is not ordered in this pass, its state is `blocked` with the write error, and the next pass tries again. The file is replaced by rename, so it holds either the old word or the new one, and both are states the table handles. If the word was written and the order then fails or the process dies, the record names the new issuer and the bundle is still the old leaf; the next pass continues from there. If the operator later withdraws the new declaration, the name is again declared by its earlier rule, and the same table applies in the other direction: a base declaration transfers it back; a request alone is held.

**Handing a name over without losing its certificate.** Revision 1 told the operator to remove the directory of a held name. That deletes the only exact copy of the certificate being served. Instead:

```
mjolnir-gateway cert authority show <name>
mjolnir-gateway cert authority set <name> dns-01|http-01|request
```

`set` runs as the gateway's user, replaces only the `authority` file (durably), prints the word before and after, and refuses a name that has no directory. It is how an operator releases a held name to requests, or clears a blocked record after looking at it. The bundle is not touched, so the certificate is served before, during and after.

**When a new declaration takes effect.** The issuer works from a snapshot of the loaded configuration, and today a pass keeps the snapshot it started with through every order. That changes:

- *Queued work.* Before it starts an attempt, the issuer takes the newest snapshot and decides the name's issuer again. A name whose declaration changed is handled under the new one, or dropped from this pass. A reload therefore takes effect before the next order starts, at most one attempt (five minutes) later.
- *Work in flight.* An attempt that is running when a reload arrives, or when `cert authority set` is run, finishes within its five minutes. Before it stores the certificate, the issuer reads the newest snapshot and the `authority` file again. It stores the certificate only if both still name it. Otherwise it drops the certificate, records the attempt as ended (state `superseded`), and leaves the incumbent in place. One order is wasted in that rare case; no certificate is ever stored under an authority that has moved.
- *Withdrawn names.* A name that leaves every rule is not ordered again. Its bundle and its authority stay, and it is served until it is unusable.

### Provenance: what produced the stored certificate

Each name directory may hold `provenance.json`:

```json
{"v": 1, "leaves": [{"sha256": "<64 lowercase hex of the leaf>", "by": "request", "stored_unix": 1798675200}]}
```

`by` is `dns-01`, `http-01` or `request` for a certificate the issuer obtained under that authority, and `adopted` for one copied from a `[[cert]]` block (D9). The entry is keyed by the fingerprint of the leaf. The issuer adds the entry for a new certificate before it replaces the bundle, and keeps at most two entries: the one that matches the bundle in place, and the new one. A crash between the two writes leaves an entry for a certificate that never arrived, which matches nothing and is harmless.

The gateway reports provenance for a stored certificate only when an entry's fingerprint equals the fingerprint of that certificate. Otherwise it reports `unknown`, which is also the answer for every bundle stored before this change. Because the key is the leaf, the record cannot name the wrong producer for the leaf being served, whatever the authority says and wherever a crash fell.

**Provenance decides nothing.** No order, transfer, hold or adoption reads it. It is in the answers of D7 and in the adoption plan so that an operator can see where a certificate came from.

Both files are unknown to the previous gateway binary, which enumerates bundles only and ignores other files in a name directory.

*Rejected: one record, as in revision 1.* See the opening of this section.

*Rejected: no record, declared issuer only.* A base name the operator stops declaring would leave a bundle that the next tenant request for the same host silently replaces.

*Rejected: the records inside `attempt.json`.* That file is removed after a successful issue.

*Rejected: provenance as a comment line inside `bundle.pem`.* It would be atomic with the leaf, but it changes the bytes the previous binary's reader parses, and the rollback depends on that reader.

## D4. The controller asks through one file

`cert-requests.json` sits beside the base configuration and is found from its path, so no configuration key names it and no old binary can trip over one.

```json
{"version": 1,
 "names": [{"name": "shop.example.com", "binding": "app", "binding_ref": "shop",
            "requested_by": "<user id>", "requested_unix": 1798675200}]}
```

`binding` is `app`, `site` or `operator`. `binding_ref` is the app name or the site name the lookup resolved, and `requested_by` is the caller's user id, or `seed` for a row the rollout seeded. The gateway reads `version` and each `name` and ignores everything else. The other fields belong to the controller; they carry the caller and the binding through admission so that the entitlement check of `mjolnir-nq5x` has what it needs (D11). The file is mode 0640, owner root, group of the gateway's user, because it now holds user ids.

**What the gateway does with it.** It reads the file at startup, on reload, and through `config check` and `config classify`, with the bounded regular-file reader the configuration uses. It accepts a file of at most 1 MiB (1,048,576 bytes; one byte more is refused) and at most 1,000 names, in file order; names after the thousandth are ignored and counted. A name must be a canonical lowercase ASCII hostname of at most 253 bytes with no wildcard, no trailing dot and no empty label; anything else is skipped, counted, and logged once, and the valid rows around it count. A `version` other than 1 makes the whole file unreadable. A missing file is an empty list. A file that cannot be read or parsed never stops a start or a reload: at startup the list is empty, on reload the previous list stays in force, and routes and certificates are published as usual. The file is not part of the configuration digest, so a request never disturbs the confirmation of a route publication.

**The gateway says which list it holds.** The answer of D7 carries the SHA-256 of the bytes of the requests file the gateway last accepted, the number of names it took and skipped, and, when the last read was refused, one word for the kind of refusal and the digest of the refused bytes. This is the acknowledgement the controller waits for.

**One controller process owns the file.** `Mjolnir.Gateway.CertRequests` replaces it whole. Nothing else in the controller writes it, so there is no read-modify-write between processes and no lock on any gateway file.

- *Durable replacement.* It writes a unique temporary file in the same directory, syncs it, renames it over the file, and syncs the directory. It does not use `BaseFile`, whose rename helper syncs neither. If any step fails, the caller gets an error and the request is not reported as accepted; the process then reads the file again and takes what is on disk as its list.
- *It never overwrites what it could not read.* At start it reads the file. A missing file is an empty list. A file that cannot be read, is not JSON, has a `version` other than 1, or has a row it cannot fully understand (no `name`, a wrong type) puts the process in a fault state: it writes nothing, `request` and `withdraw` return an error (`503 certificate_requests_unreadable` at the API), and it logs the reason. The operator repairs or moves the file. Fields it does not know in a row it understands are kept when the file is rewritten.
- *It retries until the running gateway has the list.* After every write, at start, and then every 60 seconds while they differ (every five minutes after ten tries), it compares the digest of its file with the digest the gateway reports. While they differ it reloads the gateway (`systemctl reload mjolnir-gateway`), at most once in ten seconds. A withdrawal is a change of bytes like any other and is retried the same way. So a controller that died after the rename and before the signal, or a reload the gateway refused, is repaired without another API call. A request for a name that is already in the file changes no byte, and still starts this comparison. While the base configuration itself is broken the gateway refuses every reload; the controller keeps trying and reports the list as not acknowledged.
- *When the gateway gives no usable answer* (no socket, a gateway that does not have the operation, a peer that is not the gateway service, a reply that fails its checks), the process cannot see an acknowledgement. It reloads once per change and once at start, and reports the list as not acknowledged.

*Rejected: a write command on a socket of the running gateway.* The socket of `add-gateway-serving-query` is read-only by design, and the campaign keeps files plus reload for what the controller tells the gateway.

*Rejected: issuing for every app domain and site alias without a request.* It removes an explicit step, multiplies orders by the number of aliases, and makes `mjolnir-nq5x` worse.

*Rejected: a `[[certificate]]` table in `gateway.d/apps.toml`.* Drop-ins may hold routes and aliases only, a boundary ADR 0024 keeps, and it would put certificate requests into the route digest.

## D5. HTTP-01 inside the pass

For an HTTP-01 name the issuer opens an order, takes the HTTP-01 challenge, and gives the serving side the token and its key authorization through one shared in-memory table. The existing handler for `/.well-known/acme-challenge/<token>` looks in that table first and then in the webroot directory, as it does today, so `cert issue` and the relay's script keep working while the gateway issues. The entry is removed when the attempt ends, on every path: success, refusal, timeout, a dropped certificate (D3), and a panic of the attempt. Nothing is written to disk for the challenge.

**The HTTP-01 path makes no Cloudflare call.** Today a pass returns at once when the token cannot be read, and every attempt looks up the DNS zone before it opens the account. Both become steps of the DNS-01 path only:

- The token is read, and the Cloudflare client built, only when a DNS-01 name is about to be attempted. A pass with no readable token skips the DNS-01 names, reports them as skipped, and works through the HTTP-01 names.
- The zone lookup, the TXT record and its cleanup belong to a DNS-01 attempt. An HTTP-01 attempt sends nothing to Cloudflare, with or without a token.
- The cleanup of TXT records left by earlier attempts runs only when the token is readable.
- The account is identified by the CA's directory address and the contact address. The Cloudflare token stops being part of that identity, so an HTTP-01 name can open or reuse the account without it.

The living requirement "No order for a zone the token cannot see" is narrowed to DNS-01 names in the delta for the same reason.

*Rejected: the issuer plants a file in the webroot.* A killed process would leave key authorizations on disk that nothing owns, and the directory is shared with `cert issue`. The handler keeps reading the webroot, so a separate issuer process (`mjolnir-08hs.6`) can use it later without a change on the serving side.

`mjolnir-gateway cert issue` stays as it is. It still refuses to write inside the store.

## D6. Order of work, waking, and limits

Revision 1 sorted one snapshot at the start of a pass and slept twelve hours after it. The review showed three gaps: a renewal that becomes due during a pass waits for the next one, deferred names have no stated time to be looked at again, and file order alone never reaches the tail of a long list. This section replaces that.

**A pass tries each name at most once, and chooses again after every attempt.** A pass starts at startup, on reload and at a wake time. Before each attempt the issuer takes the newest snapshot and the state of the store and picks, among the names this pass has not tried and that are eligible now, the first in this order:

1. names the base configuration declares: those with no usable certificate first, then by soonest expiry;
2. renewals of requested names, by soonest expiry;
3. requested names with no certificate (first issues), in the order of the requests file, starting after the cursor.

A name is eligible when its declared issuer may act on it (D3), it is due (no usable certificate, or inside the renewal lead), its recorded wait is over, and, for class 3, the first-issue allowance has room. The pass ends when nothing eligible is left. Because the choice is made again each time, a renewal that becomes due while a first issue is running is the next order, not something for the next pass. One order runs at a time, as today, and a tenant can only delay another tenant's first certificate, never an operator name or a renewal.

**The cursor.** The issuer remembers the last requested name it gave a first-issue order. The next first issue is the first eligible name after it in file order, wrapping at the end. A name whose first attempt failed has its own recorded wait and comes round again in turn, not at the head. The cursor is in memory; after a restart it is at the top of the file.

**Wake times.** After a pass the issuer sleeps until the earliest of: the pass interval (twelve hours, as today, now only an upper bound); the instant a wanted name with a usable certificate enters its renewal lead; the end of the recorded wait of a due name; the instant the first-issue allowance frees a place, when first issues were deferred; the end of an account wait. It wakes no later than 60 seconds after that instant, and a reload wakes it at once. This also changes DNS-01 names: a failed name is tried again when its wait ends (one hour, doubling to a day) and no longer at the next twelve-hour tick. A name whose zone the token cannot see is not looked up again until the next reload or the pass interval.

**What can be promised about delay.**

- A renewal that becomes due starts within ten minutes, plus five minutes for each due name ahead of it in the order above (names of class 1, and renewals that expire sooner). Ten minutes covers the 60-second wake, one attempt already in flight, and margin.
- A requested name without a certificate gets its first order within ⌈F ÷ 10⌉ hours of becoming eligible, where F is the number of requested names without a certificate that are eligible at that time, plus the time taken by classes 1 and 2. With the file's limit of 1,000 names the worst case is 100 hours.
- Neither bound says anything about the CA. Local order and local limits do not create capacity at the CA; a rate limit there shows up as failed orders with their own waits.

**Limits on HTTP-01 orders.**

- A name with a usable certificate outside its renewal lead is not ordered.
- Any incomplete attempt makes that name wait at least one hour, doubling to a day, written to disk before the order, so a restart cannot order again at once. This is the limit that holds across restarts.
- At most ten first-issue orders for requested names are created in any sixty minutes **of one process's lifetime**. The count is in memory and a restart clears it (DECISION 7 on `mjolnir-08hs`: the simpler promise). The delta says so in the requirement itself. Across restarts the only bound is the per-name wait above; `mjolnir-08hs.3` may make the count durable. An order counts when it is created, whatever its outcome, including a timeout.
- The requests file holds at most 1,000 names.

**An account failure is not a name's failure.** One ACME account serves every name, so the two must stay apart, as they are for DNS-01 today. When the account cannot be opened or registered, no name is ordered until the account's wait ends; no attempt record is written or lengthened, no first-issue place is used, and the state is reported as the account's, with the end of its wait (D7). When one order fails, only that name gets a wait and the pass goes on to the next name.

**`mjolnir-l2g1` is fixed by construction.** There is no "soonest due host" any more. Every due name gets its turn in every pass, a failure records that name's own wait, and the pass moves on. The living requirement that one name's failure delays the names after it by at most five minutes now covers HTTP-01 names.

**`mjolnir-v8g6` is fixed by construction.** The directory is the name itself; `_wildcard.` cannot collide because a hostname has no underscore; and only canonical names are accepted, so two names never share a directory and no name can leave `names/`. Key and chain are one file and one rename.

## D7. What the controller still does

`Mjolnir.API.Certs.issue/2` keeps its lookup (app, then live site alias, then 404) and every refusal it has today. Then, in this order:

1. **One question to the offline loader.** It runs `mjolnir-gateway config classify --json <host>` once (D8). The answer gives the host's class, whether this gateway orders requested names (`http01`), and the name's declaration. This one invocation serves the app branch and the site branch, and it is the only loader policy on this path (see "One loader policy" below).
   - A binary that does not know `--json`, or `http01` false: `503 certificate_requests_unsupported`.
   - The base file cannot be read and is not missing: `503 gateway_config_unreadable`.
   - Site branch, class `Local` or `Iroh`: `409 host_routed_elsewhere`, as today.
   - The name is `manual`, or reserved without an issuer: `409 name_managed_by_gateway`, with the declaration in `detail`.
   - The name is declared by the base configuration with `dns-01` or `http-01`: the gateway orders it by itself. No request is written; do step 2, skip steps 3 and 4, and wait as in step 5.
   - Otherwise (requested already, or undeclared): continue.
2. **Look before writing.** It asks the running gateway about the host (the operation below) and keeps three things: whether the name is already served exactly, the gateway's instance id, and the issuer's attempt counter. If the gateway gives no answer it keeps nothing and goes on.
3. **Admission.** `CertRequests.request/2` receives the name, the binding and the caller. A name already in the file changes nothing (its binding fields are updated when they differ). For a new name: installs frozen (D10) gives `503 certificate_installs_frozen`; a full file gives `503 certificate_requests_full`; a file in the fault state of D4 gives `503 certificate_requests_unreadable`; a write that is not durable gives `503 certificate_requests_unwritable`. Nothing is written in any of these cases.
4. **Acknowledgement.** The reconciliation of D4 runs: reload until the gateway reports the digest of the file. It continues in the background after this call returns.
5. **Wait.** One deadline of 120 seconds, measured on a monotonic clock from the moment admission is settled, covers steps 4 and 5. Once a second it asks the gateway about the host.
   - `200` with `status` `unchanged` when step 2 saw the name served exactly.
   - `200` with `status` `installed` and `not_after` when an answer shows the name covered, selected as an exact entry, and the TLS listener bound.
   - `500 cert_issue_failed` when the name's last attempt failed and that attempt is newer than step 2: same instance and a higher attempt number, or a different instance. The body carries `reason`, the one word the gateway gave for the kind of failure. Without the observation of step 2 no failure is attributed, and this answer is not given.
   - `202` with `status` `pending` and `not_after` null when the time runs out.
   The request stays in the file in every case, and the gateway retries after its recorded wait.

The controller no longer starts `cert issue`, reads PEM files, writes under `/etc/mjolnir/certs`, edits `gateway.toml`, or renews. `Mjolnir.Gateway.Certs`, `renew_due`, `BaseFile.transact/1` and the timer units are removed. `remove_acme_pin/1` goes with them; dropping the pin becomes an operator edit checked with `config check` (`mjolnir-xies`).

### One loader policy on the issue path

Today the site branch classifies the host with the tolerant loader (`config classify`: a drop-in that does not parse is skipped, a missing base file is an empty table), which is also how the running server treats drop-ins. Revision 1 added a strict `config check` on the same path, and the two disagree on exactly those two cases. This revision uses the tolerant loader for the whole issue path, once, and takes the issuer policy from the same answer. That is sound because the policy depends on the base file and the requests file only: a drop-in can add no name and no declaration.

The living requirement changes in one place, and the delta amends it explicitly: a missing base file is still classified `Reject` and classification still refuses nothing, but a gateway without a base configuration orders no certificate, so the call now ends in `503 certificate_requests_unsupported` and writes nothing. A drop-in that does not parse is still skipped, and the request goes on. `config check` stays strict and stays the operator's and the publisher's tool; the issue path no longer calls it.

### The `certificates` operation on the serving socket

This design invents no second channel and no second client. It uses the socket of `add-gateway-serving-query` as that contract defines it after its amendment (its D2, D4, D7 and D16), and it obeys the three rules that contract sets for every operation.

- **It only reads.** It changes no route, certificate, configuration, counter or file.
- **An unknown operation is `bad_request`, and that means "this gateway does not have the operation".** A gateway built before this change answers `certificates` that way. The controller reads it as exactly that and never as a missing socket; the fallback of that contract's D11 is about confirming a publication and is not involved. For certificates there is no fallback at all.
- **It states its instant.** A certificate answer does not come from the prepared `applied` bytes, because the catalog changes when a certificate is stored, without a load. The operation takes one snapshot of the certificate catalog, the same value the TLS listener reads, and `certificates` and `host.served` both come from that one snapshot. It then reads the issuer's published state, a value only the issuer writes, for `issuer`, `requests` and `wanted`. Those are two instants, a few instructions apart, and no decision of the controller combines them: "served" is read from the catalog part alone and "failed" from the issuer part alone. The operation does not take the status lock of that contract's D3 and moves none of `started`, `finished` and `generation`; storing a certificate moves none of them either.

**On the controller's side every read goes through `Mjolnir.Gateway.Serving.fetch`.** This change gives that function a second request line and a second list of checked fields. Everything else is the code that contract builds and is used as it is, not copied and not relaxed: the check that the answering peer is a process of the gateway's unit, before the connection and after the answer; the one deadline of one second; the separate process with a capped heap; reading to the first newline within 8 MiB; decoding with string keys; and handing the caller a new term that holds only the checked fields. The request line is one of two fixed shapes. The host in it is a name the controller has already made canonical, from the API call or the registry; nothing the controller sends is taken from a reply.

The setting `MJOLNIR_GATEWAY_SERVING_QUERY` chooses how a publication is confirmed. It does not govern certificate reads: with `off` the controller still asks the socket about certificates, because nothing else can answer. (That contract's D11 says of `off` that "the socket is never asked". This is the one sentence of the sibling that this design reads more narrowly; it is listed at the end under "After the sibling's amend".)

Request: `{"v":1,"op":"certificates"}`, or `{"v":1,"op":"certificates","host":"shop.example.com"}`. Answer:

```json
{"v": 1,
 "instance": "<as in the serving answer>",
 "listeners": {"tls": true, "quic": false},
 "requests": {"sha256": "<64 hex, or null>", "count": 14, "skipped": 0, "refused": null},
 "issuer": {"attempt_seq": 41,
            "account": {"state": "ok", "until_unix": null, "kind": null},
            "first_issue": {"used": 3, "limit": 10, "next_place_unix": null}},
 "certificates": [
   {"host": "shop.example.com", "names": ["shop.example.com"], "more_names": false, "source": "stored",
    "authority": "request", "produced_by": "request",
    "not_before": 1798000000, "not_after": 1805776000,
    "sha256": "<64 lowercase hex of the leaf>", "issuer_dn": "C=US, O=Let's Encrypt, CN=R11"}],
 "wanted": [
   {"name": "shop.example.com", "issuer": "http-01", "declared_by": "request", "authority": "request",
    "state": "ok", "next_permitted_unix": null,
    "last_attempt": {"seq": 40, "state": "stored", "kind": null, "ended_unix": 1798000100}}],
 "host": {"name": "shop.example.com",
          "declared": {"issuer": "http-01", "declared_by": "request"},
          "covered": true, "exact": true,
          "served": {"host": "shop.example.com", "source": "stored", "not_after": 1805776000, "sha256": "<64 hex>"}}}
```

- `listeners.tls` is true when the gateway has a TCP TLS listener bound. A catalog exists even when the configuration has no TLS listener at all, so a certificate in the catalog is not yet a certificate anyone can be handed.
- `requests` is the acknowledgement of D4: the digest of the requests file last accepted (`null` when none was ever read), and `refused`, which is `null` or `{"kind": "io" | "parse" | "version" | "too_large", "sha256": "<digest of the refused bytes>"}`.
- `issuer.attempt_seq` counts every attempt the issuer has started in this process, for any name. `account` and `first_issue` are the two shared states of D6.
- `certificates` is the catalog: every `[[cert]]` entry (`source: "cert"`), every stored bundle (`stored`), the previous combined certificate (`combined`) and the static one (`static`). `host` is the name the catalog looks the entry up by: the configured host of a `[[cert]]` block, or the stored name; it is `null` for the last two. It is separate from `names`, the names in the certificate, because a block's host can be covered by a wildcard name and equal none of them. `names` holds at most 100 names, and `more_names` says that the certificate has more. `authority` and `produced_by` are the two records of D3 and are `null` for entries that are not stored. No key material and no file path is in the answer.
- `wanted` has one entry for each name the configuration declares or reserves and each requested name, with the issuer's word on it: `ok`, `due`, `running`, `waiting`, `deferred` (the first-issue allowance is used up), `held`, `blocked`, `zone_not_visible`, `reserved`, `manual`. `last_attempt` is in memory and is `null` after a restart; `seq` is the value `attempt_seq` had when that attempt started, so two attempts in the same second, or a retry, are never confused. Its `state` is `running`, `stored`, `failed` or `superseded`. `next_permitted_unix` comes from the attempt record on disk.
- `host` is present when the request named one. `served` is what the TLS listener would select for that server name, computed by the same selection function on the same snapshot, not by a copy of its rule. It is `null` when the selection yields no certificate at all, or when `listeners.tls` is false; `covered` and `exact` are then false. `covered` is also false when the selection yields only the default certificate. `exact` is true when the certificate was selected as an exact `[[cert]]` or an exact stored name.
- When the request names a host, `certificates` and `wanted` hold only the entries for that host, so the once-a-second question of step 5 has a small answer. Without a host the answer is the whole catalog; at the file's limit of 1,000 names that is under 2 MiB, inside the socket's limit of 8 MiB, and an answer that would be larger is the socket's `too_large`.

**No message text crosses the socket.** That contract reports a refused reload as a `kind` word from a closed list, because the loader's message can quote configuration. This design follows the same rule, and has a stronger reason: the CA's text for a failed HTTP-01 validation quotes what the tenant's own server answered. So a failure is one word, and the full message stays in the gateway's journal, where it is logged today.

- A failed attempt has `kind`: `validation` (the CA could not validate the challenge), `rate_limited`, `rejected_name` (the CA refuses the name, a CAA refusal included), `ca_error` (any other answer of the CA), `ca_unreachable`, `timeout` (the five-minute limit), `dns` (Cloudflare or the zone; DNS-01 only), `store` (the certificate was not acceptable or could not be written), `internal`.
- A waiting account has `kind`: `rate_limited`, `ca_error`, `ca_unreachable`, `timeout`, `internal`.
- The only free text in the answer is `issuer_dn`, the name of the CA taken from the certificate. The API returns that text today. The gateway cuts it to 255 bytes and replaces every byte outside printable ASCII.

**The answer is used whole or not at all.** In the manner of that contract's D7, `Serving.fetch` returns the checked answer only when all of this holds, and `:unavailable` otherwise, logging a word for the failed check and never bytes of the reply:

- `v` is 1, there is no `error` member, and `instance` is 32 lowercase hex characters.
- `listeners.tls` and `listeners.quic` are booleans.
- Every count, attempt number and time is an integer from 0 to 2^63 − 1, or `null` where the list above allows it.
- Every digest and fingerprint is 64 lowercase hex characters, or `null` where allowed.
- Every word (`source`, `authority`, `produced_by`, `issuer`, `declared_by`, each `state`, each `kind`) is one of the words listed in this section.
- Every `host`, `name` and entry of `names` is at most 253 bytes of lowercase letters, digits, hyphens and dots, with an optional leading `*.`.
- `names` has at most 100 entries; `certificates` at most 4,096; `wanted` at most 2,048.
- `issuer_dn` is at most 255 bytes of printable ASCII.
- When the request named a host, `host.name` equals it, and `covered` and `exact` are false whenever `served` is `null` or `listeners.tls` is false.

A certificate the issuer stores appears in the next answer without a reload.

**What "no answer" means here.** `Serving.fetch` gives a checked answer, or says the entry is absent, or that the answer is unavailable, or, new with this change, that the gateway does not have the operation (`bad_request`). The last three are told apart in the log and in `CertRequests`' status. For what the controller says about a certificate they have the same effect, because there is nothing to fall back to: a request that was admitted returns `pending`, and no positive statement is made.

### What existing callers see

Existing API clients and the `mj` client that is installed today keep working without a change.

- **`POST /api/certs/issue`** still answers with `fqdn`, `status` and `not_after`, no PEM. `not_after` stays a string in the form the API returns today (the `notAfter` text of `openssl x509`, for example `Mar 20 12:00:00 2027 GMT`) or null. The deployed `mj cert issue` accepts any 2xx status and prints `status` and `not_after`, so a 202 prints `pending` and exits zero. 409 and 503 reach it as an error message with the body, like any refusal today.
- **`GET /api/certs`** still answers `{"certs": [{"host", "not_after", "issuer", "sans"}]}`. The controller builds it from `certificates`: one entry for each distinct `host` of a `cert` or `stored` entry (when both exist for a host, the one the listener selects), `sans` from `names`, `not_after` formatted as above, `issuer` from `issuer_dn` (the form current OpenSSL prints with `-issuer`). The filter is the one in force today, applied to `host`: the operator sees every entry, anyone else sees app domains they own and hosts that are live site aliases, and an unreadable alias index omits that host without failing the list. The operator now also sees the DNS-01 names; that is the only addition. When the gateway gives no answer the list is `503 gateway_unavailable`, because an empty list would be a false statement.
- **`cert_present` stays a boolean** wherever it is a boolean today (the answer to setting a domain, and the status of an app that has a custom domain; it stays null for an app without one). It is true only on positive evidence: an answer that shows the host covered, by a usable certificate, with the TLS listener bound. It is false in every other case, including when the gateway gave no answer. The deployed client refuses anything but a boolean there, so "unknown" gets its own new field beside it: `cert_state` is `served`, `absent` or `unknown`. A client that does not know the field ignores it; the new `mj` prints `unknown` and says the gateway did not answer.

## D8. What the offline loader reports

**`config check --json`** stays strict, keeps `version: 1`, and gains two keys, which the deployed controller ignores:

```json
"http01": true,
"certificates": [
  {"name": "zine.identikey.io", "issuer": "http-01", "declared_by": "domain", "apex": "identikey.io", "reason": null, "requested": false},
  {"name": "alice.vm.worldtree.network", "issuer": null, "declared_by": "domain", "apex": "vm.worldtree.network", "reason": "not_in_pin", "requested": false}]
```

`http01` is true when ACME is enabled. `certificates` has one row for every name the base configuration declares or reserves and for every requested name. `declared_by` is `pin`, `cert`, `domain` or `request`. A reserved name has `issuer: null` and a `reason`: `not_in_pin`, `certificates_none` or `wildcard_needs_dns01`. `apex` is the `[[domain]]` that decided under the tie rule of D2. A requested name that a base declaration outranks appears once, under the base declaration, with `requested: true`. `names` keeps its meaning: the DNS-01 list. `--requests FILE` substitutes a candidate requests file, as `--replace` does for a drop-in.

**`config classify --json <host>`** uses the tolerant loader `config classify` already uses, and prints one object instead of one word:

```json
{"version": 1, "host": "shop.example.com", "class": "reject", "http01": true,
 "declared": {"issuer": "http-01", "declared_by": "request", "apex": null, "reason": null}}
```

`declared` is `null` for an undeclared name. A missing base file gives `class: "reject"`, `http01: false` and `declared: null`. Without `--json` the command prints the one word it prints today. `--requests FILE` works as above.

## D9. Adoption: the existing certificates move by copy

`mjolnir-gateway cert adopt` has three verbs. It reads the `[[cert]]` blocks from the raw text of the base file, not from the loaded configuration, because the loader drops blocks it cannot use (a wildcard host, for one) and the plan has to show those too.

**`plan`** writes nothing. One row for each `[[cert]]` block: host, paths, the names in the certificate, the issuing organisation, `not_after`, the instant the gateway would begin refusing it, whether the old nightly renewal serves the row (every host that is not a wildcard), the issuer and authority the name would have **if its block were removed**, an action, and **the renewal owner after the handoff**.

- Action `adopt` needs: a certificate that is valid now, whose only name is the host, whose key matches, and a declaration after removal of `http-01` by the base configuration (authority `http-01`) or by a request (authority `request`).
- Everything else is `keep`, with the reason: several names, a wildcard host, not valid, key mismatch, unreadable, `dns-01` after removal, or no declaration after removal.
- The renewal owner is `gateway http-01`, `gateway dns-01`, `operator` (a kept block: the operator replaces its files, as for the Cloudflare origin certificate), or **`none`**. A row the old timer serves must not end as `none`: keeping its block does not give it a renewer. `plan` exits non-zero while such a row exists, unless the operator names it with `--accept-unrenewed <host>`, which the plan then prints with the date the certificate ends. The other ways out are a request for the name (an operator request by rpc makes it adoptable) or a `certificates` key on its apex.
- The plan prints the earliest refusal instant over all rows and the abort instant derived from it (D10).

**`apply`** runs as the gateway's user, with the gateway running. For each `adopt` row:

1. It refuses the row before writing anything if the name's directory exists in the store in any form. The one exception is a directory that already holds the same leaf and the authority this row would write: that row is `already adopted`. The same leaf under another authority, or with no authority record, is refused as a conflict and reported; the operator settles it with `cert authority set`.
2. It builds the whole directory in a staging place beside `names/` on the same filesystem (`acme/adopt-staging/`): `authority`, `provenance.json` with `by: "adopted"`, and `bundle.pem` written in the layout the issuer writes (key, then the full chain). Each file and the staging directory are synced.
3. It reads the staged bundle back through the store's reader, the same parser the previous binary uses, and compares the key and every certificate of the chain with the source files. A difference refuses the row.
4. It publishes the directory with a rename that fails if the destination exists (`renameat2` with `RENAME_NOREPLACE` on Linux). There is no moment at which it can replace anything: if the daemon, or a second `apply`, created the directory after step 1, the rename fails, the row is refused, and what the other writer put there is untouched.
5. It syncs `names/` and `acme/`. A sync that fails makes the row `not durable` and the exit status non-zero. A second run finds the row `already adopted`, syncs again, and reports success only when the sync succeeds.

Because the directory appears complete or not at all, there is no instant at which the store holds an adopted bundle without its authority. Leftovers in the staging place are removed at the start of the next run. `apply` never touches the files of the block, the configuration, or `issued/`.

**`verify --candidate FILE`** runs as the gateway's user and compares the live base file with an edited one, using the requests file the gateway will actually read (or `--requests FILE`). For every `[[cert]]` host the candidate no longer has, all of these must hold, and it names each host that fails and exits non-zero:

- the candidate loads under the strict loader, and ACME is enabled in it (with ACME off the gateway serves nothing from the store);
- the name has a declared issuer in the candidate, `dns-01` or `http-01`, and the store's authority record is the word that issuer acts under, so the name is neither held nor blocked;
- the catalog built from the candidate and the store, by the function the daemon uses, selects for that host the stored entry of that exact name, usable now, and its leaf equals the leaf of the removed block;
- key and full chain in the store equal the source files, read through the store's reader.

"No declaration after removal" is the row that prevents the loss of renewal that review 1 of `add-gateway-apex-certs` found (its finding 3), and the renewal-owner column extends the same check to the blocks that stay.

A certificate with several names cannot be adopted. To move such a host later, the operator obtains a single-name certificate with the one-shot `cert issue`, points the block at it, and adopts that.

*Rejected: the daemon adopts a block when the requests file names its host.* A tenant request could then make the gateway copy the key of an operator's manual certificate into the store.

*Rejected: `apply` writes through the issuer's bundle writer, as in revision 1.* That writer replaces the destination and can report success without durability; a commit by the daemon after `apply` looked could be overwritten.

*Rejected: ordering fresh certificates instead of copying.* About 25 orders at one moment, each needing its name to reach port 80 right then, for certificates that are already valid.

## D10. Rollout, one order

The rollout has one order and one rule: the old nightly renewal keeps running until the handoff, and from the handoff until the rollback window is closed nothing may enter that the rollback could not carry back.

### The freeze

The controller has one new setting, `MJOLNIR_CERT_INSTALLS`, with two values. `open` is normal operation and is what an unset value means, so a new host issues certificates without anyone having to find the setting (`steer.md`, point 6). `frozen` refuses a certificate request for a name that has none yet: `POST /api/certs/issue` answers `503 certificate_installs_frozen`, with a `detail` that says new certificate installs are paused while a certificate migration can still be rolled back, that certificates already installed keep being served and renewed, and when the pause is due to end. A value that is set and is neither word is treated as `frozen` and logged as an error at start, so a misspelt `frozen` cannot open the door. Names that already have a request, and names the base configuration declares, are answered as usual, because they add nothing. Requests are not withdrawn while frozen. Setting an app's domain is not frozen: it creates a route, which the previous release understands. `MJOLNIR_CERT_INSTALLS_FROZEN_UNTIL` holds the planned end as text for the message; once it has passed and the setting is still `frozen`, the controller logs an error every hour.

**The running controller says which mode it is in.** Because the default is `open`, the handoff cannot rely on the file `/etc/mjolnir/env`; it has to hear it from the process. `Mjolnir.Gateway.CertRequests.status/0`, called through the release's `rpc`, returns the mode in force in the running process (`open` or `frozen`), the stated end, the number of requests, and whether the gateway has acknowledged the list. The controller also logs one line with the mode when it starts. Step H1 calls `status/0` after the new release is active and does not go on to H2 unless the answer is `frozen`. If it is `open`, the handoff stops there: nothing has been seeded or copied yet, the operator sets the value, restarts the controller and asks again.

The freeze is what makes a plain restore sufficient. Every name that has a certificate at the freeze is an inventory row, no row is added afterwards, and so the base file saved at the handoff contains a block for every one of them.

### Steps

| Step | Change | Who serves an inventory row | Who renews it | New installs | Undo |
|---|---|---|---|---|---|
| R0 | Save gateway binary and unit, the controller release, `gateway.toml`, `gateway.d`, and the two timer units with their enabled state. Run `plan` from the staged new binary, not an installed one. Rehearsal R0a | block | nightly timer | old path | nothing changed |
| R1 | New gateway, configuration unchanged | block | nightly timer (the old controller runs the one-shot of the new binary) | old path | restore binary and unit |
| R2 | Proof: the operator declares one name that has no certificate today under a `[[domain]]` with `certificates = "http-01"` and reloads. The gateway issues it into the store | block | nightly timer | old path | remove that block, reload |
| R3 | Gate, no change: every inventory row is at least seven days from refusal (a row that is not is renewed through the old controller's rpc first); `plan` gives every row a renewal owner; the new controller release is built and staged | block | nightly timer | old path | |
| H1 | **Handoff begins.** Set `MJOLNIR_CERT_INSTALLS=frozen` and the end time in `/etc/mjolnir/env` (the old release ignores both). Stop and disable the timer; confirm its service is not running and no `cert issue` process is running; activate the new controller. **Check: `CertRequests.status/0` on the running controller answers `frozen`. If it does not, stop here** | block | nobody, for at most two hours | refused, 503 | activate the saved release, restore the timer units and their state |
| H2 | Baseline: save `gateway.toml` again. For every row, handshake with the origin address directly, with the row's host as server name, and record fingerprint and `not_after`. Where an edge fronts the name, record the public result separately; it is not evidence about the origin | block | nobody | refused | as H1 |
| H3 | Seed: `CertRequests.seed/0` and the operator requests decided in R3. Set `certificates` on the apexes of D2. Reload, and wait for the gateway to acknowledge the list. `plan` again: no row is `none` | block | nobody. A base name set to `http-01` with no block and no certificate is ordered now | refused | remove the keys, reload, then as H1. Seeded rows are inert while blocks exist; the seed is recorded apart from ordinary requests |
| H4 | `apply` | block (the copy in the store is shadowed) | nobody | refused | as H3; the copies are inert under their blocks |
| H5 | `verify --candidate`, remove the adopted blocks, `config check`, reload. Probe every row at the origin as in H2 | store for adopted rows, block for kept rows | the gateway's issuer for adopted rows; the owner named in `plan` for kept rows | refused | procedure RB |
| W | Rollback window. Nothing changes | as H5 | as H5 | refused | procedure RB |
| R6 | **Close.** Set `MJOLNIR_CERT_INSTALLS=open`. The human's go-ahead: after this the saved release and the saved base file are no longer rollback targets for certificates | as H5 | as H5 | new path | none; repairs go forward |
| R7 | Later, a bead of its own: delete `/etc/mjolnir/certs/<slug>` of adopted rows and `issued/`. Only paths in the inventory that no block references, and only after R6 | store | issuer | new path | none; this is the deletion |
| R8 | `mjolnir-xies`: drop the pin, after the previous gateway binary is no longer a rollback target and the candidate name sets were compared, Mimir included | | | | restore the pin, reload |

**Two fingerprint rules.** The copy must be *equal*: `apply` and `verify` compare key and full chain with the block's files, and nothing else is accepted. Live serving after H5 may show a *verified successor*: a row that was already inside its renewal lead is renewed by the issuer as soon as the reload makes it the name's renewer, possibly before the probe. The probe at H5 therefore accepts either the fingerprint recorded at H2, or a certificate that the gateway's answer (D7) lists as the stored entry for that exact name with the fingerprint the handshake returned, a single name equal to the host, and a later `not_after`. Anything else fails the step.

**Abort times.**

- H5 must pass within two hours of H1. If it has not, or any check from H1 to H5 fails, the handoff is undone in reverse order and the timer runs again. Two hours without a renewer is safe because R3 required seven days on every row.
- Let E be the earliest refusal instant of any inventory row at H2, counted on the certificates in the blocks' files, because those are what a rollback puts back. The window is planned at 48 hours. It ends, by R6 or by RB, no later than the earlier of seven days after H1 and E minus 48 hours. The 48 hours are the recovery time: restoring the files and the release, then renewing the rows nearest their end through the old rpc one at a time, with room for a refused order's one-hour wait. R3's seven days make this at least five days after H1.
- The abort instant is printed by `plan`, written into the rollout bead as the due date of R6, and put into `MJOLNIR_CERT_INSTALLS_FROZEN_UNTIL` at H1, after which the controller's hourly error is the monitor.

### Procedure RB: what restores renewal for every name present at the freeze

RB is one procedure, whichever program is being rolled back, and it is allowed only between H5 and R6.

1. Restore the base file saved at H2, run `config check`, reload. Every inventory row has its block again, pointing at files nothing has touched.
2. Activate the saved controller release and restore the two timer units and their enabled state. That release lists blocks, and every name that had a certificate at the freeze has one.
3. If the gateway is being rolled back as well, install the saved binary and unit now, after step 1, and restart.
4. Run the old renewal rpc, one certificate per run, until no row is within fourteen days of its end; then confirm the old `GET /api/certs` lists every row and the origin probes pass.

What stays true on each path:

| Rolled back | Serves a row | Renews a row | Notes |
|---|---|---|---|
| controller and base file; gateway stays new | the block, while its certificate is usable; otherwise the stored bundle, by the existing selection order | the old nightly timer, through the block | the new gateway sees a block for every row, so each is `manual` and it orders nothing for them. Requests left in the file are inert under the blocks |
| controller, base file and gateway | the same | the old nightly timer | the old binary ignores `certificates`, the requests file, `authority`, `provenance.json` and the staging place, and keeps serving single-name bundles from the store with ACME on |
| gateway only | | | **not an allowed state.** The old binary renews the pin and nothing else, so adopted rows would have no renewer. A gateway rollback inside the window always includes steps 1 and 2 |
| controller only | | | **not an allowed state** for longer than it takes to do step 1. The old controller reads blocks, so it would report an adopted row as absent and its timer would not renew it; the new gateway still does |

A block restored by RB can hold an older certificate than the store, because the issuer renewed the row during the window. The block is selected while it is usable, so the older certificate is served, and it is valid. Step 4 brings it forward. If the block's certificate has become unusable, the selection passes it over and serves the stored one. A name that had no certificate before the rollout (the proof name of R2, or a base name first ordered at H3) goes back to having no renewer after RB; its stored certificate is served until it ends, and `plan` lists such names as new in this rollout.

After R6, a new name has only a request, and no restore of old files gives it a block. Rolling back either program is then a forward repair, not this procedure.

**Mixed versions outside the window.** A new controller beside a gateway binary that does not know `config classify --json` writes nothing and answers 503. A new controller beside a running gateway without the socket, or one that answers `certificates` with `bad_request` because it does not have the operation, admits a request and answers `pending`, never anything positive. The review found this distinction sound and it is unchanged. The rollback of route confirmation itself belongs to `add-gateway-serving-query`.

### Rehearsal R0a

In a Mjolnir VM, with a copy of the shape of the production configuration, the stand-in CA issuing short-lived certificates, and the real previous binaries of gateway and controller:

1. R1 to H5 forward, with one row already inside its renewal lead at H5: the issuer renews it and the probe accepts the successor, and refuses an unrelated certificate.
2. An install attempted in the window is refused with `certificate_installs_frozen`. With the setting left out at H1, `status/0` answers `open` and the handoff stops before H2.
3. RB with the gateway kept: the old timer renews a row through its next due date, and the old list shows every row.
4. RB with both programs: the previous gateway starts on the result (authority and provenance files, requests file and staging place present), serves every row, and the old timer renews a row through its next due date.
5. A paused handoff: H1 done and H5 not reached in time. The undo runs and the old timer renews a row that is due.
6. The uid, mode and readability of every file `apply` reads and writes, as the gateway's user.

## D11. `mjolnir-nq5x` stays separate

`mjolnir-nq5x` (an app owner can bind a hostname nobody entitled them to, and get its certificate) is not fixed here. Revision 1 said this change does not make it worse. The review showed that claim was too broad, so this section says what gets better, what changes, and what is still open.

Better:

- A tenant can no longer obtain a certificate for a name the base configuration declares or reserves (D2, enforced in the gateway; the 409 of D7 is only the early answer). Today the same request retargets the operator's `[[cert]]` block.
- A requested name cannot replace a certificate held under an operator's authority (D3).
- First certificates for requested names are limited and cannot delay operator names or renewals (D6). Today orders are not limited at all.

Changed, and it cuts the other way:

- **A failed request now persists.** Today a failed issue leaves nothing behind, and only installed blocks are renewed. After this change the name stays in the file and the gateway tries again after each wait, up to once a day, whether or not the binding still exists. A caller who can pass the lookup once can therefore cause repeated orders for a name until an operator withdraws it.
- The limit of 1,000 names is global. There is no allocation per owner, so one owner can fill it.

Carried through admission, so the entitlement check has what it needs:

- Every row records the binding kind, the app or site it resolved to, and the caller (D4). `CertRequests.request/2` is the only function through which a tenant name enters the file.
- *Seeding* (H3) records binding and reference as the lookup resolves them and `seed` as the caller. A block host that resolves to neither an app domain nor a live alias is not seeded; the operator decides it by hand.
- *Reassignment.* When a name that is already requested is requested again through another binding or by another caller, the row's binding fields are updated to the newer one. The name stays, and nothing is ordered because of it.
- *Withdrawal.* Nothing withdraws a request automatically in this change. `withdraw/1` is an operator rpc. A request outlives its binding, as an installed block does today.
- *The registry.* Admission reads the registry to find the app that has the domain and never writes it. A row of the requests file names the app, never a VM, so it holds nothing that a deploy or a domain edit could make stale. `add-gateway-serving-query` D15 changes a domain edit into `Registry.set_domain`, which edits the domain of the row as it is at that moment; this design fits it unchanged: setting or removing a domain adds and withdraws no request, and the `cert_present` it returns is the read of D7.

Left to `mjolnir-nq5x`: the entitlement check itself, uniqueness of a hostname at the moment a registry row is written, automatic withdrawal when a binding ends, and an allocation per owner.

## D12. What the next nodes inherit

**`mjolnir-08hs.3` (single issuance state).** It inherits, per name: the authority word, the provenance entries, the bundle, the attempt record, the TXT ids. This change adds two small files per name and one ordering rule (authority is durable before the first attempt record; a provenance entry before its bundle) and no new directory level. Every write goes through the store module, the two operator commands included, so .3 changes one place. Left to .3: one file or SQLite, the single commit point, merging the records, making the first-issue count and the cursor durable, and the crash tests A1, A2, A5, A6. Account persistence is not per-name state: `acme/account.json` is written by the ACME module when the account is opened, and a registered key that was not written is kept in memory and written later. This design recommends that .3 put the account key inside its commit point, because losing it means a new account and the CA's limits on new accounts; this change leaves it where it is. The requests file is input written by the controller and is not issuance state; it stays its own file.

**`mjolnir-08hs.6` (separate issuer process).** Not decided here, and not closed off. The issuer still takes a snapshot in and hands certificates out. A separate process would need four things that cross in memory today, and the webroot covers only the third: (1) the wanted list and requests going in, and the per-name and account state coming back for the answers of D7; (2) publication of a stored certificate to the serving process without a reload; (3) the challenge answer and its lifetime, which the in-memory table ends with the attempt and a webroot file would need cleaning up; (4) the Cloudflare token, which the serving unit reads today and a separate unit would read instead. D5 already confines the token to the DNS-01 path, which makes (4) a move and not a redesign.

## Review questions this design expects

1. The gateway, a public endpoint, parses a file tenants influence. It is size-limited, count-limited, read with the same name check as the configuration, and can neither stop a start nor a reload (D4).
2. A base reassignment lets one issuer replace a certificate obtained under another authority (D3). Only an operator edit of `gateway.toml` or the operator's own command causes it, the incumbent is served throughout, and the bundle rule (newer, valid, that single name) still holds.
3. From H1 to H5 nobody renews an inventory row (D10). Two hours is the limit, and seven days is the margin behind it.
4. `apply` copies private keys. Source and destination are both mode 0600 files of the gateway's user on the same host; no key leaves the host or enters the controller.
5. The challenge table answers any token for any Host. So does the webroot today; tokens come from the CA and are not guessable.
6. The query socket gains a second operation (D7). It reads memory only, returns no key and no path, and is behind the same caller check and limits; what an allowed caller learns is which names have certificates, their expiry, and one word for the kind of the last failure. No message of the CA or of the loader crosses the socket.
7. New installs are refused for up to seven days (D10). That is the price of a rollback that needs no per-host bookkeeping; the refusal says why and until when. The freeze is off unless set, so the handoff asks the running controller for its mode and stops if the answer is not `frozen`.

## Answers to review round 1

Nothing in the review is disputed. Each code citation I relied on was read again in the working tree, which matches `899b72c6` and `87eec25f` on these paths. Requirement names are those of the deltas under `specs/`; task and test numbers are those of `tasks.md`.

**1. Incompatible requirements for HTTP-01.** Confirmed in `issuer.rs`: `one_pass` returns when the token cannot be read, and `attempt_name` looks up the zone before it opens the account. D5 now makes the token, the zone lookup, the TXT record and the cleanup steps of the DNS-01 path only, and takes the token out of the account's identity. The living requirement "No order for a zone the token cannot see" is MODIFIED to cover DNS-01 names only (`gateway-certs`). "Renewal does not depend on bindings" (`site-certs`) is limited to a request that is the name's effective declaration, with ACME on and an authority that permits it, and has a scenario for a due request that becomes manual and later eligible again. Tasks G5; tests TG9 (no Cloudflare request on an HTTP-01 attempt, none at all in a pass without a token) and TG10 (manual, then eligible again).

**2. No unique answer from the loader.** D2 adds the tie rule (longest suffix decides, whatever the order of the blocks) and makes rule-3 names reserved even without an issuer. D8 emits a row for every declared, reserved and requested name with `issuer: null`, `declared_by`, `apex` and `reason` for the reserved ones, and `config classify --json` gives D7 the same distinction for one host. Requirements "Every wanted name has one declared issuer" (tie rule, reserved), "Wanted names come from the base configuration" and "A domain names the issuer of its names" (both now say they apply under that order), "The configuration check reports issuers". Tasks G1, G7; tests TG11 (both declaration orders), TG12 (pin omissions, `none` with a request), TG13 (22 rows).

**3. A recorded method is not provenance.** D3 is rewritten: `authority` (who may replace; three words, so base HTTP-01 and requested HTTP-01 differ) and `provenance.json` (keyed by the leaf's fingerprint, decides nothing). It specifies the reading of an empty directory, a bundle without a record, an unreadable or unknown record and a failed transfer; when a new declaration takes effect for queued work and for work in flight; and `cert authority set` as the handover that keeps the incumbent, in place of removing the directory. Requirements "The store records who may replace each certificate", "Authority moves without losing the served certificate", "The store records what produced each stored certificate". Tasks G3, G4, G9; tests TG14 to TG19 (both directions behind a reload barrier, refusal, restart, later withdrawal, held and released, each recovery case).

**4. Limits and progress.** D6 is rewritten under DECISION 7: the first-issue limit is ten orders in any sixty minutes of one process's lifetime, said in the requirement; selection is made again after every attempt, with a cursor over first issues; wake times are stated, with a bound for newly due work; an account failure is kept apart from a failed order. The review's point that local order promises nothing about CA capacity is stated in D6. Requirements "The issuer takes work in a stated order", "The issuer wakes for work that becomes due", "First certificates for requested names are limited within one process lifetime", "An account failure is not a name's failure". Task G6; tests TG20 to TG26.

**5. A request that never reaches the issuer.** D4: the gateway reports the digest of the list it holds, and the controller's process reloads until that digest equals its file's, at start, after every write and on a timer, withdrawals included. A file it cannot read, parse or understand puts it in a fault state in which it writes nothing. Replacement is durable (file and directory synced) and does not use `BaseFile`, whose helper syncs neither (`base_file.ex`, `write_new/4`). Requirement "A certificate request reaches the running gateway". Task C1; tests TC5 to TC11, among them a controller stopped between rename and signal, a refused reload, a withdrawal, and an unchanged request at capacity.

**6. Adoption.** D9: `apply` publishes a complete directory with a rename that cannot replace, refuses any existing directory before writing (the same leaf under another or no authority is a conflict), syncs the ancestors and fails without durability, and compares key and full chain through the store's reader. `verify` runs as the gateway's user with the real requests input and checks an enabled issuer, a compatible authority and the effective selection. Requirement "Existing certificates are adopted by copy". Task G8; tests TG27 to TG33 (competing commits, sync errors, identical leaf with a wrong or missing authority, ACME off, a kill at every step).

**7. Renewal deadline and baseline.** D10 under DECISION 7: the old timer runs until H1; `plan` inventories every block from the raw file, marks the rows the old timer serves, and gives each a renewal owner, refusing `none`; H1 drains the old work; H2 takes the baseline again; the abort times are defined from the earliest refusal minus 48 hours of recovery and are monitored through the freeze setting; the origin is probed with the server name, apart from any edge; equality is required of the copy and a verified successor accepted for live serving. Requirements "Every certificate the old renewal served has a renewal owner", "Existing certificates are adopted by copy". Tasks G8, R0 to H5; rehearsal TR1 (a due leaf at H5) and TR5 (a paused handoff).

**8. Rollback restores bytes, not renewal.** D10 under DECISION 7: installs are frozen from H1 to R6 (`MJOLNIR_CERT_INSTALLS=frozen`, set at H1 and confirmed by the running controller before H2, a 503 with a reason; unset means `open`, by `steer.md` point 6), the window is 48 hours as planned and seven days at most, and procedure RB restores renewal for every name present at the freeze, for either program; the two partial states that would leave a row without a renewer are named as not allowed. Requirement "New certificate installs can be frozen". Task C4; tests TC16, TC17; rehearsal TR2 to TR4 (an intervening install refused, and both programs and the timer through a renewal at the next due date).

**9. Information lost in D7.** D7: the catalog's lookup host is carried apart from the names in the certificate; the API projection is defined, with today's filter, string dates and the CA's name; `cert_present` stays a boolean and unknown has its own field `cert_state`; a positive answer needs the TLS listener bound, and "no selection" is defined; step 2 is the observation before the write, and attempts are identified by instance and a counter, not by time. Confirmed in the clients: `DomainSetResponse.cert_present` is `bool`, `CertSummary` and `CertIssueResponse` hold strings, and `send_text` accepts any 2xx. Requirements "The controller reports a certificate when the gateway serves it", "Certificate list shows live site aliases to any lister" (MODIFIED, `site-certs`), and the `gateway-serving-query` delta. Tasks C2, C3, C6, G10; tests TC12 to TC15, TC18, TC19 and TG34 to TG37, through the router and the CLI, with 200, 202, 409, 500 and 503.

**10. Two loader policies.** D7 and D8: the issue path asks the tolerant loader once (`config classify --json`) for class and issuer policy together, and no longer calls the strict check. The one change of behaviour, a missing base file now ending in `503 certificate_requests_unsupported`, is written into the MODIFIED requirement "An unclassifiable gateway config fails closed on the site path". Tasks G7, C2; tests TC20 (a malformed drop-in is skipped and the request succeeds end to end) and TC21 (missing base, and unreadable base).

**Can follow 1 (entitlement).** D11 is rewritten: the blanket claim is gone, the persistence of failed requests and the global limit are stated as changes for the worse, and binding and caller are carried in every row with stated rules for seeding, reassignment and withdrawal. No bead needed; the rest is already `mjolnir-nq5x`.

**Can follow 2 (boundary tests).** Taken as test lines: TG6 to TG8 (byte boundary, version, mixed rows, digest unchanged), TG38 (challenge cleanup on cancellation), TG39 (webroot still answers during issuance), TG40 (`--requests`, bad `certificates` value), TG41 (alias deleted during renewal), TG36 (socket size and deadline), TC22 (the controller's own write limits), and the raw block inventory in TG27.

**Can follow 3 (the next two nodes).** D12 now says where account persistence lives and recommends that `mjolnir-08hs.3` take it into its commit point, and lists the four things a separate issuer process needs beyond the webroot. Both are notes for those nodes; nothing is added to this change and no bead is needed.

### After the sibling's amend

Revision 3 reconciles this contract with `add-gateway-serving-query` as amended (commit `3e226057`; its design D1, D2, D4, D7, D14, D15, D16 and its spec were read) and applies `steer.md` points 5 to 8. This is task P2 done on the contract; P2 stays in `tasks.md` for the same reading of the code as built.

1. **`bad_request` means "this gateway does not have the operation".** D7 and the `gateway-serving-query` delta now say so, keep it apart from a missing socket in the log and in `CertRequests`' status, and say that the inference fallback of the sibling's D11 is never involved in a certificate read. Test TC28.
2. **The instant of a certificate answer.** D7 states it, as the sibling's rule 3 asks: one snapshot of the catalog for `certificates` and `host.served`, the issuer's published state for the rest, no use of the prepared `applied` bytes, no status lock, and `started`, `finished` and `generation` untouched. The delta's requirement names all three counters. Test TG37, beside the sibling's own G6.
3. **Every read goes through `Serving.fetch`.** D7 no longer describes a client of its own. This change adds a second request line and a second list of checked fields to that function and uses its peer check, deadline, process and bounds as they are. D7 gains the list of checks for a certificate answer ("used whole or not at all"). Requirement "The controller reports a certificate when the gateway serves it"; task C2; tests TC28, TC29.
4. **No message text in an answer.** `last_error` (512 bytes of the CA's text), the account's error text and the refusal reason are replaced by `kind` words from closed lists, and `issuer_dn` is bounded and made printable. The API's `cert_issue_failed` carries the word as `reason`. Tests TG37, TG45, TC15.
5. **The unit.** D1 says this change adds no child process to the serving gateway and does not edit its unit: default `KillMode`, no `Delegate=`. Task G12 asserts it.
6. **`Registry.set_domain`.** D11 says how admission fits the sibling's D15: it reads the registry and never writes it, and a request row names an app and never a VM.
7. **Freeze default** (`steer.md`, point 6). Unset means `open`; a set value that is neither word is `frozen`; the running controller reports its mode through `CertRequests.status/0` and a line in the log; H1 checks it and stops if it is not `frozen`. Requirement "New certificate installs can be frozen"; task C4; tests TC16, TC30; rehearsal TR2.
8. **Confirmed without change** (`steer.md`, points 5, 7, 8): the first-issue limit within one process lifetime, the new controller activated at the handoff, and a failed name retried when its wait ends.

**One point where the sibling's text should change, not this one.** Its D11 says of the setting value `off`: "The socket is never asked, also not in step 2." Its spec requirement about that setting speaks only of how a publication is confirmed. This design reads the setting that way: it does not turn off certificate reads, because certificates have no other source and `off` is the sibling's fastest rollback, which should not also blank the certificate list and every `cert_present`. The sentence in the sibling's D11 should be scoped to confirming a publication. If the orchestrator decides the other way, this contract changes in one place: with `off`, every certificate read is "no answer".

Two smaller notes, neither a disagreement. The sibling's D4 and D7 say the controller "sends the fixed request line" and that its request "names no host"; that describes the `serving` request, and the `certificates` request with a host is a second fixed shape whose host never comes from a reply. And the sibling's one-second deadline bounds each read here, so the wait of step 5 is at most 120 reads.

