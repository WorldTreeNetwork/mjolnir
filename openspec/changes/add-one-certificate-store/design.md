# Design

Revision 4. Review round 2 (`reviews/2026-12-29-advise-2.md`) sent the contract back and recommended a split, and the orchestrator split it (`steer.md`, points 9 to 11). This change keeps the gateway's issuer placing HTTP-01 orders for requested names into the store, the records of authority and provenance, the requests file and its reconciliation, the `certificates` operation, and the controller side for names the operator puts on an allow-list. Everything about moving the existing certificates (the `cert adopt` command, the handoff, the install freeze, procedure RB, retiring the nightly timer and removing the `[[cert]]` editor) is now the provisional change `add-certificate-handover` (node `mjolnir-08hs.8`).

Amend after review round 3 (`reviews/2026-12-29-advise-3.md`, `steer.md` points 12 to 20). The review left three items, and this amend changes only what they need: the old path refuses a name that has a certificate request (D1, D9, D10); the scheduler works in turns and rounds, and every turn that fails has a retry time (D6); and a withdrawal is complete only on evidence a delayed reload cannot undo, which is also how a request is acknowledged (D3, D4, D10). It also takes the orchestrator's decisions on the open points (no Let's Encrypt staging leg; renewal against the stand-in CA is enough) and the sibling's client entry point `Serving.ask/2` (D7).

Amend after review round 4 (`reviews/2026-12-29-advise-4.md`, `steer.md` points 21 to 27). The review left four points, all at the edges of the proof phase, and the orchestrator bounded the phase instead of asking for more general mechanisms. This amend says what the proof phase is (D9). It refuses admission for a name that has files on the old path, a name that has a directory in the store and no request, and a name that would be the seventeenth row of the requests file, and gives the answer about one host one more member so that the second of these can be seen (D7). It makes the scheduler's promises for a list that does not change, puts a name added during a round behind the names already waiting in it, and bounds a round and the rechecks (D6). It says that the controller is the only writer of the requests file and that the one procedure by hand ends with a restart of the gateway (D4, D10), and it orders the rollback and the removal of a stored directory to match (D10). Nothing else is changed.

Amend after review round 5 (`reviews/2026-12-29-advise-5.md`, `steer.md` points 28 to 31). The review left two points, and both are settled by promising less. A first certificate no longer has a deadline or an order of its own: it has the round's promise, a next turn within two rounds for a list that does not change (D6). And the by-hand procedure is run while the gateway of this change is installed, before any step back to an older gateway, with the way forward when that order was not kept and one stated limit (D10). Three single sentences are corrected beside these, each named in the answers at the end.

Amend 7 (2026-12-30; `steer.md`, points 36 to 39). Code review round 3 found, from both halves, a withdrawal that released a name to the old path while the gateway still ordered it for the base configuration (`reviews/2026-12-30-code-gateway-3.md`, item 2; `reviews/2026-12-30-code-controller-3.md`, item 3). The amend adds one rule: the old path may take a name only when one answer of the gateway shows that nothing in the gateway orders it (D4). Three things stand around it: one value published at start decides whether the old path may run at all (D4); the base configuration is frozen during the proof phase (D10); and zero claims come before the saved gateway or the saved release is put in place (D10). This is the fourth text of the amend and the only one kept. The reviews of the first three (`reviews/2026-12-30-advise-7.md` to `-advise-9.md`) found the rule sound each time and found, each time, new sentences around it that promised what nothing enforces, so this text is narrower than the third: the route of a rollback with the controller stopped, the rules edit by edit for the base configuration, and the two fallbacks at a start are deleted and not qualified. No format changes.

Written for a reader who has not seen the campaign. Earlier decisions it builds on are in ADR `0024` and the archived design of `add-gateway-apex-certs`. The decisions keep their numbers from revision 3, with two exceptions: D9 is now the allow-list (adoption moved out) and D10 is the rollout and rollback of this change alone. The last section, "Answers to review rounds 1 to 5", says for every review item what changed and where, or that it moved. This change's ADR is `docs/decisions/0026`.

## Terms

- **The store** is `<state>/acme/names/<name>/` (production `/var/lib/mjolnir-gateway/acme/names/`). One directory per name, `*.` written as `_wildcard.`. Today it holds `bundle.pem` (key and chain in one file), `attempt.json` and `txt.json`.
- **A declared issuer** is how the configuration says a name's certificate comes to exist: `dns-01` (the gateway, through Cloudflare), `http-01` (the gateway, through port 80), or `manual` (the files of a `[[cert]]` block).
- **Authority** is the durable record, in the store, of who may replace a name's certificate. **Provenance** is the record of what produced the certificate that is stored now. They are two records and D3 keeps them apart.
- **The base configuration** is `gateway.toml`. Drop-ins in `gateway.d` are not part of it.
- **The requests file** is `cert-requests.json` beside the base configuration (production `/etc/mjolnir/cert-requests.json`). Only the controller writes it. Replacing or editing it by hand is outside this contract, with the one exception of the by-hand procedure of D10 (D4).
- **The pin** is `[acme].domains`.
- **The old path** is what issues and renews every HTTP-01 certificate today: `Mjolnir.API.Certs.issue/2` runs `mjolnir-gateway cert issue`, copies the files under `/etc/mjolnir/certs/<slug>/` and writes a `[[cert]]` block into `gateway.toml`; `mjolnir-cert-renew.timer` renews one block a night. This change edits it in one place: it refuses a claimed name, and every name while the published value is `unresolved` (D1; amend 8, fourth text).
- **The allow-list** is the controller setting `MJOLNIR_CERT_STORE_NAMES` (D9): the names for which `POST /api/certs/issue` uses the requests file instead of the old path. It is empty unless the operator sets it. **A proof name** is a name the operator has put on it; it stays a proof name, with a row in the rollout record, after it leaves the list (D10). **The proof phase** is the operator-run trial this change is built for: at most 16 names in total for the life of this change, each of them a name that has never had a certificate on the old path (D9).
- **A pass** of the issuer starts at startup, on a reload, or at a wake time, and runs until no name is runnable (D6). One pass runs at a time, as today. **A turn** is the issuer's whole work on one name within a pass (D6).
- **A claimed name** is a name that has a row in the requests file or whose withdrawal is not complete (D1, D4). (Amend 8, fourth text.) What counts is the published value: D4, "A requests file that goes away", Terms, adds the fault-only names and the claims kept after the file is gone.

## What exists today, and what this change leaves alone

`POST /api/certs/issue` and the nightly timer both end in `Mjolnir.API.Certs.issue/2`, the old path above. Each `issued/<slug>` directory holds its own ACME account. The renewal pass (`renew_due/1`) lists every `[[cert]]` block, leaves out wildcard hosts, and reissues one certificate a night, always the soonest due. Production has 27 `[[cert]]` blocks. The gateway itself issues six worldtree names over DNS-01 into the store, because the pin lists exactly those six.

After this change all of that is still true, for the same 27 blocks and the same six names. `lib/mjolnir/gateway/certs.ex`, `Mjolnir.Gateway.BaseFile`, the two timer units, `scripts/deploy.sh` and `mjolnir-gateway cert issue` are not edited. `Mjolnir.API.Certs` gets one edit, the refusal of D1. It refuses a claimed name while the published value is resolved and every name while it is `unresolved`, and while the value is `dormant` it reads nothing and refuses nothing (D1; amend 8, third text: this said "only on a claimed name" and "while no requests file exists"). Three open bugs of the old path therefore stay open for the names on it until `add-certificate-handover`: one failing name stops every other renewal (`mjolnir-l2g1`), two hostnames can share a directory (`mjolnir-v8g6`), and an app owner can obtain a certificate for an operator name (`mjolnir-nq5x`).

## D1. Two paths side by side, and a name is on exactly one

The issuer thread of the running gateway is the only program that writes a bundle, an attempt record or a provenance record in the store, and the only program that creates an ACME order for a name whose certificate is kept there. HTTP-01 becomes a second challenge method of the issuance that already exists. An HTTP-01 name uses the same attempt record written before the order, the same wait after an incomplete attempt, the same five-minute limit per attempt, the same rule that a bundle is replaced only by a newer valid certificate for that single name, and the same hand-over to the publisher. One ACME account, `acme/account.json`, serves both methods.

The old path keeps running beside it. The two cannot both act on one name, within three limits that amend 7 states (a base configuration that orders the name, D10; a published value that is not resolved, D4; the saved release and the saved gateway, D10), and that follows from rules that are each enforced in one place:

- A name with a `[[cert]]` block is `manual` to the gateway (D2, rule 2), unless the pin lists it, which comes first (rule 1). The gateway orders nothing for a `manual` name, whatever the requests file says. So the issuer never orders a name the old path installed, the pinned ones apart, which it orders by DNS-01 as it did before this change.
- The old renewal lists `[[cert]]` blocks and nothing else. A requested name has no block, so the timer never sees it.
- `mjolnir-gateway cert issue` refuses to write inside the store, as today.
- The allow-list decides the path of an API call (D9), and for a name on it that already has a block the call is refused (D7), so the API cannot put one name on both paths either.
- **The old path refuses a claimed name.** This is the one edit this change makes to the old path, and it is described next.

### The one edit to the old path

Review round 3 showed that the first four rules leave a gap. A proof name keeps its request when it leaves the allow-list. A `POST /api/certs/issue` for it then took the old path, whose one-shot orders a certificate *before* it installs the block, and until a reload has handed that block to the issuer the gateway may renew the same name. Two programs order for one name, and rule 2 does not help, because it begins to hold only when the block is in force.

So the rule is about the request, not about the block: **while a name is claimed, the old path starts no order for it.** `CertRequests` publishes the set of claimed names: every name in the requests file's `names` and every name in its `withdrawing` list (D4; amend 8, fourth text: and what D4, "A requests file that goes away", Terms, adds). The old path consults that set in two places and nowhere else.

- `Mjolnir.API.Certs.issue/2`, before it starts the one-shot: a claimed name is refused with `409 name_has_certificate_request`, and the body says whether the name is requested or being withdrawn and names `CertRequests.withdraw/1`. Nothing was started and nothing was written.
- `renew_due/1`, where it builds its list of due hosts and already leaves out wildcards: a `[[cert]]` host that is claimed is left out, and one error line names it. This second place is needed because the renewal issues only the soonest due host. A refusal at issue time alone would stop every renewal behind that host, every night, which is `mjolnir-l2g1`.

Both read one published value and call no process, so a busy or restarting process delays no old-path call. Whether the call is permitted is what the value says. The value is `dormant`, `unresolved`, or the set of claimed names (D4, "The value published at start"). While it is `dormant` the set is empty and no file is read: on a host that never named a proof name, both places are one lookup, and the old path does what it did before this change. (Amend 8, fourth text.) Wherever this design or a delta describes the ordinary 409 of a claim, a successful old-path call, the loader or admission, the published value is resolved, or `dormant` where it says so: the gate of D4 comes first, after the lookup and the authorization of the call, and that no proof name was ever named does not by itself make the value `dormant` while a check has failed.

What follows from the rule:

- *Taking a name off the allow-list does not move it to the old path.* The API call for it now reaches `issue/2`, which refuses it until the request is withdrawn and the withdrawal is complete (D4). The gateway keeps serving and renewing it meanwhile.
- *A name is released only by a complete withdrawal.* Completion includes that no turn of the gateway's issuer is still running for the name and, since amend 7, that the base configuration has no automatic owner for it (D4), so the old path's first order cannot overlap the gateway's last. (Amend 8, 2026-12-30; `steer.md`, point 50.) Nor does a look at the requests path release a name within one life of a controller, when the file was damaged or is gone while its names are still published (D4, "A requests file that goes away"). The ways in which a claim still ends without a complete withdrawal are listed there, in one place.
- *A name with a request and a block has no renewer until an operator decides.* The gateway treats it as `manual` (D2, rule 2; a name the pin also lists is not `manual` and is ordered by DNS-01) and the old renewal leaves it out. This state cannot be reached through the API of this controller: a request for a name with a block is refused (D7) and a block for a claimed name is refused here. It arises from an edit of `gateway.toml` by hand, or from the rollback to the saved controller release without withdrawals (D10). `CertRequests.status/0` lists such names as `outranked`, from the gateway's own report of each requested name's declaration, and the old renewal logs an error for one each night. The operator withdraws the request, after which the timer renews the block, or removes the block, after which the gateway renews the stored certificate.
- *When the claimed set cannot be known.* At a start, a requests path that cannot be examined, or a file that is not a valid list, leaves the published value `unresolved`, and the old path refuses every name (amend 7; D4). (Amend 8, third text.) When each of the two ends is stated in D4, "A requests file that goes away", which governs; a file that is no valid list is not repaired or moved under a running controller. Under a running process that had resolved its value, a file that turns unreadable is the fault state (D4): the process publishes the last set it published, joined with the allow-list, and logs and reports the fault until it ends. The names so added are fault-only (same subsection).
- *What the rule does not cover.* The saved controller release does not have it. D10 says what the rollback to that release does about it.
- *A name that never had a request (amend 7). Not covered, on purpose.* If an operator gives an automatic owner in the base configuration to a name the old path can order, the old path does not refuse that name, and nothing in this change bounds the orders that follow: each authorized call orders before it installs anything, and a pin outranks a block. Closing it would make the old path ask the loader or the gateway about every name at every call, which D1 rejects below and claim (a) forbids. The exclusion of this change starts from a claim, and such a name has none. (Amend 8, third text.) The one exception is a fault-only name (D4, "A requests file that goes away"): it never had a request, and it is claimed and refused while its fault lasts. The frozen base configuration of D10 keeps the case from arising during A0 to A5. `add-certificate-handover` retires the old path and ends it.

Claim (a) of the review, "unchanged for every name not on the new path", is kept in this form: while the published value is a resolved set, `issue/2` and `renew_due/1` run the code of before this change for a name that is not claimed, and the tests pin that with recorded bodies (TC32, TC33, TC45). While the value is `unresolved` they refuse every name (D4). The orchestrator's form of the claim is for a host with an empty allow-list and a requests path that is confirmed absent (amend 7). There the value is `dormant`, nothing is refused, no call probes a file or a process, and it stays so when the requests process never runs. A requests path that exists and cannot be examined is not absent, and refuses. (Amend 8, third text.) `dormant` is what D4, "A requests file that goes away" and "The value published at start" define, and wherever this design promises the behaviour of before this change for "an empty allow-list and no requests file", that is the condition. "Not claimed" means not claimed in the resolved value, and a fault-only name is claimed in it.

One operator command touches the store besides the issuer: `mjolnir-gateway cert authority set` (D3), run by hand as the gateway's user. It replaces the one-word authority record of a name and nothing else, and it cannot replace a bundle.

The serving gateway still starts no child process and its unit file is not edited by this change: no command is added, `KillMode` stays at its default and there is no `Delegate=`. The peer check of `add-gateway-serving-query` trusts every process in the unit's control group under exactly that invariant (its `steer.md`, point 11).

*Rejected: the controller keeps running `cert issue` for proof names, and a new `cert install` subcommand writes the result into the store.* Two processes would write bundles and need a lock between a one-shot and the daemon; renewal would stay in the controller, where `mjolnir-l2g1` lives; each name would keep its own ACME account.

*Rejected: keeping the old path unedited and accepting two orderers for a name that left the allow-list.* The orchestrator decided otherwise (`steer.md`, point 18): one issuer per name, also across the switch back. The accepted exception is the rollback to a release that cannot know the requests file (D10).

*Rejected: the refusal only in `issue/2`.* See above: it turns one claimed block into the head of the nightly queue.

*Rejected: asking the gateway, at issue time, whether the block or the request is in force.* The old path would then depend on the socket for every name that has a request, and "no answer" would need a third rule. The requests file is the controller's own.

*Rejected: switching every name to the new path in this change.* That was revision 3. Review round 2 showed that the migration of the 27 blocks has five open problems of its own (its items 5 to 9), none of which is needed to learn whether the issuer, the records and the reconciliation work. They are now `add-certificate-handover`.

## D2. Every wanted name has one declared issuer

The gateway's loader decides the issuer of each name, and nothing else does. For a name N, the first rule that applies wins:

1. The pin is set and lists N: `dns-01`.
2. The base configuration has a `[[cert]]` whose host is N: `manual`.
3. The base configuration yields N for an apex under ADR 0024 D1 (the suffix, `*.suffix` when `wildcard` is on, the hostname of a base `[[route]]` or `[[alias]]` under it): the value of that apex's new key `certificates` decides.
   - `"dns-01"` is the default and is today's behaviour. When the pin is set it replaces the whole DNS-01 list, as it does today, so a name of this kind that the pin does not list has no issuer.
   - `"http-01"` makes the exact names HTTP-01 names. The wildcard is never ordered, because HTTP-01 cannot prove it.
   - `"none"` gives those names no issuer.
4. N is listed in the requests file: `http-01`, on behalf of that request.
5. Otherwise N is undeclared and has no issuer. A certificate already stored for it is left in the store, is served for as long as the ordinary selection picks it, and is not renewed.

**Rule 3 names are reserved even when they end up without an issuer.** A name the base configuration yields is the operator's, whatever its apex says. A name left without an issuer by rule 3 (not in the pin, `"none"`, or the wildcard of an `"http-01"` apex) is *reserved*: rule 4 does not reach it, and a request for it orders nothing. Reserved and undeclared are different answers, and the gateway reports them differently (D8).

**One tie rule when two apexes yield the same name.** A subdomain may have several labels, and an apex may sit under another apex, so the same name can be the suffix of one `[[domain]]` and a route or alias of a parent. The apex with the longest suffix decides, in whichever order the blocks appear. Two blocks with the same suffix keep today's rule: the first one counts and the second is logged. The wildcard `*.S` is yielded by apex `S` only. `config check` prints a warning naming both apexes when they would have given the name different values.

The DNS-01 list is every name whose declared issuer is `dns-01`. The HTTP-01 list is every name whose declared issuer is `http-01`. A name is on at most one list. `manual` names are on neither.

Three consequences follow, and each is a decision.

**A `[[cert]]` host is no longer a DNS-01 name (unless the pin lists it).** ADR 0024 D1 said a `[[cert]]` does not remove a name. In this change the rule is also what keeps the two paths of D1 apart. With the pin set nothing changes, and production keeps the pin throughout this change.

**The pin keeps its exact meaning.** With the pin set, the DNS-01 list is the pin and nothing else, whatever `certificates` and `[[cert]]` say. Deploying the new gateway with an unchanged configuration therefore orders exactly the six names the previous one ordered.

**The requests file is last.** A name the base configuration declares or reserves cannot be taken by a request. This is what stops a tenant from obtaining a second certificate for `sites.worldtree.network`.

*Rejected: refusing a configuration in which two apexes give one name different values.* A refusal at startup would stop the gateway for a conflict that has an obvious winner, and the previous binary would accept the same file.

*Rejected: ownership decided by whichever issuer stores a certificate first.* The owner would depend on timing.

*Rejected: a boolean `dns01 = false` on `[[domain]]`, with every HTTP-01 name of the operator kept in the requests file.* The operator's names would then live in a file the controller writes from tenant requests.

*Rejected: importing manual certificates into the store.* The orchestrator confirmed this reading (`steer.md`, point 1): the word `manual` is reserved in the authority vocabulary and nothing writes it.

### Old and new binaries read the same file

The production binary (`899b72c6`) ignores unknown keys on `[[domain]]` and `[[cert]]` and unknown top-level tables, and refuses unknown keys inside `[acme]` (checked in its source). The new key is therefore on `[[domain]]`, and nothing is added to `[acme]`. A previous binary started on a file that has the key ignores it, so the pin stays in place for as long as such a binary is a rollback target.

### What the rule yields on production

During this change production's base configuration is not edited, except possibly for a proof (D10). With the pin in place: the six pinned names are `dns-01`; each of the 27 `[[cert]]` hosts is `manual`; every other name the base configuration yields is reserved without an issuer; a proof name that the base configuration does not yield is `http-01` by request.

Without the pin, production yields 22 names. Which of them become `http-01` or `none`, and the resulting DNS-01 list of eleven names that the orchestrator accepted (`steer.md`, point 2), depend on the `certificates` keys the operator sets when the blocks are moved. That edit and its table are in the design of `add-certificate-handover`; dropping the pin stays `mjolnir-xies`. The loader rule itself is tested here against a configuration shaped like production (TG13).

## D3. Authority and provenance are two records

One word per directory cannot be both "who may replace this certificate" and "who produced the certificate being served": the word has to change before the new certificate exists, so after a refusal or a crash the two disagree. This design keeps two records and uses only the first for decisions.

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

The issuer acts on a name only when it is the name's declared issuer (D2), and compares the record with the declaration. *The word of a declaration* is `dns-01` or `http-01` for a base declaration and `request` for a request.

| Record | The name is declared by | What happens |
|---|---|---|
| unclaimed | anything | claim: write the declaration's word durably, then the attempt record, then the order |
| the declaration's word | anything | order |
| another word | the base configuration (rule 1 or 3) | transfer: the operator moved the name. Rewrite the word durably, then order |
| `dns-01` or `http-01` | the requests file only (rule 4) | **held**: no order. Logged once and reported |
| blocked | anything | no order. Logged once and reported |

The comparison is of the whole word. A record `request` and a base declaration `http-01` are different authorities although both use the same challenge, and the row "another word" applies.

**The incumbent is left alone through every row.** No row removes, renames or rewrites `bundle.pem`. A transfer changes one small file; the stored certificate stays in the catalog until a newer valid certificate for that single name replaces it under the existing rule.

### The ordering point: one lock, two short sections

Review round 2 showed that reading the newest configuration and the authority file "before storing" does not order anything: a reload, or a `cert authority set` run by hand, can land between that read and the rename of the bundle, and a claim that started earlier can finish after a set. The design therefore has one ordering point.

**The store lock** is an exclusive advisory lock on the file `<state>/acme/store.lock`. The issuer holds it during the two sections below. `cert authority set` holds it from reading the old word to the sync after writing the new one. Inside the gateway process, the step that hands a newly loaded configuration to the issuer (the last step of a reload) is excluded by the same sections: it happens before a section begins or after it has ended, never inside one. Nothing waits on the network while holding the lock: every step inside a section is a local read, write, rename or sync. The proxy path, the TLS listener and the query socket never take it. The previous gateway binary enumerates `acme/names` only and never sees the file.

**A reload takes effect, for certificates, at the instant its configuration is handed to the issuer.** The route table and the catalog are swapped a moment earlier, as today; the certificate declarations and the requests list in force change at the hand-over, and that is also the instant the gateway starts reporting the new requests list (D4).

**One load at a time, from its first read to its hand-over.** The gateway's publisher runs one reload to its end before it starts the next, and a signal that arrives meanwhile starts the next one afterwards. That is the code of today (`main.rs`, `run_publisher` awaits `reload_from_disk`, whose last step is the hand-over), and this design depends on it and states it as a requirement. Two consequences: the reads of the requests file and the hand-overs happen in the same order, so a hand-over is never followed by the hand-over of an earlier read; and a load that is refused, or whose publication fails, hands nothing over. D4 builds its evidence on the first.

An attempt for a name N has three parts.

1. *Preparation*, outside the lock, with network waits. For a DNS-01 name: reading the token and looking up the zone. For every name: opening the account if it is not open. A failure here is a failure of the zone lookup or of the account. It writes no attempt record, and D6 gives every such failure a state and a retry time.
2. *The start section*, under the lock. The issuer takes the newest configuration it was handed, decides N's declaration again, reads the authority record, and applies the table above. If the result is held, blocked, or "no longer declared to this issuer", the attempt ends here: no record is written and no order exists. Otherwise it writes the authority if this is a claim or a transfer (file synced, renamed, directory synced), takes a place of the first-issue allowance if N needs one (D6), writes the attempt record, and remembers the word it acts under. **The order starts when this section ends.** Everything before it can still be turned away by a reload or a set at no cost.
3. *The order*, outside the lock: the CA's order, the challenge, the wait for the certificate, within the attempt's five minutes.
4. *The commit section*, under the lock. The issuer takes the newest configuration it was handed and reads the authority record again. It stores the certificate only when N is still declared with the word this attempt acts under and the record still holds that word. Then, still inside the section, it writes the provenance entry, replaces the bundle by rename, and syncs the directory. Otherwise it drops the certificate, records the attempt as `superseded`, and the incumbent stays.

So every reload and every set is either before a section, and is then seen by it, or after it, and then finds its result on disk. A certificate stored just before a reload takes effect was stored under the declaration in force at that instant, and it is a newer valid certificate for that name; the new declaration deals with it like any incumbent. An authority word written by a claim is written under the lock after reading the record under the same lock, so a claim cannot overwrite a set it did not see.

If the issuer cannot take the lock (a `cert authority set` process that was stopped while holding it), the start section gives up after five seconds: no order, the name is retried after ten minutes (D6, local retry). The commit section keeps trying until the attempt's deadline and then drops the certificate. One order is wasted in that case and nothing is stored outside a section.

**A transfer happens only in a start section, so only when the name is due.** Until then the record keeps its old word. The gateway reports such a name as `transfer_pending`, with the record's word and the declaration's word side by side (D7), and `cert authority show` prints both and what the issuer will do. An operator who tries a declaration and takes it back before the name is due therefore leaves no mark in the store.

**A request that becomes a base name, and back.** Suppose a requested name with record `request` is declared by the base configuration with `http-01`, and that declaration is later removed while the request is still in the file.

- If the name did not become due in between, the record still says `request`. After the removal the request is the declaration in force again and the name is renewed when due. Nothing was transferred and nothing is held.
- If the name became due in between, the start section transferred it: the record says `http-01`. After the removal the name is declared by the request only, and the table gives **held**. The request does not get the name back by itself. The operator releases it with `cert authority set <name> request`. This is deliberate: an authority the operator's configuration took is given back only by the operator.

**A failed transfer.** If the word cannot be written, no order is created, the name's state is `local_retry` with the kind `store`, and it is tried again after ten minutes. The file is replaced by rename, so it holds either the old word or the new one. If the word was written and the order then fails or the process dies, the record names the new issuer and the bundle is still the old leaf; the next attempt continues from there.

**Handing a name over without losing its certificate.**

```
mjolnir-gateway cert authority show <name>
mjolnir-gateway cert authority set <name> dns-01|http-01|request
```

`show` reads the disk and the configuration on disk and prints the record, the declaration, and what the issuer will do: order as owner, claim, transfer when due, held, or blocked. `set` runs as the gateway's user, takes the store lock, replaces only the `authority` file (durably), prints the word before and after, and refuses a name that has no directory. The bundle is not touched.

`set` does not wake the issuer. The issuer reads the record in its next start or commit section, and the gateway's answers show the new word after that. `set` says so when it finishes and names the way to act at once: `systemctl reload mjolnir-gateway` starts a pass. An order that is open when `set` changes the word is dropped at its commit section.

**Withdrawn names.** A name that leaves every rule is not ordered again. A withdrawal that arrives while the name is queued is seen by the start section, so no order starts. Its bundle and its authority stay. A turn that is already past its start section when the withdrawal is handed over runs on to its commit section, where the certificate is dropped. Until that turn ends the gateway keeps reporting the name as running (D7), and the withdrawal is not complete before then (D4).

### Provenance: what produced the stored certificate

Each name directory may hold `provenance.json`:

```json
{"v": 1, "leaves": [{"sha256": "<64 lowercase hex of the leaf>", "by": "request", "stored_unix": 1798675200}]}
```

`by` is `dns-01`, `http-01` or `request` for a certificate the issuer obtained under that authority. The word `adopted` is reserved for `add-certificate-handover`; nothing in this change writes it, and the reader already knows it. The entry is keyed by the fingerprint of the leaf. The issuer adds the entry for a new certificate inside the commit section, before it replaces the bundle, and keeps at most two entries: the one that matches the bundle in place, and the new one. A crash between the two writes leaves an entry for a certificate that never arrived, which matches nothing and is harmless.

The gateway reports provenance for a stored certificate only when an entry's fingerprint equals the fingerprint of that certificate. Otherwise it reports `unknown`, which is also the answer for every bundle stored before this change.

**Provenance decides nothing.** No order, transfer or hold reads it.

Both records and the lock file are unknown to the previous gateway binary, which enumerates bundles only and ignores other files in a name directory.

*Rejected: one record, as in revision 1.* See the opening of this section.

*Rejected: two reads without a lock, as in revision 3.* See "The ordering point".

*Rejected: an eager transfer at the first pass after a reload.* The record would change for names that are months from renewal, and every brief experiment with a declaration would leave a hold behind.

*Rejected: `set` signals the running gateway.* The command would have to find the process and would behave differently when the gateway is stopped. A reload is one more line for the operator and is the mechanism that already wakes the issuer.

*Rejected: the records inside `attempt.json`.* That file is removed after a successful issue.

*Rejected: provenance as a comment line inside `bundle.pem`.* It changes the bytes the previous binary's reader parses, and the rollback depends on that reader.

## D4. The controller asks through one file

`cert-requests.json` sits beside the base configuration and is found from its path, so no configuration key names it and no old binary can trip over one.

```json
{"version": 1,
 "write": "<32 lowercase hex, new at every write>",
 "names": [{"name": "shop.example.com", "binding": "app", "binding_ref": "shop",
            "requested_by": "<user id>", "requested_unix": 1798675200}],
 "withdrawing": ["old.example.com"]}
```

`binding` is `app` or `site`. `binding_ref` is the app name or the site name the lookup resolved, and `requested_by` is the caller's user id. `write` and `withdrawing` are explained below. The gateway reads `version` and each `name` under `names` and ignores everything else, `write` and `withdrawing` included. The other fields belong to the controller; they carry the caller and the binding through admission so that the entitlement check of `mjolnir-nq5x` has what it needs (D11). The file is mode 0640, owner root, group of the gateway's user, because it holds user ids. New names are appended, so the order of the file is the order of admission.

**What the gateway does with it.** It reads the file at startup, on reload, and through `config check` and `config classify`, with the bounded regular-file reader the configuration uses. It accepts a file of at most 1 MiB (1,048,576 bytes; one byte more is refused) and at most 1,000 names, in file order; names after the thousandth are ignored and counted. A name must be a canonical lowercase ASCII hostname of at most 253 bytes with no wildcard, no trailing dot and no empty label; anything else is skipped, counted, and logged once, and the valid rows around it count. A `version` other than 1 makes the whole file unreadable. A file that cannot be read or parsed never stops a start or a reload: at startup the list is empty, on reload the previous list stays in force, and routes and certificates are published as usual. The file is not part of the configuration digest, so a request never disturbs the confirmation of a route publication.

**A missing file is a value, not an error.** When the read finds no file, the list in force becomes the empty list, at startup and on reload alike, also after an earlier file was accepted. The gateway reports that state by its own word, so it cannot be confused with "never read" or with a refusal.

**The gateway says which list is in force.** The answer of D7 carries two things.

- `in_force`: where the list the issuer holds came from. `file`, with the SHA-256 of the accepted bytes and the counts of names taken, skipped and over the limit; or `missing` (the last accepted reading found no file; the list is empty); or `none` (nothing was accepted in this process, because the read at startup was refused; the list is empty). It changes at the instant a reload takes effect for certificates (D3), not when the file is read.
- `last_read`: the outcome of the most recent read. `accepted`, `missing`, or `refused` with a kind. The digest of the refused bytes is given for the kinds `parse` and `version`, where the bytes were read, and is null for `io`, `not_regular` and `too_large`, where the bounded reader returns no bytes at all.

### The controller's side

**One controller process owns the file.** `Mjolnir.Gateway.CertRequests` replaces it whole. Nothing else in the controller writes it, so there is no read-modify-write between processes and no lock on any gateway file. The process holds the bytes it last wrote or read.

**Nobody else writes it.** The controller is the only writer of the file, and replacing or editing the file by hand is outside this contract (`steer.md`, point 26). What the process does when it finds such an edit is defined below, so that it neither fails nor works against the operator. Nothing more is promised about it: a name that an edit took out has had no withdrawal, and neither the exclusion of D1 nor the completion rule below holds for it. Review round 4 gave two sequences of hand edits under a running controller that end with a name released while the gateway still orders it. This contract does not make them safe. It rules them out. The one exception is the by-hand procedure of D10, for a controller that cannot run: it is carried out with the controller stopped and it ends with a restart of the gateway, and D10 says why the restart is what makes it sound.

- *Dormant until used.* While the published value is `dormant` ("The value published at start"; amend 8, second text: this said "while the allow-list is empty and no requests file exists", which is one of its conditions), the process does nothing: it reads no socket, writes no file and reloads nothing. This is the state of every host that never names a proof name, and of production until the operator does.
- *Durable replacement.* It writes a unique temporary file in the same directory, syncs it, renames it over the file, and syncs the directory. It does not use `BaseFile`, whose helper syncs neither. A failure before the rename leaves the file as it was: the caller gets `503 certificate_requests_unwritable` and nothing changed.
- *An uncertain commit.* A failure of the directory sync after the rename is a different case: the new bytes are in place and a host crash could still lose them. The caller gets `503 certificate_requests_uncertain`, which says exactly that; the process takes what is on disk as its list, reports `durability: owed`, and goes on to reconcile, because the gateway will read those bytes. Durability is re-established without a change of bytes, where the same bytes remain readable and no rewrite is due (amend 8, fourth text; D4, "A requests file that goes away", row 8, gives the write after a fault or a disappearance, and equal bytes cancel neither an owed sync nor a rewrite that is due): on the same request sent again, and at every observation below, the process syncs the file and the directory again, and only when that succeeds is the request answered as admitted and `durability` reported as `ok`.
- *Every write has bytes of its own.* `write` is 128 random bits, drawn anew for every write of the file. No two writes of the controller therefore have the same bytes, also when the rows are the same as in an earlier write, as they are after a name was added and withdrawn again. The digest of the file names one write.
- *It never overwrites what it could not read.* At start it reads the file. A file that cannot be read, is not JSON, has a `version` other than 1, has a row it cannot fully understand (no `name`, a wrong type), or has one name in both `names` and `withdrawing` puts the process in a fault state: it writes nothing, `request` and `withdraw` return an error, and it logs the reason. At the API that error is `503 certificate_requests_unreadable` where the published value is resolved, which is the fault state of a process that had resolved; while the value is `unresolved`, an authorized post is answered `503 certificate_requests_unresolved` before it (amend 8, second text; `steer.md`, point 42). The operator repairs the file by the by-hand procedure of D10, with the controller stopped, and neither moves nor edits it under a running controller (amend 8, 2026-12-30; `steer.md`, point 50: this sentence said "repairs or moves", and the move released every name). (Amend 7.) At a start the same findings also leave the published value `unresolved`, and the old path refuses every name ("The value published at start"); the fallback of D1 to the last published set is for a file that turns unreadable under a process that had resolved its value. Fields it does not know in a row it understands are kept when the file is rewritten.

**Agreement.** The process and the gateway agree when the gateway's answer has `in_force` equal to `file` with the digest of the bytes the process holds, and `last_read` equal to `accepted`.

**What an agreement proves.** Review round 2 showed that an equal digest can be stale, and review round 3 showed that observing again later does not repair that for a decision taken in between: the controller withdrew a name, the file had the rows of an earlier file again, the gateway still reported that earlier file, and the operator read "yes" while a reload that had read the list *with* the name was still on its way. Two facts close this, and both acknowledgement and withdrawal use them.

1. Every write has bytes of its own (above). So the gateway can report the digest of the bytes the process holds only if one of its loads read exactly those bytes.
2. The gateway runs one load at a time, from its read to its hand-over (D3). So when `in_force` carries that digest, the latest hand-over belongs to a load that read those bytes, every load that read earlier bytes was handed over before it or handed nothing over, and every later load reads the file as it is then.

An agreement is therefore a statement about the newest hand-over, and no reload that started earlier can undo it. What can still change the list in force afterwards is something new: another write of the controller, an edit of the file by hand, or a gateway that restarts and cannot read the file.

**It observes for as long as it is active, not only until the first agreement.** A gateway that restarts later with a read failure holds an empty list, and a file can be edited by hand. So:

- The process asks the gateway at start, after every write, five seconds after an agreement is first seen, and then every 60 seconds, for as long as it is not dormant. An agreement never ends the observation.
- At each observation it also reads its own file again. Equal bytes need nothing. A missing file is written again from the rows it holds, durably and with a new `write` like any other write, with an error in the log, because this process is the owner. A readable, valid file with other bytes was edited by hand: the process takes its rows as its list, logs a warning, and writes the file once more with a new `write`, so that the bytes it holds are again bytes no earlier load can have read. That keeps the process running; it does not make the edit a supported one (above). Anything else is the fault state. (Amend 8.) These two rules are for a process that holds a file and whose published value is neither `unreadable` nor `lost`; the other looks are in "A requests file that goes away", whose row 8 also gives the write after a fault and what is written when the held rows contain a pending release (third text).
- When an answer shows no agreement, it reloads the gateway (`systemctl reload mjolnir-gateway`) and observes again. It reloads at most once in ten seconds. A change that arrives inside those ten seconds is not dropped: one reload is owed and is sent when the ten seconds end, and agreement is judged against the newest bytes only. After ten reloads without agreement it reloads once in five minutes; a new write resets that.
- A withdrawal is a change of bytes like any other and is reconciled the same way; when it is *complete* is the next heading. A request for a name already in the file changes no byte and still starts an observation.
- When the gateway gives no usable answer (no socket, a gateway that does not have the operation, a peer that is not the gateway service, a reply that fails its checks), nothing can be observed. The process reloads once per change and once at start, keeps asking every 60 seconds, and reloads when an answer returns and shows no agreement. It reports the list as `unknown`, with which of the four reasons.
- While the base configuration itself is broken the gateway refuses every reload. The controller keeps trying at the slower rate and reports the list as not acknowledged.

Staleness is therefore bounded where it can be observed: a list in force that differs from the controller's file is noticed within 60 seconds and repaired by the next reload the gateway accepts.

### Withdrawal, and when it is complete

Review round 3 separated three things that revision 4 treated as one: the row is durably gone; the gateway and the controller agree; and it is safe to let another writer take the name or to delete its stored files. Only the third is a complete withdrawal, and it needs its own evidence.

A name is in one of three states, and the state is in the file, so a restart of the controller finds it:

- *requested*: the name has a row in `names`;
- *withdrawing*: the name is in `withdrawing` and not in `names`;
- *absent*: neither.

`CertRequests.withdraw/1` makes one durable write that moves the name from `names` to `withdrawing`. From that write on the name is no longer requested as far as the gateway will read, and it is still claimed (D1): the old path refuses it, and `request/2` refuses it with `409 certificate_withdrawal_in_progress`, so no API call can put the row back while the withdrawal runs.

**The final write may be made when one answer of the gateway, read after the withdrawal's write, shows all four, and the withdrawal is complete when that final write is durable** (amend 7: the fourth condition, and the answer as permission with the sync as completion)**:**

1. agreement on the bytes the process holds (above). Those bytes do not have the name in `names`, so the newest hand-over was of a list without the name and no earlier load can bring it back;
2. no running entry in `wanted` for the name, whatever declares it, and no entry that a request declares. The gateway keeps the entry of a name whose turn is running until that turn ends, also when the name has left the list (D7), so this says that no order begun under the old list is still open;
3. `durability` is `ok`, so a crash of the host cannot bring the earlier file back;
4. no entry in `wanted` for the name that the pin or a domain declares with an issuer, `dns-01` or `http-01`: no automatic owner in the base configuration.

One other answer is also evidence: the checked peer, a process of the gateway's unit, answers `bad_request`, which means this gateway was built before this change (D7). Such a gateway reads no requests file and orders no requested name. With `durability` `ok` the final write may be made, and a newer gateway that starts later reads the file as it is then. This is evidence about the request and about nothing else: it cannot show the fourth condition, and the controller acts on it by itself at its next observation. D10 therefore requires zero claims before the saved gateway is installed.

On that answer the process writes once more, taking the name out of `withdrawing`. When that write is durable the withdrawal is complete: the name is absent and unclaimed, and one line is logged naming it. `withdraw/1` waits up to 30 seconds and returns `complete`, `base_held` or `pending`; a pending withdrawal is finished by the observations that follow, without end and across restarts of the controller (not under a sticky reason, where nothing is finished and the answer is an error; amend 8, fourth text, D4, "A requests file that goes away"), and `status/0` lists each name being withdrawn with what is still missing: no answer, no agreement, a turn still running, or durability owed. (texts, 2026-12-30; bead mjolnir-08hs.23; `steer.md`, point 48) `pending` is answered only for a withdrawal known to be durable. Otherwise the call returns `{:error, reason}`: `:unknown` when it is not known whether the withdrawal is durable, because the process was lost or did not answer within the wait; it may still be made, it permits no deletion and no use of the old path, and the operator reads `status/0` or repeats the call. The others: `:uncertain`, written and its directory not synced; `:unconfirmed`, it was in the file before and the file could not be written again; `:unwritable`, nothing was written and the request stands; `:not_requested`, the name has no request; `:unresolved`, the name is not in the file and the file is not known to be durable, so its absence says nothing; `:unreadable`, the file cannot be used or the process is not there.

### A name the base configuration orders (amend 7, 2026-12-30)

*The rule.* **The old path may take a name only when one answer of the gateway shows that nothing in the gateway orders it: no request for it in the list in force, no automatic owner in the base configuration, and no turn running. The end of a request is not that permission.**

*Why.* Conditions 1 to 3 say that the request orders nothing more. They say nothing about the base configuration, which may declare the same name (TG50, TC57) and orders it by itself. Code review round 3 gave the sequence. The name N is due, is being withdrawn, and an apex of the base configuration declares it `http-01`. The scheduler chooses N for the base and pauses before it publishes the turn. An answer taken then agrees on the digest and shows an idle row, declared by the base. The controller completes the withdrawal on it, the issuer starts its order, and a call for N from off the allow-list starts the one-shot. An idle row says what the issuer was doing and not what it may do next. So the condition is "not declared", and not "idle".

*Why "not declared" is evidence where "idle" was a sample.* It rests on two properties the gateway has as built, which are requirements (task G14):

- The answer reads the issuer's published state once: the list in force, the declarations and the running turn are one value, written at a hand-over (D7).
- A turn begins only under the generation in which its name was chosen: `begin_turn` compares the generation under the lock and gives up when a hand-over came between, and a turn that has begun stays in every later state until it ends (D3, "Withdrawn names"; D7).

Take an answer whose state has no automatic owner for N and no running turn. A choice of N made under an earlier generation cannot begin, because the generation moved. No choice of N can be made under this one, because N is not a candidate. A turn that began earlier would be in the answer as running, also when its declaration is gone. So from that answer on this issuer has no work for N and can start none, until a later hand-over declares N again. Two limits. An order that the CA still keeps open after a crash or a timeout of the gateway is not a turn: nothing will finish it, and no answer speaks about it. And the digest in the answer names the requests file only, so the answer cannot show a load of the base configuration that is still on its way. The frozen base configuration of D10 is what rules such a load out. Nothing in the answer does, and no second look would.

*What one observation decides.* For a name in `withdrawing`, the first row that applies. Every later observation is judged from the top again, also the one after a running turn has ended.

| The observation | The name | A waiting `withdraw/1` |
|---|---|---|
| the controller's file is not durable | claimed; durability owed | waits |
| the checked peer answers `bad_request` | the final write is made, as in the last row | as in the last row |
| no answer, any other error, a reply that fails a check, or no agreement on the bytes | claimed; what is missing is reported | waits |
| the name's entry is running, whatever declares it | claimed; a turn still running | waits |
| the name's entry is idle and has an automatic owner | claimed; held for the base configuration | is answered `base_held` |
| anything else that agrees: no entry, `manual`, or reserved | the final write is made; claimed until it is durable | is answered `complete` when it is durable |

A call that is still waiting at its deadline returns `pending`, under no sticky reason (amend 8, fourth text). An answer that showed the name idle stays a correct reason for `base_held` also when the issuer has started a turn since: the claim was kept, which is all that answer was used for. No number of answers that show an owner is evidence for a release.

*`base_held` is a fail-safe.* It is what the controller does when it finds an owner that the frozen base configuration of D10 should not have let arise. The request part is finished and reported so: `status/0` lists the name as held for the base configuration, with the declaration's two words, and no longer as outranked. The name stays in `withdrawing`, so it is claimed, it counts among the 16 rows, and the process stays active. A held name has no waiter after its answer, so it causes no reload and no faster polling. The state ends as D10 says ("A held name"): the owner removed, the gateway restarted, a clear answer, a durable final write. It is not a way of operating. The refusal it rests on is this controller's, given while its published value is resolved and the gateway of this change answers: the saved release has no refusal, and the saved gateway's `bad_request` releases the row. D10 puts zero claims before both.

*Where the exclusion lives.* In the requests file, as the name's entry in `withdrawing`, which is the claim the old path already reads (D1). No member is added to the file, and the gateway reads `names` only. `base_held` is stored nowhere: it is worked out at every observation from the file and the answer.

*The final write.* A name is released when the write that takes it out of `withdrawing` is durable, and not when the file first shows it gone (controller code review round 3, item 2; the fix is task C1's). After the final rename and a directory sync that failed, the name stays claimed and is reported as unresolved, also when the process is restarted and its repair of the sync fails again. The first sync that succeeds releases it. (Amend 8, third text.) This is the case in which the synced rows no longer hold the name; "A requests file that goes away" defines a pending release and gives the case in which they still do.

*Not changed.* A held name is refused with `409 name_has_certificate_request` and the state `withdrawing`, the words of today, and the router is not touched. A call for a held name on the allow-list is answered by step 1 of D7 while the files on disk declare the name; after an owner was removed on disk and before the gateway has loaded that, the call reaches admission and the claim refuses it (TC46).

*Rejected: a second look after the final write.* It is the same observation later, and the choice can fall after it.

*Rejected: the old path asks the gateway about the name at issue time.* D1 rejects it for every name.

*Rejected: a list of held names as a new member of the requests file.* It is a format change for a state that the file and one answer already determine.

### The value published at start (amend 7, 2026-12-30)

The old path decides from one published value and calls no process (D1). So what that value is before the requests process has read anything decides whether the old path may run. One rule covers a new virtual machine, a restart of the process, and a process that never comes up. It replaces the fallback to the allow-list for a file that is unreadable at a start.

- *Before the process is started*, at every start, its supervisor or the application makes one check of the requests path, bounded at five seconds and outside every old-path call, and publishes a value. The value is `dormant` if and only if the allow-list is empty and the path is confirmed absent and (amend 8, stating what the kept claims already meant) the value published before in this virtual machine, if there is one, holds no claim other than a fault-only one and is neither `unreadable` nor `lost` (second text; "A requests file that goes away" defines fault-only). Otherwise it is `unresolved`. A check that fails, or that does not return in time, confirms nothing: `unresolved`. On a restart inside one virtual machine, a check that publishes `unresolved` keeps the claims and the pending releases of the value published before in the new one, and (amend 8) the reasons `unreadable` and `lost` and the list of fault-only names. A check that publishes `dormant` publishes the empty set: the claims and the fault-only list are cleared together (third text).
- *`dormant`* is the empty set. It stays usable when the process never starts, fails in its initialization, or its supervisor gives up: issue and renewal run as on `980bce60`, and no call probes a file or a process.
- *No value at all* is never permission. The old path then refuses as for `unresolved`.
- *`unresolved`* refuses both routes into the one-shot for every name: the API's issue, also for an authorized name that has nothing to do with a request, and the issue of the nightly renewal, a due `[[cert]]` block included. Nothing may rest on a name being absent while it lasts: no `:not_requested`, and no step of D10 that removes anything. It ends when the process, in one pass, has read the path with success and, where a file exists, synced the file and its directory. (Amend 8.) Under the reasons `unreadable` and `lost` no pass ends it; they end with a new start of the controller ("A requests file that goes away"). It comes before the fault state: a file that cannot be read, or is not a valid list, at a start stays `unresolved`. The refusal says what is missing, one of three, and since amend 8 of four, the fourth being *lost* ("A requests file that goes away"). *Not read*: the process has not read the path yet, or cannot. *Unreadable*: the bytes are there and are no list, and the repair is the file's, by the by-hand procedure of D10. *Not durable*: the sync is refused, and the repair is the disk's. The sync is made after the process has started and never inside its start, so the start of the controller waits for the bounded check and for nothing else.
- *What can be read meanwhile.* The published value, always: it is a value, and every refusal carries its state. `status/0` is a call into the process and answers when the process is free. No answer is promised from it while a sync is stuck.

*How it is given.* In the two places of `Mjolnir.API.Certs` that task C11 names. `issue/2` keeps its check. `renew_due/1` logs one error for the run, in the controller's own journal, and returns `{:error, {:unresolved, reason}}`; `renew_due!/1` raises with the reason, so `mjolnir-cert-renew.service` fails. `{:ok, :none}` means that no block is due (`steer.md`, point 49, which replaces the return values of point 39). This edit of the renewal is allowed (point 39). (Fifth text.) The decision for a run is taken once, before the blocks are filtered, and the check at issue stays: a value that turns `unresolved` between the two ends the run with the same one line and the same return values. At the API the refusal is `503 certificate_requests_unresolved` with its reason, for every name, a claimed one included (it comes before the `409` of a claim), given through the router's existing `{:refused, status, body}` branch; the body of a claimed name would tell an unrelated caller to withdraw a request. A read of the value that finds none raises nowhere: `allow_list/0`, `listed?/1` and `claim/1` answer as for `unresolved`. During the check of a restart the value published before stays in place until the new one replaces it in one step. The router and the four files of point 33 are not touched.

*The cost, stated once.* On a sound disk it is the time of one read and two syncs at a start. With a requests file on a disk that refuses the sync, or with a requests path that cannot be examined, every one-shot and the nightly renewal of every block stop, until the repair or until the by-hand removal of D10 was verified, and expiries missed meanwhile are checked afterwards. While the published value is `dormant` there is no gate at all (amend 8, second text: this said "with an empty allow-list and a path confirmed absent").

**Only a complete withdrawal** lets the name be issued on the old path and lets the operator delete its directory in the store, and only after that deletion can the name be requested again (D7, "Admission of a new name"). While it is pending none of the three is allowed, and when the gateway gives no usable answer it stays pending. There is no call that forces it; D10 says what an operator does when the gateway of this change will not come back.

**A request is acknowledged by the same evidence.** A name that was added is acknowledged when the gateway agrees on the bytes that hold it. There is one mechanism, the distinct bytes of each write read back from the newest hand-over, and it serves both directions.

`CertRequests.status/0`, called through the release's `rpc`, returns the allow-list in force in the running process, whether the process is dormant, active or in fault, the requested names and their number, the state of the published value, the names being withdrawn and what each still lacks, the names held for the base configuration with their declaration (amend 7), the requested names the gateway reports as outranked by the base configuration (D1), the acknowledgement (`yes` with the time of the last agreeing observation, `no` with what the gateway reported, or `unknown` with the reason), and `durability`.

*Rejected: a revision number in the file that the gateway reports.* It gives the same evidence as the digest of distinct bytes and adds a field the gateway must parse and an order the controller must keep across a file that was removed by hand. The digest is already reported.

*Rejected: observing again some seconds after an agreement and calling that completion.* It is what revision 4 did. A reload can be delayed for longer than any fixed pause.

*Rejected: letting `request/2` re-admit a name that is being withdrawn.* The row would be back before the evidence for its removal was read, and the old path's refusal would end on a state that never existed in the gateway.

*Rejected: stopping the comparison at the first equal digest, as in revision 3.* See above.

*Rejected: a write command on a socket of the running gateway.* The socket of `add-gateway-serving-query` is read-only by design.

*Rejected: issuing for every app domain and site alias without a request.* It removes an explicit step, multiplies orders by the number of aliases, and makes `mjolnir-nq5x` worse.

*Rejected: a `[[certificate]]` table in `gateway.d/apps.toml`.* Drop-ins may hold routes and aliases only, and it would put certificate requests into the route digest.

### A requests file that goes away (amend 8, 2026-12-30; `steer.md`, points 50 and 51; second text after `reviews/2026-12-30-advise-12.md`; third text after `reviews/2026-12-30-advise-13.md` and `steer.md`, point 52)

*This subsection governs (third text; `steer.md`, point 52).* It is the one statement of these subjects: the states of the published value and its reasons, the two triggers, fault-only names, pending releases, what a look writes, and when the value is `dormant`. Where another sentence of this contract, in this design, in the delta or in the tasks, differs from this subsection on them, this subsection governs.

*The rule.* **Within one life of a controller, a look at the requests path that finds less than was published releases no name. Once the value is `unresolved` because the file was damaged, or because the file is gone while its names are still published, it stays `unresolved` until the controller is started anew.**

*Why.* The accepted code released names on a look alone, and six tests show it (`reviews/2026-12-30-finding-08hs22/failing-test.patch`). A controller starts on a file that is no list, and the value is `unresolved`. The file is moved away, as D4 and the log line told the operator to do until this amendment. The next look finds no file and publishes that as resolved with no claim, before the gateway is asked. The gateway goes on ordering for the list it read last, until its next reload, and without end while its base configuration is refused, and the old path may now order the same names. The same happens when the damaged file is replaced by a valid empty list, when the process is lost while the file is damaged, and when the file goes while the process is down. With an empty allow-list a later restart of the process made the value `dormant`.

*Terms, as the code has them.*

- A *look* is one read of the requests path by the requests process. The check before a start is not a look.
- The process *holds a file* when, before this look, it holds bytes that it read as a valid list or wrote, since its own start. A read that failed leaves that as it was, and so does a sync that is owed.
- It *has resolved* as "The value published at start" says.
- A look finds the file *damaged* when something is at the path and does not give a valid list, which is every fault other than `io` and `timeout`: not JSON, an unsupported version, a row or a member that is not understood, more rows than the file may hold, too large, not a regular file. A path that is confirmed absent is not damage. A look that fails (`io`) or exceeds its bound (`timeout`) has found nothing, and is not damage.
- A *fault-only* name (second text). In the fault state of a process that had resolved, D1 publishes the last set joined with the allow-list. A name that is in that value only because it is on the allow-list had no request. The published value as built cannot tell it from a requested name, since both are `requested` in `claims`. Task C14 therefore adds one member to the published value, a list called `fallback` here: the names a fault publication added from the allow-list that were not claimed in the value before it. Every publication that keeps the claims keeps it, the check before a start included, so it outlives a lost process. The first publication of a resolved set outside the fault state empties it, and a `dormant` publication, which is empty of claims, empties it with them, at the check before a start as well (third text). A name that had a request before the fault is not in it, whether or not it is on the allow-list. While the fault lasts a fault-only name is claimed and the old path refuses it, as D1's fault state always did; what this change promises as unchanged is for names that are not claimed in the resolved value (third text).
- A *real claim* is a claim in the published value that is not fault-only.
- A *pending release* (second text) is a name in the published `releasing` list. The process puts a name there before the final write of its withdrawal. The name leaves the list when the write was not made, or at the first sync that succeeds (third text): if the rows then durable no longer hold the name, its withdrawal is complete and it is released; if they still hold it as `withdrawing`, it loses the marker only, stays claimed, and completes like any withdrawal, on the gateway's evidence and a durable final write. So a process that is lost just before the rename and one that is lost just after it, before the directory sync, leave the same value, and the rules below treat the two alike.

*The sticky reasons come first.* `unreadable` and `lost` are the two *sticky reasons*. A value that has one of them is applied before both triggers and before every other rule for a look and for a check before a start.

*The two triggers. The list is closed.* Both are for a value that has no sticky reason.

1. A process that has not resolved finds the file damaged. It publishes `unresolved` with the reason `unreadable`. That is the publication of amend 7, and what is new is that it lasts.
2. A process that holds no file finds the path absent, while the published value holds a real claim that is not a pending release. It publishes `unresolved` with the reason `lost`.

One look has one finding, so it meets at most one of the two.

*What holds from that publication until the controller is started anew.*

- No look resolves the value: not one that finds the path absent, not one that finds a valid list, whether that is the same file repaired, an empty list or a list with every published claim in it, and not the look of a process that took the place of a lost one.
- The reason moves forward only. `unreadable` stays while looks find damage or fail, and becomes `lost` at the first look that finds the path absent or a valid list. `lost` stays on every result, damage found later included. Neither goes back to `not_read` or becomes `not_durable`.
- The claims, the pending releases and the fault-only names published before are kept in the value. The process writes nothing to the requests file: no file that is gone is written again, no list is taken over, no pending release is written back as a withdrawal, and no withdrawal gets its final write. `request` and `withdraw` return an error, as in the fault state, and `withdraw` never answers `pending`, also when its wait ends without an answer of the process and the name is a pending release: `pending` promises a completion that cannot come in this life.
- Both routes into the one-shot are refused for every name, and the nightly run fails with the reason, as for every `unresolved` value ("The value published at start").
- The reason is part of the published value. The check before a start of the process keeps a sticky reason as it is, so a process that is lost and started again, or that never comes up again, changes nothing.

*What ends it.* A new start of the controller, and nothing else: a new virtual machine, in which no value is published. A restart of the requests process does not end it, and neither does a repair of the file, nor a valid file that appears at the path. The way out is the by-hand procedure of D10, which begins by stopping the controller and ends on the gateway's hand-over line, so that the controller started after it finds a path whose content the gateway is known to hold. D10 says that no other restart is made meanwhile ("Under a sticky reason the controller is not restarted").

*The fourth reason.* `lost` is added, and `unreadable` is not stretched to cover it, because `unreadable` says that bytes are at the path and are no list, and after the second trigger, or after a move, that is false and sends the operator to a file that is not there or is not the fault. `lost` means: the record of which names are claimed was lost in this controller's life, and what the path holds now, a file or none, is not that record. The repair is the same for both, the by-hand procedure of D10. `status/0` shows the state of the process as a fault, the value as `unresolved` with `unreadable` or `lost`, and the claims published before; those claims are not an inventory, since a name the damaged or missing file held and no value ever published is not among them. The refusal of `Mjolnir.API.Certs` gives the fourth reason with words of its own, which is one clause more in the function that task C11 added and no other executable change of that module (amend 8, fourth text: its `@doc` is edited too) (task C14; `steer.md`, point 51).

*The cost, stated once.* After either trigger, every one-shot issue and the nightly renewal of every `[[cert]]` block are refused until the controller is started anew, and expiries missed meanwhile are checked afterwards. After a start on a damaged file, repairing the file in place under the running controller no longer clears the state, which the accepted code did and one accepted test pinned (task TC69). While the published value is `dormant`, none of this is reached, and a read that fails on a host that never had a requests file does not lead to it (task TC74).

*How the triggers sit beside the rules that stay.* For one look, the first of these that applies, and no other:

| | The value in force, the process, and what the look finds | What applies |
|---|---|---|
| 1 | the value has a sticky reason | this section: nothing resolves and nothing is written, whatever is found; the reason as "The reason moves forward only" says |
| 2 | the look fails or exceeds its bound | as before, and no trigger: `not_read` while the process has not resolved; the fault state when it has, with the names it adds from the allow-list recorded as fault-only |
| 3 | the file is damaged, and the process has not resolved | trigger 1 |
| 4 | the file is damaged, and the process has resolved | the fault state of D1, as before, the value stays resolved; the names it adds are recorded as fault-only, as in row 2 |
| 5 | the path is absent, the process holds no file, and the value holds no real claim | as before: resolved with no claim, or `dormant` where the allow-list is empty; the fault-only names leave the value |
| 6 | the path is absent, the process holds no file, the value holds at least one real claim, and every real claim is a pending release | as before: those names are written again as withdrawals and end on the gateway's evidence |
| 7 | the path is absent, the process holds no file, and the value holds a real claim that is not a pending release | trigger 2 |
| 8 | the path is absent or holds a valid list, and the process holds a file | as before, "It observes for as long as it is active": equal bytes need nothing, after a fault they are written once more; a file that is gone is written again; other bytes are taken over (TC51). What is written is exactly the rows held, without adding any name from `releasing` (third text): a pending release that is among the held rows as `withdrawing` is written with them, and one that is not is not put back. What a sync then does to the marker is in "Terms" |
| 9 | a valid list, and the process holds no file | as before: the first file of that process, taken as its list and resolved after its sync |

*Reason and owed sync (second text).* For a process that has not resolved, under no sticky reason, the reason follows the last read and the sync is a separate debt:

| The read of this pass | The sync | The value after the pass |
|---|---|---|
| fails or exceeds its bound | not tried; one that was owed stays owed | `unresolved`, `not_read`, also where it was `not_durable` before |
| a valid file | fails | `unresolved`, `not_durable`, again after a `not_read` between |
| a valid file | succeeds | resolved |
| absent, by row 5 | none is owed | resolved, or `dormant` |

Only a pass in which the read succeeded and no sync is left owed resolves the value. So `not_read` ends at a read that succeeds, by this table, and the outstanding sync debt at a sync that succeeds in a pass whose read succeeded (third text). A failed read sets no sticky reason and clears none.

*Not changed, and not promised.*

- *The first request on a clean host.* A path that is absent with nothing published resolves, and the first request writes the file, as before.
- *`dormant`* is unchanged for a start where nothing was published, and so is what `steer.md`, point 47 (b), promises for a value that is `dormant`. Production is in that state. On a host that never had a requests file, with or without names on the allow-list, a read that fails ends in `not_read` or in the fault state and never in `lost`, also across a lost process.
- *The takeover of a hand edit by a process that holds a file* (TC51) is unchanged, under no sticky reason, and stays outside this contract ("Nobody else writes it"): it can drop a name that had no withdrawal. Row 8 is where it sits: the triggers need a damaged file, or a process that holds no file.
- *A valid list that omits a published claim, read by a process that holds no file under no sticky reason,* is taken as that process's list by row 9, and the claim is gone when the value resolves. That is a hand edit made while no process held the file. Not covered: neither trigger sees it, and "Nobody else writes it" rules it out (`steer.md`, point 51).
- *A controller started anew without the by-hand procedure.* A new virtual machine has no value from before, so it resolves on what it finds, an absent path included. Not covered: the contract does not detect it. D10 gives the operator's rule ("Under a sticky reason the controller is not restarted"), and a breach of it is an incident and not a safe rollback. The five-check recovery of D10 ("If the gateway of this change cannot start") is another case and stays as it is. A file put back byte for byte by hand is not detected either (D10, "Why a restart").
- *A timeout is not damage.* See "Reason and owed sync"; `steer.md`, point 48, stands.
- *The order of the refusals* is unchanged: `503 certificate_requests_unresolved` for every name comes before the `409` of a claim and before `503 certificate_requests_unreadable`, with `lost` as with the other reasons.

*Where a claim still ends without a complete withdrawal.* D1 says that a name is released only by a complete withdrawal. After this amendment that is true of every look of a controller's life, with three exceptions. Two are the hand edits above, which the contract rules out and does not catch. The third is not a release: a fault-only name had no request, and it leaves the set by row 5 or when the fault ends. Beyond one life it has the exceptions the contract already names: the by-hand procedure of D10, which is the supported one and rests on a restart of the gateway; a new controller on a path that was changed without that procedure, above; and the saved release, which has no refusal (D10).

*The two log lines, by their meaning.* The line that said "nothing is written until it is repaired or moved" is replaced by two, and the wording is the builder's.

- For damage, and for `lost`: it names what was found; it says that the file is not to be moved or edited while the controller runs; and it says that the way out is to stop the controller and follow the by-hand procedure. It does not contain an instruction to repair or to move the file.
- For `io` and `timeout`: it names which of the two; it says that the path is read again within a minute; and it says that the file is to be left alone.

*Rejected: releasing on a new piece of evidence from the gateway.* It needs a question that shows running turns and automatic owners for names the controller no longer knows, which is growth of the wire contract (`steer.md`, point 50).

*Rejected: writing the remembered claims back as withdrawals.* It repairs only the cases in which the names are remembered. A controller that starts on a damaged file remembers none.

*Rejected: `unreadable` for both states.* See "The fourth reason".

*Rejected (second text): subtracting the allow-list from the claims in trigger 2.* It would also discard a real request for a listed name (`reviews/2026-12-30-advise-12.md`, item 1).

## D5. HTTP-01 inside the issuance

For an HTTP-01 name the issuer opens an order, takes the HTTP-01 challenge, and gives the serving side the token and its key authorization through one shared in-memory table. The existing handler for `/.well-known/acme-challenge/<token>` looks in that table first and then in the webroot directory, as it does today, so the old path's `cert issue` and the relay's script keep working while the gateway issues. The entry is removed when the attempt ends, on every path: success, refusal, timeout, a dropped certificate (D3), and a panic of the attempt. Nothing is written to disk for the challenge.

**The HTTP-01 path makes no Cloudflare call.** Today a pass returns at once when the token cannot be read, and every attempt looks up the DNS zone before it opens the account. Both become steps of the DNS-01 path only:

- The token is read, and the Cloudflare client built, only in the preparation of a DNS-01 attempt. Without a readable token the DNS-01 names are not runnable and are reported as `no_token`; the HTTP-01 names are worked through.
- The zone lookup, the TXT record and its cleanup belong to a DNS-01 attempt. An HTTP-01 attempt sends nothing to Cloudflare, with or without a token.
- The cleanup of TXT records left by earlier attempts runs only when the token is readable.
- The account is identified by the CA's directory address and the contact address. The Cloudflare token stops being part of that identity, so an HTTP-01 name can open or reuse the account without it.

The living requirement "No order for a zone the token cannot see" is narrowed to DNS-01 names in the delta for the same reason.

*Rejected: the issuer plants a file in the webroot.* A killed process would leave key authorizations on disk that nothing owns, and the directory is shared with `cert issue`.

`mjolnir-gateway cert issue` stays as it is.

## D6. Order of work, eligibility, waking, and limits

Review round 2 showed that revision 3 promised clocks its own rules could not keep. Review round 3 showed two things more: a name whose turn failed before an attempt record existed had no retry time and was chosen again at once, in front of every other name; and the promises counted from the start of an attempt, although the work before it can take minutes. This section defines the scheduler from four terms and promises only what follows from them.

### Four terms

- **A wait is an eligibility time.** The wait of a name (one hour after an incomplete attempt, doubling to a day, or a longer `Retry-After` from the CA, which is kept) is the earliest instant at which another attempt for that name may start. It is not a promise that an attempt starts then.
- **A turn** is the issuer's whole work on one name: from the instant the pass chooses the name to the instant it lets go of it. A turn has the parts of D3 (preparation, the start section, the order, the commit section) and **one budget of five minutes, counted from the choice**. Preparation is inside the budget, as it is in gateway `899b72c6`, where the budget starts before the zone lookup and the opening of the account (`issuer.rs`, `attempt_name`). One turn runs at a time. A turn can end in its preparation or in its start section and never become an attempt.
- **An attempt** for a name starts when its start section ends (D3): the attempt record is on disk and the attempt has a number. An attempt asks the CA for at most one order. Places of the allowance and attempt numbers are counted in attempts, at their start. So a request to the CA that timed out, or whose answer was lost after the CA accepted it, is counted, because its attempt was.
- **A name is runnable** at an instant when all of this holds: it has a declared issuer that may act (it is not held, blocked, reserved or manual); it is due (no usable certificate, or inside the renewal lead); its eligibility time has passed; no retry time of its own is running (below); the account is not waiting; for a DNS-01 name, the token is readable and its zone is not marked as not visible; and, for a first certificate of a requested name, the allowance has a free place.

### The pass, and the round inside it

A pass starts at startup, on a reload and at a wake time, and repeats one step: from the newest configuration and the state of the store, choose a name and give it a turn. The pass ends when no name is runnable.

**Which name is chosen.** The first, in the order below, among the names that are runnable and have not had a turn in the current *round*. The round is the pass's memory of which names have had a turn. When every runnable name has had one, the round ends: the memory is cleared and the choice is made again. The memory is kept through reloads and is cleared when the pass ends.

Two things follow, and the promises below rest on them.

- Within a round no name has a second turn, however its first one ended. A name that fails cannot come back in front of names that have not been tried.
- A name that becomes runnable during a round and has not had a turn in it (a renewal that becomes due, a place that becomes free, a wait from an earlier round that ends) is chosen at its place in the order, ahead of everything behind it. The priority of operator names and renewals over first certificates is kept. A name that has had its turn in the round is the subject of the last point here.
- A requested name that enters the list in force during a round, through the hand-over of a requests file that adds it, takes its first turn after every name that was already waiting in that round: until the round ends it is chosen only when no runnable name that was in the list before it is left without a turn. Names that enter in the same round keep the order in which they entered, and names that one hand-over adds together keep the order of the file. From the next round on it has its place in the order. A name added to the file therefore cannot move in front of a name that was waiting when it arrived (`steer.md`, point 25).
- The end of a retry time, of a wait, or of the twelve hours of a recheck makes a name eligible for its next turn. It does not give the name a second turn in a round: the turn comes in the current round only if the name has not had one in it, and in the next round otherwise.

This is the progress rule of gateway `899b72c6`, kept and written down: there a pass walks the list of due names once, and a name that fails at any point, in the zone lookup, at the account or in the order, is passed by and the next one is tried (`issuer.rs`, `one_pass`). Revision 4 chose again after every attempt without remembering which names it had chosen. A DNS-01 name whose zone lookup failed, which writes no attempt record, then stayed first in the order and was chosen every time.

The order:

1. names the base configuration declares: those with no usable certificate first, then by soonest expiry;
2. requested names that have a certificate of their own in the store, by soonest expiry;
3. requested names that have none (first certificates), in the order of the requests file, starting after the cursor.

**What counts as a renewal.** A requested name is in class 2 when its directory holds a bundle whose only name is that name, usable or not. An expired certificate of the name's own therefore still makes it a renewal, and it needs no place of the allowance: the allowance limits certificates for new names, and this name is not new.

**The cursor.** The issuer remembers the requested name of the last first-certificate attempt and the position that name had in the file. The next such attempt is for the first runnable class 3 name after it in file order, wrapping at the end. When the remembered name is no longer in the file, the search starts at the position it had, which is where the names behind it moved to. A name whose first attempt failed has its own wait and comes round again in turn, not at the head. The cursor moves when an attempt starts and not when a turn does: a turn that ends before its attempt leaves the cursor where it was. The cursor is in memory; after a restart it is at the top of the file.

### How a turn can end, and when its name may have another

Every turn that ends without a stored certificate leaves its name with an instant in the future before which the name is not runnable. No ending leaves a name runnable at once, so a name that fails alone cannot make the issuer spin, and the round keeps it from running in front of others.

| The turn ended | Reported as | The name may have another turn | Kept in |
|---|---|---|---|
| in preparation: the Cloudflare token cannot be read (DNS-01) | `no_token`, for every DNS-01 name | when the token is read again: on a reload, and twelve hours after the last read | memory |
| in preparation: the Cloudflare client could not be set up, or the zone lookup failed (an error of the API, a timeout, an answer that cannot be read) | `local_retry`, kind `dns` | ten minutes after the turn began | memory |
| in preparation: the lookup succeeded and no zone matches | `zone_not_visible` | when the zone is looked up again: on a reload, and twelve hours after the lookup | memory |
| in preparation: the account could not be opened or registered | the account's wait, not a state of the name (below) | when the account's wait ends | memory |
| in preparation: the five minutes ran out | `local_retry`, kind `timeout` | ten minutes after the turn began | memory |
| in the start section: the store lock was not free within five seconds, the attempt record could not be read, or the authority or the attempt record could not be written | `local_retry`, kind `store` | ten minutes after the turn began | memory |
| in the start section: the name is held or blocked | `held`, `blocked` | when the record is read again: on a reload, and twelve hours after this turn | memory |
| in the start section: the name is no longer declared to this issuer | by its new declaration, or not at all | under its new declaration | |
| after the attempt began: the order failed or timed out, or its certificate was dropped | `waiting` | at the wait written in the attempt record | disk |
| with a certificate stored that is already due when it arrives | `waiting` | at the wait written in the attempt record, which is kept in this case, as today | disk |
| because the process stopped | nothing | after the restart every name is looked at afresh; a wait on disk still holds | |

A lookup that fails is not a zone that is not visible. Gateway `899b72c6` already tells them apart (`cloudflare.rs`, `find_zone`: an error of the API or of the transport, against a completed search with no match), and a failed lookup there ends the name's part of the pass with nothing recorded. Here it has the ten-minute retry of its own.

**What a reload ends, and what it does not.** A reload ends three of these states, because in each of them the operator's change is what the issuer waits for: an unreadable token, a zone marked as not visible, and a name found held or blocked. It ends no ten-minute retry time and no wait. The controller's reconciliation may reload once in ten seconds (D4), and with this rule it cannot make a failing name run more often than once in ten minutes. A reload can cause one more lookup for a marked zone and one more read of a held record, at most one for each such name in a round.

**The twelve hours are times, not ticks of a sleeping issuer.** Each recheck in the table is due twelve hours after the last look, also in a pass that has not slept in between. Due means eligible. The look is part of the preparation of a turn, so it is made in the name's next turn under the round rule, and never outside a turn, where its cost would be missing from every bound. Revision 4 of this section said "at the next choice", which review round 4 showed to contradict the round: a name that has had its turn cannot have a lookup that is part of a second one. In the proof phase a round is shorter than twelve hours (below), so a name whose last look was twelve hours ago has not had a turn in the current round, and its recheck is made within one round of the twelve hours. A ten-minute retry is an eligibility time in the same way.

A turn that ended before an attempt existed is reported like a failed attempt without a number (D7), so the state and its kind can be read, and the controller never takes it for the failure of an attempt it is waiting for.

### Sleeping and waking

While a name is runnable and no turn is in progress, the issuer starts a turn within 60 seconds. When no name is runnable it sleeps until the earliest **future** instant at which a name can become runnable, and wakes no later than 60 seconds after it:

- a wanted name with a usable certificate enters its renewal lead;
- the eligibility time of a due name arrives;
- a place of the allowance becomes free, when a first certificate is waiting for one;
- the account's wait ends;
- a ten-minute retry time arrives;
- a twelve-hour recheck of the table above is due;
- the pass interval (twelve hours, as today), which is now only an upper bound on the sleep.

A reload wakes it at once. An instant in the past is never a reason to wake: if a name's eligibility time has passed and the name is still not runnable, something else holds it (the account, the allowance, a hold on its authority), and the end of that is the event. So the issuer does not spin while the account waits: no name is runnable, the only event is the end of the account's wait, and it sleeps until then.

### The six production DNS-01 names under this loop

The six pinned names run under this loop from the first gateway deploy, with the allow-list empty and no requested name. Compared with gateway `899b72c6`:

| | `899b72c6` | this design |
|---|---|---|
| A due name in a pass | attempted once, in order of expiry | has one turn in every round, in the same order, and a pass has at least one round |
| One name fails, at any point | the next name is tried | the same: its turn ends and the next name is chosen |
| The budget | five minutes, from before the zone lookup | the same |
| A name whose order failed | tried again at the first pass after its recorded wait: on a reload or at the twelve-hour tick | tried again when its recorded wait ends, in its turn |
| A name whose zone lookup failed | tried again at the next pass | tried again after ten minutes, in its turn |
| The account cannot be opened | no name is tried until the hold ends; a changed directory, contact address **or token** ends it | no name is tried until the wait ends; a changed directory or contact address ends it, a changed token alone does not (D5) |

So each due name is attempted in a pass and one failure does not block the others, as today. Two retries are sooner than today. One thing is later: an account hold is no longer ended by a new Cloudflare token alone, because the token left the account's identity (D5); it ends at its time, with a new directory or contact address, or with a restart, since it is kept in memory.

### What can be promised about delay

Each promise states its conditions. Every bound is on the start of a **turn**; within its turn a name's attempt starts inside the five minutes or not at all. None says anything about the CA: local order and local limits do not create capacity there, and a rate limit shows up as failed attempts with their own waits.

- **Capacity.** One turn runs at a time and takes at most five minutes. In the worst case the issuer completes twelve turns in an hour, and nothing below promises more. All bounds are finite because the set of names is: the names of the base configuration and at most 1,000 requested ones. In the proof phase the requested names are at most 16 (D7), and the bounds below that give numbers use that.
- **A fixed list.** Every promise below that spans more than one turn is made for a list that does not change while the promise runs: no request is added, and the base configuration declares the same names (`steer.md`, point 25). Review round 4 showed why. Requests appended to the file lie after the cursor and before the wrap to a name at the head, and a tail that is filled again in every window can postpone that name without end. The proof phase bounds the appending, to 16 names in total, entered by an operator, and the rule for a name added during a round bounds what one addition can do to that round. Beyond that, a promise begins anew at each addition.
- **A round.** A round gives each name at most one turn, so it has at most as many turns as there are names with an issuer that may act: the names the base configuration gives to the gateway's issuer, D of them, and at most 16 requested names. A turn takes at most five minutes and starts within 60 seconds of the end of the one before, so a round ends no later than (D + 16) × 6 minutes after it began. On production D is six: at most 22 turns, 110 minutes of turns, 132 minutes in all. A round is shorter than twelve hours for every D up to 103.
- **Starting.** While a name is runnable and no turn is in progress, a turn starts within 60 seconds.
- **Turns.** Let N be runnable from an instant t and stay runnable, and let N not have had a turn in the current round. Before N's turn starts, only names ahead of N in the order get turns, and each of them gets at most one. If A names ahead of N are runnable at some instant before N's turn, N's turn starts no later than 60 seconds plus five minutes times (A + 1) after t; the one is a turn already in progress at t. This needs no assumption about how the turns ahead of N end. A name that failed, a name whose retry time ended meanwhile, and a name that was renewed and is due again at once because its certificate lives no longer than the renewal lead, each still had their one turn of the round. For a name that was added during the round, the names ahead of it are, in that round, all the names that were already waiting (above).
- **Rechecks and retries.** A twelve-hour recheck and a ten-minute retry are eligibility times, and the look or the retry is made in the name's next turn. While a round is shorter than twelve hours the name has not had a turn in the current round when its twelve hours end, so the turn promise applies from that instant, and the recheck is made no later than twelve hours plus one round after the last look. A ten-minute retry can end inside the round its turn was in. The name then waits for that round to end and has its place in the next: its next turn starts no later than ten minutes plus two rounds after the failed turn began. Both hold while the name is otherwise runnable, as in the turn promise.
- **A name that already had its turn in the round.** If N has had a turn in the current round, the round ends first, which takes at most one turn for each other name that is runnable and has not had one, and then the promise above applies in the new round.
- **A name that stops being runnable.** If N stops being runnable before its turn (the account begins to wait, the allowance fills, the token becomes unreadable), the promise ends, and begins anew at the instant N is runnable again. This is the example of review round 3: with ten first certificates ahead of N and ten free places, N is runnable at minute zero, stops being runnable when the tenth place is taken, and is runnable again at minute sixty.
- **After a wait of the account.** When it ends, every due name becomes runnable together. The first turn starts within 60 seconds and the others follow one at a time under the turn promise, each up to five minutes after the one before. Nothing promises that they all start within a minute.
- **First certificates, for a fixed list.** A first certificate has no deadline and no order of its own (`steer.md`, point 30). A requested name without a certificate has what the round gives every name, for a list that does not change. If it is runnable when a round begins and stays runnable, it has its turn in that round. If its turn ended without an attempt, or its retry time ends inside the round its turn was in, it has its place in the next round. So from any instant at which the name is runnable and stays so, its next turn starts no later than two rounds later, which is 264 minutes on production. To be runnable a first certificate needs a free place of the allowance, as before, and a name that stops being runnable begins the promise anew when it is runnable again (above). A turn is not an attempt: it can end in its preparation or in its start section, and the name then has a ten-minute retry and the same promise from the end of it. Nothing is promised about which of two first certificates is attempted before the other. The cursor decides the choice among the first certificates that are runnable and have had no turn in the round, and no bound is drawn from it. Review round 5 replayed two traces in which a count of the names between the cursor and a name, and a deadline computed from that count, did not hold: a name whose turn ended before its attempt has had its turn in the round, so the names behind it are chosen first and the round's other work comes again before its next turn. The proof phase is an operator's trial of at most 16 names and needs no tighter figure than the round's.
- **A failure costs its turn.** A turn that fails delays the next turn by at most five minutes. If it had become an attempt for a first certificate it also used a place of the allowance, exactly as a successful one does, so with the allowance used up the next first certificate waits for a place and not for five minutes. A turn that ended before its attempt began used no place.

### Limits on HTTP-01 orders

- A name with a usable certificate outside its renewal lead is not attempted.
- Any incomplete attempt makes that name wait at least one hour, doubling to a day, written to disk in the start section, so a restart cannot attempt it again at once. This is the limit that holds across restarts.
- At most ten first-certificate attempts for requested names start in any sixty minutes **of one process's lifetime**. The window slides: a place becomes free sixty minutes after the attempt that took it started. The count is in memory and a restart clears it (`steer.md`, point 5), so a restart can let ten more distinct names start at once. The delta says so in the requirement itself. Across restarts the only bound is the per-name wait above. The count is made durable before admission is widened beyond proof names; that is owed by `add-certificate-handover` (`steer.md`, point 20).
- The requests file holds at most 1,000 names: the gateway reads no more. The controller of this change admits a name only while the file holds fewer than 16 rows (D7), so in the proof phase the gateway is never given more than 16.

**An account failure is not a name's failure.** One ACME account serves every name. When the account cannot be opened or registered, which is found in the preparation of a turn, no name is attempted until the account's wait ends; no attempt record is written or lengthened, no place of the allowance is taken, and the state is reported as the account's, with the end of its wait (D7). A `Retry-After` from the CA that is longer than the computed wait is kept. When one order fails, only that name gets a wait.

**For names in the store, `mjolnir-l2g1` and `mjolnir-v8g6` cannot occur.** There is no "soonest due host": every runnable name gets its turn, and a failure gives that name its own wait. The directory is the name itself; `_wildcard.` cannot collide because a hostname has no underscore; only canonical names are accepted; key and chain are one file and one rename. Both bugs stay open on the old path, for the names that are on it.

## D7. The controller's side for a name on the allow-list

For a name that is not on the allow-list, `POST /api/certs/issue`, `GET /api/certs` and `cert_present` are the code of today (D9), with the one refusal of D1 for a claimed name. This section is about a name that is on it.

`POST /api/certs/issue` keeps its lookup (app, then live site alias, then 404) and every refusal it has today, the owner check included. Then, in this order:

1. **One question to the offline loader.** It runs `mjolnir-gateway config classify --json <host>` once (D8). The answer gives the host's class, whether this gateway orders requested names (`http01`), and the name's declaration. This one invocation serves the app branch and the site branch, and it is the only loader policy on this path.
   - A binary that does not know `--json`, or `http01` false: `503 certificate_requests_unsupported`.
   - The base file cannot be read and is not missing: `503 gateway_config_unreadable`.
   - Site branch, class `Local` or `Iroh`: `409 host_routed_elsewhere`, as today.
   - The name is `manual`, or reserved without an issuer: `409 name_managed_by_gateway`, with the declaration in `detail`. This is the answer for a proof name that already has a `[[cert]]` block: its block keeps being served and the nightly timer keeps renewing it.
   - The name is declared by the base configuration with `dns-01` or `http-01`: the gateway orders it by itself. No request is written, on either branch; do step 2, skip steps 3 and 4, and wait as in step 5.
   - Otherwise (requested already, or undeclared): continue. Only in this case would a request be the name's declaration in force, and only in this case is one written.
2. **Look before writing.** It asks the running gateway about the host (the operation below) and keeps three things: whether the name is already served exactly, the gateway's instance id, and the issuer's attempt counter. If the gateway gives no answer it keeps nothing and goes on.
3. **Admission.** `CertRequests.request/2` receives the name, the binding and the caller. A name already in the file changes no byte (its binding fields are updated when they differ), and none of the checks for a new name is made for it. A name that is being withdrawn gives `409 certificate_withdrawal_in_progress` and nothing is written (D4). For a new name: a file in the fault state gives `503 certificate_requests_unreadable`, where the published value is resolved (amend 8, third text; D4, "A requests file that goes away"); then come the four checks of "Admission of a new name" below, the first of which is the full file (`503 certificate_requests_full`), each refusing with an error of its own and writing nothing; a write that failed before the rename gives `503 certificate_requests_unwritable` and nothing was written; a directory sync that failed after the rename gives `503 certificate_requests_uncertain`, and the name is in the file (D4).
4. **Acknowledgement.** The reconciliation of D4 runs. It continues in the background after this call returns.
5. **Wait.** One deadline of 120 seconds, measured on a monotonic clock from the moment admission is settled, covers steps 4 and 5. Once a second it asks the gateway about the host.
   - `200` with `status` `unchanged` and the served certificate's expiry when step 2 saw the name served exactly.
   - `200` with `status` `installed` and the expiry when an answer shows the name covered, selected as an exact entry, and the TLS listener bound.
   - `500 cert_issue_failed` when the name's last attempt failed and that attempt is newer than step 2: same instance and a higher attempt number, or a different instance. The body carries `reason`, the one word the gateway gave for the kind of failure. Without the observation of step 2 no failure is attributed, and this answer is not given. A turn that failed before an attempt existed has no attempt number (below) and is never attributed either: the call goes on waiting and ends `pending`.
   - `202` with `status` `pending` and `not_after` null when the time runs out.
   The request stays in the file in every case, and the gateway retries after its recorded wait.

On this path the controller starts no `cert issue`, reads no PEM file, writes nothing under `/etc/mjolnir/certs`, and does not edit `gateway.toml`.

### Admission of a new name

Review round 4 showed that a name could enter the new path while the old path, or an earlier request, still had work or state for it. In the proof phase a name is admitted only when nothing of either kind exists (`steer.md`, point 24). Step 1 already refuses a name with a `[[cert]]` block, with `409 name_managed_by_gateway`. `CertRequests.request/2`, the one process that writes the file, makes four more checks for a name that is not in the file. It makes them inside the call that would write the row, so two calls cannot both pass a check that only one of them may pass.

| Check | Refusal | Who looks, and at what |
|---|---|---|
| The requests file is full: it already holds 16 rows, counting the names in `names` and the names in `withdrawing` | `503 certificate_requests_full` | the process, at the list it holds. The allow-list is not consulted: a row counts whether or not its name is still on the list |
| The old path has files for the name | `409 name_has_old_path_files`, saying in which directory | the process, which runs as root, at the two directories the old path uses for the name: `<certs>/<slug>/` (`/etc/mjolnir/certs`, application key `:gateway_certs_dir`) and `<issued>/<slug>/` (`/var/lib/mjolnir-gateway/issued`, key `:cert_issue_out_dir`) |
| The gateway cannot be asked about the store | `503 certificate_store_unobserved` | the process asks the gateway about the one host, inside this call, and gets no usable answer |
| The store has a directory for the name | `409 name_has_stored_directory` | that answer, member `host.directory` (below). The controller does not read the gateway's state directory |

**The old path's files, and the slug.** Both directories are named by `slugify/1` of the name, the function the old path itself uses (`lib/mjolnir/gateway/certs.ex`), and the old path writes to no other place for a name. So the check cannot miss files of the name. It can refuse a name that has none: the slug joins runs of hyphens and replaces other characters, so two names can share a directory (`mjolnir-v8g6`), and the check does not try to find out whose files it sees. A directory at the name's slug refuses the name. So does a path there that is not a directory, and a path that cannot be examined. A refused name is not a candidate for the proof phase, whose names have never had a certificate on the old path (D9), and this change gives no procedure that makes it one.

**A one-shot that is still running.** The old path orders in a transient unit of its own (`systemd-run`), which a restart of the controller does not stop. The review's sequence is: a call for N on the old path starts its one-shot; the operator restarts the controller with N on the allow-list; the new process sees no block and admits N while the one-shot still orders. The check above closes it on this evidence. The one-shot is given `<issued>/<slug>/` as its output directory, and the first thing its issuance does, before it opens an account or speaks to the CA, is to create that directory (`acme.rs`, `fs::create_dir_all(&cfg.state_dir)`; `main.rs` passes `--out` as that directory). Nothing in the controller removes it afterwards. So from before the one-shot's first request to the CA, and for good after it, N is refused. What is left is the moment between the start of the transient unit and that first action, against a controller restart of about four seconds and a request the operator then sends. A3 does not rest on that moment: before the first request for a proof name the operator checks that no one-shot is running (D10).

**A directory in the store.** The process asks for itself and does not use what step 2 saw, because the call may have waited since then, and a withdrawal of the same name can have completed in between; in the one process that writes the file, the answer is read after every earlier write and before this one. A withdrawn name keeps its directory: a certificate that is still served, an authority record, and perhaps an attempt record with a wait. Such a name is not requested again until the operator has removed its directory (D10, "Taking a proof name out"). The rule gives one plain fact for every step of D10: *a name that is not claimed and has a directory in the store cannot become claimed.* A directory therefore cannot be removed under a turn that has just been admitted, and a completed withdrawal stays effective until the operator's next deliberate step. A name that the base configuration declares never reaches this check, since step 1 sends it another way; its directory belongs to that issuer.

**Without an answer nothing is admitted.** The check on the store needs the gateway's word. When the socket is absent, the gateway does not have the operation, or the answer fails a check, a new name is refused and the operator sends the request again when the gateway answers. A name that is already in the file is not affected: its call goes on to steps 4 and 5 and ends `pending` as before.

**Rows are counted, not list entries.** The allow-list holds at most 16 names at a time and can be replaced at every restart, so it does not bound the names that are outstanding: the review admits sixteen, replaces the list with a seventeenth name, restarts and admits that too. The bound is therefore on the file. Requested and withdrawing names are counted together because both are claimed and both can still have a turn in the gateway. So in this change a full file is a file of 16 rows, and the refusal keeps the name it had, `certificate_requests_full`. The limit of 1,000 stays what the gateway accepts when it reads a file; the controller of this change never writes a seventeenth row. `add-certificate-handover` raises the controller's limit when it opens admission.

The total of the proof phase, at most 16 names for the life of this change, is not counted by the controller, because a name whose withdrawal is complete has no row any more. The operator counts it in the rollout record, which keeps every proof name (D10).

**Served is read from the catalog alone.** The issuer reports an attempt as `stored` when the bundle is on disk and hands the certificate to the publisher, which swaps the catalog a moment later. The controller returns `installed` only from what the catalog part of an answer says, so it never reports a certificate the listener does not yet hold; an answer whose issuer part says `stored` and whose catalog part does not yet cover the host means "ask again".

### One loader policy on the request path

Today the site branch classifies the host with the tolerant loader (`config classify`: a drop-in that does not parse is skipped, a missing base file is an empty table). This path uses the same loader for the whole call, once, and takes the issuer policy from the same answer. That is sound because the policy depends on the base file and the requests file only: a drop-in can add no name and no declaration. A missing base file is still classified `Reject` and classification still refuses nothing, but a gateway without a base configuration orders no certificate, so the call ends in `503 certificate_requests_unsupported` and writes nothing.

### The `certificates` operation on the serving socket

This design invents no second channel and no second client. It uses the socket of `add-gateway-serving-query`, and it obeys the three rules that contract sets for every operation.

- **It only reads.** It changes no route, certificate, configuration, counter or file, and it does not take the store lock.
- **An unknown operation is `bad_request`, and that means "this gateway does not have the operation".** A gateway built before this change answers `certificates` that way. The controller reads it as exactly that and never as a missing socket. For certificates there is no fallback at all.
- **It states its instant.** A certificate answer does not come from the prepared `applied` bytes, because the catalog changes when a certificate is stored, without a load. The operation takes one snapshot of the certificate catalog, the same value the TLS listener reads, and `certificates`, every `selected` and `host.served` come from that one snapshot. It then reads the issuer's published state, a value only the issuer writes, for `issuer`, `requests` and `wanted`. Those are two instants, a few instructions apart, and no decision of the controller combines them: "served" is read from the catalog part alone and "failed" from the issuer part alone. The operation moves none of `started`, `finished` and `generation`; storing a certificate moves none of them either.

**On the controller's side every read goes through `Mjolnir.Gateway.Serving.ask/2`**, the sibling's one entry point (`steer.md`, point 17). The caller passes the questions it wants answered; the reply is read, checked and questioned inside one short-lived process of bounded heap, and what comes back is small. This change gives that function a second request line, a second list of checked fields, and a second set of questions. Everything else is the code that contract builds and is used as it is: the check that the answering peer is a process of the gateway's unit, before the connection and after the answer; the one deadline of one second; the capped heap; reading to the first newline within 8 MiB and to the end of the stream; decoding with string keys and refusing a key written twice. The request line is one of two fixed shapes. The host in it is a name the controller has already made canonical; nothing the controller sends is taken from a reply. (texts, 2026-12-30; bead mjolnir-08hs.23) An operator asks the same way, by `rpc` on the running controller: `Mjolnir.Gateway.Serving.ask([host: "<name>"], op: :certificates, host: "<name>")`. The command `mjolnir-gateway serving` always sends the `serving` operation and cannot ask for `certificates`. That is a gap: without a running controller no command of this change gives this answer.

The questions of this change, each answered inside that process with a result whose size does not depend on the reply:

- *the requests report*: `in_force`, `last_read`, the instance and the attempt counter;
- *one host* (a name): whether it is covered, exact and served with the listener bound, the served certificate's expiry and fingerprint, the name's declaration, its last attempt, and whether the store has a directory for it;
- *these names* (at most the 16 of the allow-list, plus the names being withdrawn): for each, its stored entry's names, expiry and CA name if it has one, whether it has a `wanted` entry that a request declares, and its declaration;
- *outranked* (the requested names, at most 1,000): which of them the gateway reports with a declaration other than a request. The result is a list of names, each at most 253 bytes.

The catalog and the `wanted` list never leave that process.

The setting `MJOLNIR_GATEWAY_SERVING_QUERY` chooses how a publication is confirmed and does not govern certificate reads: with `off` the controller still asks the socket about certificates. The sibling's `steer.md` settles this the same way (`off` governs route confirmation only).

Request: `{"v":1,"op":"certificates"}`, or `{"v":1,"op":"certificates","host":"shop.example.com"}`. Answer:

```json
{"v": 1,
 "instance": "<as in the serving answer>",
 "listeners": {"tls": true, "quic": false},
 "requests": {"in_force": {"source": "file", "sha256": "<64 hex>", "count": 3, "skipped": 0, "over_limit": 0},
              "last_read": {"result": "accepted", "kind": null, "sha256": null}},
 "issuer": {"attempt_seq": 41,
            "account": {"state": "ok", "until_unix": null, "kind": null},
            "first_issue": {"used": 3, "limit": 10, "next_place_unix": null}},
 "certificates": [
   {"host": "shop.example.com", "names": ["shop.example.com"], "more_names": false, "source": "stored",
    "selected": true, "authority": "request", "produced_by": "request",
    "not_before": 1798000000, "not_after": 1805776000,
    "sha256": "<64 lowercase hex of the leaf>", "issuer_dn": "C=US, O=Let's Encrypt, CN=R11"}],
 "wanted": [
   {"name": "shop.example.com", "issuer": "http-01", "declared_by": "request", "authority": "request",
    "state": "ok", "next_permitted_unix": null,
    "last_attempt": {"seq": 40, "state": "stored", "kind": null, "ended_unix": 1798000100}}],
 "host": {"name": "shop.example.com", "directory": true,
          "declared": {"issuer": "http-01", "declared_by": "request"},
          "covered": true, "exact": true,
          "served": {"host": "shop.example.com", "source": "stored", "not_after": 1805776000, "sha256": "<64 hex>"}}}
```

- `listeners.tls` is true when the gateway has a TCP TLS listener bound. A catalog exists even when the configuration has no TLS listener at all, so a certificate in the catalog is not yet a certificate anyone can be handed.
- `requests` is the report of D4. `in_force.source` is `file`, `missing` or `none`; its `sha256` is a digest for `file` and null otherwise. `last_read.result` is `accepted`, `missing` or `refused`; its `kind` is null unless refused and then one of `io`, `not_regular`, `too_large`, `parse`, `version`; its `sha256` is a digest for `parse` and `version` and null in every other case.
- `issuer.attempt_seq` counts every attempt the issuer has started in this process, for any name. `account` and `first_issue` are the two shared states of D6.
- `certificates` is the catalog: every `[[cert]]` entry (`source: "cert"`), every stored bundle (`stored`), the previous combined certificate (`combined`) and the static one (`static`). `host` is the name the catalog looks the entry up by: the configured host of a `[[cert]]` block, or the stored name; it is null for the last two. It is separate from `names`, the names in the certificate, because a block's host can be covered by a wildcard name and equal none of them. `names` holds at most 100 names, and `more_names` says that the certificate has more. `authority` and `produced_by` are the two records of D3 and are null for entries that are not stored. No key material and no file path is in the answer.
- `selected` answers the question a list cannot answer from dates: when a block and a stored bundle exist for one host, which one would the listener hand out. It is true for the entry that the listener's selection returns for that entry's own `host`, computed by the same selection function on the same snapshot; false for an entry with a host that the selection passes over; null for the two entries without a host. At most one entry per host is selected. It does not depend on whether a listener is bound; `listeners.tls` says that.
- `wanted` has one entry for each name the configuration declares or reserves and each requested name, with the issuer's word on it: `ok`, `due`, `running`, `waiting`, `deferred` (no place of the allowance), `held`, `blocked`, `transfer_pending`, `zone_not_visible`, `no_token`, `local_retry`, `reserved`, `manual`. `authority` is the record as the issuer last read it, and for `transfer_pending` it differs from the word of the declaration beside it. A name whose turn is running has an entry with the state `running` until that turn ends, also when the name has left every rule meanwhile; D4 reads the completion of a withdrawal from that. `last_attempt` is in memory and is null after a restart; `seq` is the value `attempt_seq` had when that attempt started. Its `state` is `running`, `stored`, `failed` or `superseded`. A turn that ended before an attempt existed (D6) is reported here as `failed` with its kind and a null `seq`. `next_permitted_unix` is the name's eligibility time, from the attempt record on disk or the local retry time.
- `host` is present when the request named one. `served` is what the TLS listener would select for that server name, computed by the same selection function on the same snapshot. It is null when the selection yields no certificate at all, or when `listeners.tls` is false; `covered` and `exact` are then false. `covered` is also false when the selection yields only the default certificate. `exact` is true when the certificate was selected as an exact `[[cert]]` or an exact stored name. `directory` is true when the directory of that name exists in the store at the moment of the answer, with or without a bundle in it. The gateway looks at the file system for it, for the one host the request names, and takes no lock. It is a third instant, the answer's own, and only admission reads it (D7, "Admission of a new name"). It is how the controller sees a directory that holds no certificate, which `certificates` cannot show.
- When the request names a host, `certificates` and `wanted` hold only the entries for that host. Without a host the answer is the whole catalog; at the file's limit of 1,000 names that is under 2 MiB, inside the socket's limit of 8 MiB.

**When a stored certificate appears.** A certificate the issuer stores is in the first answer whose catalog snapshot was taken after the publisher swapped the catalog, without a reload. The issuer part of an answer can say `stored` slightly earlier.

**No message text crosses the socket.** The CA's text for a failed HTTP-01 validation quotes what the tenant's own server answered. So a failure is one word, and the full message stays in the gateway's journal, where it is logged today.

- A failed attempt has `kind`: `validation`, `rate_limited`, `rejected_name` (the CA refuses the name, a CAA refusal included), `ca_error`, `ca_unreachable`, `timeout` (the five-minute limit), `dns` (Cloudflare or the zone; DNS-01 only), `store` (the certificate was not acceptable or could not be written, or the lock could not be taken), `internal`.
- A waiting account has `kind`: `rate_limited`, `ca_error`, `ca_unreachable`, `timeout`, `internal`.
- The only free text in the answer is `issuer_dn`, the name of the CA taken from the certificate, cut to 255 bytes with every byte outside printable ASCII replaced.

**The answer is used whole or not at all.** `Serving.ask/2` answers the questions only when all of this holds, and returns `:unavailable` otherwise, logging a word for the failed check and never bytes of the reply:

- `v` is 1, there is no `error` member, and `instance` is 32 lowercase hex characters.
- `listeners.tls` and `listeners.quic` are booleans; `selected` is a boolean or null; `more_names`, `covered`, `exact` and `directory` are booleans.
- Every count, attempt number and time is an integer from 0 to 2^63 − 1, or null where the list above allows it; a `last_attempt` with a null `seq` has the state `failed`.
- Every digest and fingerprint is 64 lowercase hex characters, or null where allowed.
- Every word (`source`, `authority`, `produced_by`, `issuer`, `declared_by`, each `state`, each `kind`, each `result`) is one of the words listed in this section; `produced_by` may also be `unknown` or the reserved `adopted`.
- Every `host`, `name` and entry of `names` is at most 253 bytes of lowercase letters, digits, hyphens and dots, with an optional leading `*.`.
- `names` has at most 100 entries; `certificates` at most 4,096; `wanted` at most 2,048.
- `issuer_dn` is at most 255 bytes of printable ASCII.
- At most one entry per `host` has `selected` true.
- When the request named a host, `host.name` equals it, and `covered` and `exact` are false whenever `served` is null or `listeners.tls` is false.

**What "no answer" means here.** `Serving.ask/2` gives the answers to the questions, or says the entry is absent, or that the answer is unavailable, or that the gateway does not have the operation (`bad_request`). The last three are told apart in the log and in `CertRequests`' status. For what the controller says about a certificate they have the same effect, because there is nothing to fall back to: a request that was admitted returns `pending`, a name that is not yet in the file is not admitted (step 3), and no positive statement is made. One decision does tell them apart: `bad_request` from the checked peer is evidence for a withdrawal (D4), and the other two are not.

### What existing callers see

Review round 2 found revision 3 wrong about the two formats the API uses today. They are different, and both stay.

- **`POST /api/certs/issue`** answers with `fqdn`, `status` and `not_after`, no PEM. `not_after` is an **ISO 8601** string in UTC, as today (`lib/mjolnir/api/certs.ex`, `read_not_after/1`: unix seconds through `DateTime.to_iso8601/1`, for example `2027-03-20T12:00:00Z`), or null. The request path formats the gateway's `not_after` with the same two calls. The deployed `mj cert issue` accepts any 2xx status and prints `status` and `not_after`, so a 202 prints `pending` and exits zero. 409 and 503 reach it as an error message with the body, like any refusal today.
- **`GET /api/certs`** answers `{"certs": [{"host", "not_after", "issuer", "sans"}]}`. `not_after` is the **text OpenSSL prints** for `notAfter` (for example `Mar 20 12:00:00 2027 GMT`, with a single-digit day padded by a space: `Mar  5 12:00:00 2027 GMT`), `issuer` is a string, and `sans` is an **array of strings** (`lib/mjolnir/gateway/certs.ex`, `default_cert_info/1`). The deployed client's `CertSummary` parses exactly that.
  - Every host that has a `[[cert]]` block is listed by today's code from the block, unchanged.
  - For each name on the allow-list that has no block and has a stored entry in the gateway's answer, one entry is added: `host` the name, `sans` the entry's `names`, `not_after` formatted from the entry's unix time into the OpenSSL text above, `issuer` the entry's `issuer_dn`. The `issuer` string of such an entry is the gateway's rendering of the CA's name and is not promised to match OpenSSL's spacing byte for byte; it is a display string in both cases.
  - So each host appears once, and the rule is deterministic: the block when there is one, otherwise the stored entry. The list is an inventory of what is installed, as it is today. What is *served* for a host is `cert_present` and `cert_state`, which come from the listener's selection. A list built wholly from the gateway, which `add-certificate-handover` needs, has `selected` to choose between two entries of one host.
  - The filter is the one in force today, applied to `host`.
  - When the allow-list is not empty and the gateway gives no answer, the list is still 200 with today's entries, and the body has `"partial": true` beside `certs`, so the absence of a proof name is not read as "no certificate". Clients that do not know the field ignore it.
- **`cert_present`** stays a boolean wherever it is a boolean today (the answer to setting a domain, and the status of an app that has a custom domain; it stays null for an app without one). For a name on the allow-list it is true only on positive evidence: an answer that shows the host covered by a usable certificate with the TLS listener bound. It is false in every other case, including when the gateway gave no answer. Beside it, for a name on the allow-list only, a new field `cert_state` is `served`, `absent` or `unknown`. A client that does not know the field ignores it.

## D8. What the offline loader reports

**`config check --json`** stays strict, keeps `version: 1`, and gains two keys, which the deployed controller ignores:

```json
"http01": true,
"certificates": [
  {"name": "zine.identikey.io", "issuer": "manual", "declared_by": "cert", "apex": "identikey.io", "reason": null, "requested": false},
  {"name": "alice.vm.worldtree.network", "issuer": null, "declared_by": "domain", "apex": "vm.worldtree.network", "reason": "not_in_pin", "requested": false}]
```

`http01` is true when ACME is enabled. `certificates` has one row for every name the base configuration declares or reserves and for every requested name. `declared_by` is `pin`, `cert`, `domain` or `request`. A reserved name has `issuer: null` and a `reason`: `not_in_pin`, `certificates_none` or `wildcard_needs_dns01`. `apex` is the `[[domain]]` that decided under the tie rule of D2. A requested name that a base declaration outranks appears once, under the base declaration, with `requested: true`. `names` keeps its meaning: the DNS-01 list. `--requests FILE` substitutes a candidate requests file, as `--replace` does for a drop-in.

**`config classify --json <host>`** uses the tolerant loader `config classify` already uses, and prints one object instead of one word:

```json
{"version": 1, "host": "shop.example.com", "class": "reject", "http01": true,
 "declared": {"issuer": "http-01", "declared_by": "request", "apex": null, "reason": null}}
```

`declared` is null for an undeclared name. A missing base file gives `class: "reject"`, `http01: false` and `declared: null`. Without `--json` the command prints the one word it prints today. `--requests FILE` works as above.

## D9. The allow-list: which names use the store

The controller has one new setting, `MJOLNIR_CERT_STORE_NAMES` (application key `:cert_store_names`). Its value is a list of exact hostnames separated by commas or whitespace. Unset or empty means the empty list, which is the default everywhere.

- Each entry is normalized the way the API normalizes a name (trim, strip one trailing dot, downcase) and must then be a canonical hostname as the requests file defines one: no wildcard and no pattern. An entry that is not is ignored and logged as an error at start. A mistake in the setting can therefore only make the list shorter, which sends a name down the old path.
- At most 16 entries count; further ones are ignored and logged as an error. The list is for proof names, not for a rollout by pattern.
- It is read when the controller starts. Changing it means editing `/etc/mjolnir/env` and restarting the controller (about four seconds; VMs keep running). Because the file and the running process can differ, the process says what it holds: `CertRequests.status/0` returns the list in force, and one log line at start names it.

**The proof phase** (`steer.md`, point 23). The allow-list has one use: an operator-run trial of the new path on production. The trial has at most 16 names in total for the life of this change, and the operator chooses each of them as a name that has never had a certificate on the old path. What this change claims about the new path, that a request is issued, served, renewed and withdrawn with one program ordering for the name at every moment, it claims for that phase: for names entered one at a time by an operator who follows D10. It does not claim it for a time in which any tenant's name may arrive at any moment. General admission is `add-certificate-handover`. The bounds are kept in three places. The list takes at most 16 entries. The controller refuses a seventeenth row and a name with files on the old path (D7, "Admission of a new name"). The total over the life of the change, and that a name is new to certificates, are the operator's, written in the rollout record (D10).

**What it selects.** The allow-list is consulted in exactly three places, and in each it chooses, for one name, between two code paths.

| Surface | Name on the list | Name not on the list |
|---|---|---|
| `POST /api/certs/issue`, after the lookup and its refusals | the request path of D7 | the old path, the code of today, which refuses a claimed name (D1) |
| `cert_present` (and `cert_state`) | the gateway's answer for the host | today's check for a `[[cert]]` block; no `cert_state` |
| `GET /api/certs` | one entry from the store when the host has no block | today's entry from the block |

**What it does not touch.** The nightly renewal (`renew_due/1`) and its call into the old issue do not consult the allow-list. If they did, a block host that someone later put on the list would be refused every night at the head of the queue and stop every renewal behind it, which is `mjolnir-l2g1` made permanent. The timer renews every `[[cert]]` block as today, whatever the list says. What the old path does consult is the set of claimed names (D1), which is a different thing: a name is on the list because the operator wrote it in an environment file, and it is claimed because a request for it exists, or, while a fault of the requests file lasts, because it is fault-only (amend 8, third text; D4, "A requests file that goes away"): then a listed name without a request is refused on the old path as well, and the renewal leaves its block out, until the fault ends.

**With the list empty and no requests file, the controller behaves as before this change on all three surfaces**, which means, exactly, while the published value is `dormant` (D4; amend 8, second text): the same code runs, no socket is read for certificates, no requests file is created, and `CertRequests` is dormant. The tests pin that with response bodies recorded from the code before this change (TC33). Review round 3 found the same sentence without its second condition too broad, and it was: with the list empty and a requests file left from a proof, the API answers as before for every name that is not claimed, the claimed names are refused on the old path (D1), and `CertRequests` stays active and keeps reconciling, with its socket reads and its reloads, until the last request is withdrawn and the file is removed (D10).

**The list gates admission and reads. It does not gate renewal, and it does not choose the issuer of a name that is claimed.** The gateway does not know the list. A name that was requested stays in the requests file and is renewed by the gateway for as long as its request is in force, whether or not the name is still on the list, and the old path refuses it for exactly as long (D1). Taking a proof name out is therefore its own step, the withdrawal of D4 and D10. This is a choice: a name that is being served should not lose its renewer because a line in an environment file was shortened.

*Rejected: the controller prunes the requests file to the allow-list at start.* Emptying the list would then be a complete off switch in one step. It would also turn a lost or mistyped line into the silent end of a renewal, and "nothing withdraws a request automatically" is the rule D11 states for every other case.

*Rejected: a pattern or a suffix on the list.* A pattern admits names nobody looked at. The orchestrator's decision is that the operator names each proof name.

*Rejected: consulting the list inside `Mjolnir.API.Certs.issue/2`.* The timer calls that function; see above. The refusal of D1 in that function is about claimed names and is applied to the renewal where it builds its list, so it cannot become the head of the queue.

*Rejected: switching `GET /api/certs` and `cert_present` to the gateway for every name now.* It would make every existing answer depend on a socket that is new, for names whose certificates this change does not touch.

## D10. Rollout and rollback of this change

Nothing here adopts, freezes, retires or deletes anything. The steps add a gateway binary, a controller release with an empty allow-list, and then one proof name at a time.

### Steps

| Step | Change | Check before going on | Undo |
|---|---|---|---|
| A0 | Save the gateway binary and the controller release that are running, and the hash of `gateway.toml`. Record the SHA-256 of the saved gateway binary. Record, for each of the six DNS-01 names and each `[[cert]]` host, the fingerprint and expiry served at the origin with that server name | | nothing changed |
| A1 | Deploy the gateway, configuration unchanged | `config check --json` gives the same `names` as before (the six); every `[[cert]]` host is `manual`; every fingerprint of A0 is served; the journal shows no order that the previous binary would not have made | restore the binary (see below) |
| A2 | Deploy the controller with the allow-list unset | `CertRequests.status/0` reports an empty list and `dormant`; no `cert-requests.json` exists; `GET /api/certs` equals the answer recorded before; the nightly timer's next run renews or reports "none due" as before | activate the saved release |
| A3 | Proof. The operator chooses a name that is an app's custom domain or a live site alias, has never had a certificate on the old path (no `[[cert]]` block, and no directory at its slug under `/etc/mjolnir/certs` or under `issued`), is not yielded by the base configuration, and resolves to this host; enters it in the rollout record with an owner and a review date (below); puts it on the allow-list; restarts the controller; checks that no one-shot of the old path is running (`pgrep -f 'mjolnir-gateway cert issue'` prints nothing); then issues it through the API. The first such request is a real order with Let's Encrypt production and counts against its limits | `status/0` names it; the call returns `installed`; a handshake at the origin with that server name returns a certificate for exactly that name; the hash of `gateway.toml` is the one of A0; `cert authority show` prints `request`; `status/0` reports the list acknowledged | the withdrawal below |
| A4 | Renewal. The proof name's certificate enters its renewal lead and the gateway renews it with no API call and no timer | a new fingerprint at the origin with a later expiry; only files under `acme/names/<name>/` and `acme/account.json` changed | |
| A5 | Withdrawal of one proof name, at least once, as a test of the way out | `withdraw/1` returns `complete`; the gateway reports the name as undeclared; the stored certificate is still served; no further order for it | none is needed; to request the name again its directory is removed first (below) |

**Acceptance does not wait for A4 on production.** With Let's Encrypt's ninety days and the default lead of thirty, a proof certificate is due sixty days after it was issued. The orchestrator decided that a renewal against the stand-in CA is enough for this change (`steer.md`, point 15): the tests and rehearsal step 1 show it. A4 is observed on production when it comes and is recorded then; it does not hold up this change, and what production evidence `add-certificate-handover` needs is decided when that change is prepared. The contract does not raise `[acme].renew_before_secs` (texts, 2026-12-30; bead mjolnir-08hs.23) to bring it forward, since that setting is one for the whole gateway and would make the six DNS-01 names due as well.

### The rollout record

The rollout record is the file `rollout.md` in this change's directory, begun at A0 with what A0 saves. From A3 on it has one row for each proof name: the name, its binding, **an owner** (a person), the date it was issued, and **a review date**, at most thirty days ahead and renewed at each review. A request persists by design: nothing withdraws it when its binding goes away, the gateway keeps retrying or renewing it, and after a rollback to the saved gateway binary it stops renewing and needs a decision before its certificate ends. So at each review the owner checks that the binding still exists, what `status/0` says about the name (acknowledged, not outranked, not being withdrawn), the expiry of the certificate, and which gateway binary is running, and either sets the next date or withdraws the name.

A row is kept from the name's admission until its withdrawal is complete **and its directory is removed from the store**, also when the name has left the allow-list meanwhile (`steer.md`, point 27). The list says which names may be admitted; the record says which names are outstanding, and a name off the list keeps its owner and its review date. Rows are numbered and a number is not used twice, so the record also shows the total of the proof phase, which ends at sixteen. Before every change of the allow-list the operator compares the record with the claimed names `status/0` reports. The first request of A3 is a real order with Let's Encrypt production and counts against its limits, and the record notes it. The record moves to the runbook when the change is folded.

### Taking a proof name out

`Mjolnir.Gateway.CertRequests.withdraw/1`, by `rpc`, moves the name to `withdrawing` and reconciles, and the withdrawal is complete when the gateway's answer gives the evidence of D4 and the final write is durable. From the hand-over of the new list the name is undeclared, unless the base configuration declares it ("A held name", below): the gateway orders nothing for it, its bundle and its authority record stay in the store, and its certificate is served for as long as the ordinary selection picks it, which ends when it becomes unusable. Then the name falls back to a covering wildcard or the default certificate, as any name without a certificate of its own.

Until `withdraw/1` returns `complete`, or `status/0`, readable and resolved, lists the name neither as requested, as being withdrawn nor as claimed, none of the next steps may be taken, and the controller refuses the first and the last by itself (D1, D4).

**A held name (amend 7, 2026-12-30).** `withdraw/1` returns `base_held` when the request is gone and the running gateway reports an automatic owner for the name, and `pending` while a turn is running for it. That is the fail-safe of D4, and it is ended before anything else is done with the name. Every automatic owner is removed in `gateway.toml`, under the controller's lock ("An owner is removed under the controller's lock", below). A pin entry is deleted, that one entry and never the pin, and `mjolnir-gateway config check --json` is read again, because an apex beneath it may declare the name by rule 3. An apex that yields the name is set to `none` by the same function, after the operator has checked what that does to the apex's other names (closing edit, 2026-12-30). Only a route or alias in the base file can make an apex yield a name, and no call of the controller withdraws such a declaration. If the apex's other names need their issuer, the hold is kept, and the selective edit of the base file is made by the stopped-controller procedure. A shell edit beside a live installer is never used. A `[[cert]]` block ends an apex's ownership and not the pin's. Then the gateway is restarted on the final files. Then `status/0` is read until it is resolved and lists the name neither as requested, as being withdrawn nor as claimed, which says that the running gateway showed no automatic owner and no turn for it and that the final write is durable. Only then is the name issued on the old path.

- *Back on the old path.* First check the name against the old path's two destinations, which are named by a slug and not by the name: `/etc/mjolnir/certs/<slug>/` and the one-shot's output directory `<issued>/<slug>/`. The slug lowercases the name and joins runs of hyphens, so two names can share one (`mjolnir-v8g6`); if a directory with the name's slug exists for another host in either place, the name does not go back to the old path. Then issue it through the API. The name need not leave the allow-list for the withdrawal, but it must leave it for this step: for a name on the list the call takes the request path. The old path installs a `[[cert]]` block. The block is selected ahead of the stored bundle while it is usable, the timer renews it, and the bundle in the store stays behind it, unused and not renewed.
- *No certificate.* Leave it. The stored certificate is served until it ends, and the name cannot be requested again while its directory is there (D7).
- *Removing the directory.* The directory `acme/names/<name>/` is removed by hand, as the gateway's user, followed by `systemctl reload mjolnir-gateway`, and only when all of this holds: `status/0` is resolved and lists the name neither as requested, as being withdrawn nor as claimed; `mjolnir-gateway config check --json` shows the name as undeclared, so no issuer of the base configuration owns the directory (a name whose request was outranked is declared there, and its directory is not removed); and the operator has read the attempt record in it. The removal takes the certificate out of service at the reload. It also erases the attempt record, and with it the wait of a failed attempt: when that wait has not passed, the name is not requested again before it has. Because a name with a directory is refused admission (D7), no turn can start for the name between the check and the removal. The name's row in the rollout record is closed when the directory is gone.
- *On the store again.* After its directory was removed and the gateway reloaded, the name is a new name: issue it through the API while it is on the allow-list. Before that the call answers `409 name_has_stored_directory`, where it reaches admission.

**Removing a name from the allow-list without withdrawing it** is allowed and moves nothing. The gateway keeps serving and renewing the certificate. The API, which now answers for that name from today's code, shows `cert_present` false and does not list it, and refuses to issue it with `409 name_has_certificate_request` (D1). `CertRequests.status/0` still counts the request.

**After the last proof name is withdrawn** the file holds no name and the process still observes, which costs one question every 60 seconds. It can be left so. To make the controller dormant again the file has to be removed, and that is an edit by hand: it follows the by-hand procedure below (the controller stopped, the file removed, the gateway restarted), and the controller is then started with the allow-list empty.

### Rollback, and what happens to a proof name's stored certificate

**Under a sticky reason the controller is not restarted (amend 8, second text, 2026-12-30).** Before any row of the table below, before step 1 of the rollback, and before any other restart of the controller, a change of the allow-list and a deploy included, the operator reads the published value (`CertRequests.unresolved/0`, by `rpc`). While it is `unreadable` or `lost` (D4, "A requests file that goes away"), no ordinary restart is made. A restart gives a new virtual machine with no value from before: on an absent path it is `dormant` or resolved with no claim, it can issue a name the gateway still orders, and step 3a can then read zero claims that prove nothing. The by-hand procedure below is run instead, from its step 1, and it is complete, with the gateway's hand-over line read, before any controller is started and before any old caller is enabled. The start that ends it takes the place of the restart of step 1, with the allow-list as that step wants it. Nothing enforces this rule. A restart made against it is an incident and not a rollback: each name of the rollout record is entered as an accepted overlap, the by-hand procedure is then run all the same, to end it, and what the operator checks afterwards is what "A switch made under a live claim" lists. The recovery of "If the gateway of this change cannot start" is a different case and is not changed.

| Rollback | Old path | A proof name's stored certificate | A proof name's renewal | To take the name out |
|---|---|---|---|---|
| Empty the allow-list and restart the controller | used again for every API call once the published value is resolved (D4), and it refuses each proof name while its request stands (D1); the 27 blocks and their timer as before | served | continues: the request is still in the file, and `CertRequests` stays active and keeps it acknowledged | `withdraw/1`, to completion |
| Activate the saved controller release | the saved release has no refusal and knows neither the setting nor the file; see the procedure below | served | continues unless withdrawn first: the gateway keeps the list it reads at start and on reload | before the activation, `withdraw/1` to completion for every claimed name, in the order below; afterwards, by hand (below) |
| Restore the saved gateway binary, controller kept | refuses each proof name while its request stands | served: the previous binary serves every single-name bundle in the store while ACME is on, and ignores `authority`, `provenance.json`, `store.lock` and the requests file | **stops.** The previous binary orders the pin and nothing else. The certificate is served until it becomes unusable, at most ninety days after it was issued | zero claims first (below, "Zero claims before the saved gateway and before the saved release"); with zero claims there is no name left to take out |
| Restore both | as the second row | as in the row above | stops, as above | withdraw every claimed name first, in the order below, while the gateway of this change is installed, through step 3a; then restore the saved gateway; then step 3b, the saved release (below, "The gateway goes back last") |

With the saved gateway binary and the new controller, a call for a name on the allow-list answers `503 certificate_requests_unsupported` and writes nothing, and `cert_state` is `unknown`; every name that is not claimed is on the old path and is not affected, the published value being resolved.

**The rollback to the saved controller release, in order.** The saved release cannot know the requests file, so exclusion has to be established before it runs.

1. Empty the allow-list and restart the new controller, unless the published value has a sticky reason: then the paragraph above the table applies, and this restart is the start that ends the by-hand procedure (amend 8, second text). After an ordinary restart with the requests intact the names stay claimed; in the substituted branch the procedure has ended the claims before step 2, which then finds none (third text). From this start no name can be admitted, so a completed withdrawal cannot be followed by a new request for the same name before the saved release runs (review round 4). (Amend 7.) If the base configuration may have gained an owner since the gateway last started, the gateway is restarted before the first withdrawal ("The base configuration is frozen during the proof phase").
2. Call `withdraw/1` for every name `status/0` reports as claimed, requested or being withdrawn, and wait until each is complete. (Amend 7.) A call that returns `base_held` is not complete: the hold is ended as in "A held name", its owner removed under the controller's lock. The targets are read from `status/0` and compared with the rollout record. The allow-list is not the inventory: a name that left it earlier still has its row. The gateway then orders none of them. Their stored certificates are served until they end.
3. In two parts (amend 7). **3a.** Check that `status/0` is resolved and durable and reports no claimed name, held names included. (Amend 8, fourth text.) Where step 1 was the start that ends the by-hand procedure and the whole file was removed, `status/0` reports `dormant` with no claim instead, and that is accepted on the evidence of that procedure, its hand-over line read before the start, and not on the report alone. **3b.** Activate the saved release, and with it its API and its nightly timer. The new controller refuses a name through its durable release and no longer: once a name is released, this controller's own old path can issue it, also before 3b.
4. For each name that should have a certificate again, check the slug as above and issue it on the old path.

If the new controller cannot run, which may be the reason for the rollback, withdraw by hand. This is the one edit of the requests file by hand that this contract covers (D4). It is run while the gateway of this change is installed, because its last step reads a line that only that gateway writes (below, "The gateway goes back last"). It has four steps, in this order.

1. Stop the controller, or make sure it is not running, and do not start it before step 4 is done. A running `CertRequests` would write a removed file again (D4), except under a sticky reason, where it writes nothing; the stop is required in both cases (amend 8, fourth text).
2. As root, remove the rows from `cert-requests.json`, or remove the file. Make the change durable: `sync -f /etc/mjolnir/cert-requests.json` after an edit, and `sync -f /etc/mjolnir` in either case.
3. `systemctl restart mjolnir-gateway`. A restart, not a reload. Open connections are dropped and the proxy is away for the seconds of a start, which is the price of this path.
4. Read the journal of the new process. Its first hand-over line (task G2) names the source of the requests list in force, its digest and its count. The evidence is that line with the digest of the file as it is now (`sha256sum`), or with the source `missing` when the file was removed.

Only then is a controller started, the saved one or this one, and only then is a name issued on the old path. (Amend 7.) In step 2, before the restart, every row of the rollout record, open or closed, is also compared with `mjolnir-gateway config check --json` for the files as they then are, and an automatic owner of a proof name is removed. After the restart the files on disk are what the gateway read, so here, and only here, the check on disk is the evidence. (Amend 8, 2026-12-30.) This procedure is also the only way out of a value that is `unreadable` or `lost` (D4, "A requests file that goes away"): the controller it starts in the end is a new one, with no value from before.

**The base configuration is frozen during the proof phase (amend 7, 2026-12-30).** While any name is requested, being withdrawn or held, `gateway.toml` is not edited by hand, the six-name pin stays as it is, and no route or alias is published that makes an apex yield a proof name. One edit is permitted: one that removes an automatic owner of a name, made under the controller's lock (below) and followed by a restart of the gateway. The clear answer of D4 rests on this rule: with it, every load of the gateway finds the same owners for the proof names, or fewer. Nothing enforces the rule. `base_held` catches a breach that the running gateway has loaded, and nothing catches one that is still on its way. The same rule keeps the non-goal of D1 from arising: with no name claimed either, no edit during this change gives an automatic owner to a name the old path can order, which is a name `POST /api/certs/issue` resolves or one that has a `[[cert]]` block, and that includes a pin entry for a host with a block. The pin itself is kept: without it the saved gateway computes DNS-01 names of its own, also under an apex set to `none` and beside a block.

*If the rule was broken.* After an edit that may have added or restored an owner (an apex's `certificates` key, a route or alias that changes what an apex yields, a change of the pin, the removal of a block or of a `none` that masked an apex), or when that is not known, the gateway is restarted on the unchanged final files and the first hand-over line of the new invocation is read, before `withdraw/1` is called for any name, in a rollback too (TR12). A load reads the base file before the requests file, so without the restart a load that read the old base can hand over the withdrawal's bytes with a clear row while the load that read the new owner waits behind it. `status/0` listing a name as outranked is no witness: a name reserved by an apex set to `none` is listed the same before and after that apex becomes `http-01`. `base_held` (D4) is the fail-safe for an owner that arose all the same.

**An owner is removed under the controller's lock (amend 7, fifth text, 2026-12-30).** Every certificate install of the controller, an ordinary renewal of an unrelated host included, reads the whole of `gateway.toml`, edits its copy and replaces the file, inside `Mjolnir.Gateway.BaseFile.transact/1`, a lock that exists only between processes of the controller node. An edit from a shell is outside it. Review `advise-10` gave the sequence: an install reads the file with P's pin entry and pauses; the operator deletes the entry and restarts the gateway; the gateway shows P clear and the controller releases P durably; the install resumes, writes its copy, and the entry is back, with no claim left to refuse anything. A restart of the gateway discards the gateway's pending loads. It cannot discard a pending write of the controller. So, with a controller running, the whole owner-removing edit, from the read of the current file to its replacement, is made under that lock on the running controller node: every earlier installer finishes first, and every later one reads the removal.

*How.* The release as built gives the operator no sound way to do that. `transact/1` can be reached through the release's `rpc`, but the validation and the placement of the file that the installers use are private to `Mjolnir.Gateway.Certs`, so an edit written by hand inside the lock would replace the file unchecked; `remove_acme_pin/2` drops the whole pin, which is never wanted here; and a lock taken only around a rename leaves the race. Task C13 adds the one function, and the operator calls it once for each owner: `P=$(systemctl show mjolnir -p MainPID --value); env $(tr '\0' '\n' < /proc/$P/environ | grep -E '^RELEASE_(NODE|COOKIE|DISTRIBUTION)=') /opt/mjolnir/_build/prod/rel/mjolnir/bin/mjolnir rpc 'IO.inspect(Mjolnir.Gateway.Certs.remove_automatic_owner("<name>", :pin))'`, or with `{:apex, "<suffix>"}` in place of `:pin`. (texts, 2026-12-30; bead mjolnir-08hs.23: every `rpc` of this design needs these three variables of the running unit; typed plainly as root it answers `:noconnection`.) `:pin` takes that one name out of `[acme].domains` and leaves every other entry, their order and the key, and refuses to remove the last entry. `{:apex, suffix}` sets that apex's `certificates` to `none`. Every other byte of the file, changes of other writers included, is kept. The result is validated as `remove_acme_pin/2` validates before it replaces the file, and `{:ok, :absent}` means that nothing was written. (Closing edit.) The name is one exact hostname: a covering wildcard entry is never removed, and duplicate entries for the name are refused with the file unchanged. (texts, 2026-12-30; bead mjolnir-08hs.23) The refusals, each `{:error, reason}` with the file unchanged: `:not_a_hostname`, the name is no exact hostname, a wildcard for example; `:unknown_owner`, the owner is neither `:pin` nor `{:apex, suffix}`; `:unrelated_suffix`, the suffix does not cover the name; `:no_such_apex`, it covers the name and no `[[domain]]` has it; `:last_pin_entry`; `:ambiguous_duplicates`; `:unsupported_syntax`, the file does not parse or is spelled in a way the editor does not handle; and the error of the validation or of the file system. A route or alias of the base file that makes an apex yield the name is not edited while a controller runs: the deciding apex is set to `none`, or the hold is kept for the stopped-controller procedure ("A held name"). Removing a `[[cert]]` block is no part of this: it clears no automatic owner and can expose an apex beneath it. After the call the operator reads `mjolnir-gateway config check --json` for the owners that are left, restarts the gateway, and verifies the durable release, as before. This is how every owner-removing edit of this section is made while a controller runs: in "A held name", as the one permitted edit of the frozen base configuration, in step 2 of the rollback, and after a switch under a live claim once a controller of this change runs again. With the controller stopped, as in the by-hand procedure, there is no installer and the file is edited directly. The saved release does not have the function, so an owner is removed before step 3b.

**Zero claims before the saved gateway and before the saved release (amend 7, 2026-12-30).** The saved release has no refusal. A checked `bad_request` of the saved gateway lets the controller release every name in `withdrawing` at its next observation, with no call of the operator (D4). Neither can keep a name from the old path, and an instruction not to issue stops no authorized caller. So there is one safe procedure for installing the saved gateway and for activating the saved release: the rollback above through step 3a, zero claims, first. A held name is ended first ("A held name"). Where the controller cannot run, zero claims are reached by the by-hand procedure above.

*A switch made under a live claim*, for whatever reason, is an incident, and each name that was claimed at the switch is entered in the rollout record as an accepted overlap. Nothing bounds the orders in that state: the gateway that runs orders the name whenever its declaration says so, and the old path orders it at every authorized call, and at night once it has a block. Afterwards, with the gateway of this change restarted on the final files, the operator checks for each such name: that `config check --json` shows no automatic owner, and none beneath a pin entry that was removed; that the journal shows no order for it since that restart; that `status/0` is resolved and lists the name neither as requested, as being withdrawn nor as claimed; which certificate the origin serves, by fingerprint, which proves the selection and nothing more; and the expiry of every certificate whose renewal may have been missed. The row is then marked as checked. It stays in the rollout record, with the incident, through the removal of the name's directory in the store and after it.

**Why a restart.** With a reload, a load that began before the edit can still be on its way: it has read the earlier bytes and hands them over after the operator has looked. Review round 4 gave such a sequence for a file that is edited more than once. The gateway holds W, in which N is being withdrawn. B, which requests N, is put back by hand, and a reload reads B and pauses. W is restored byte for byte. The gateway still reports W, the controller finds its own bytes unchanged and reports the withdrawal complete, and the load of B is handed over afterwards. A restart ends every load of the old process, and every turn with it: an order that was open is abandoned and its certificate is not stored. The new process reads the file once at its start, as it is then, and each later load reads it as it is then. So after step 3 no load exists that read bytes from before step 2, whatever the file held earlier and however often it was edited before the restart, and no wait for a running turn is needed. The review's sequence cannot occur in this procedure. It needs a load that survives the last edit, and none does. It also needs an observer that takes equal bytes for an unchanged file, and the controller is not running. When the controller is started later, it reads the file as the procedure left it, and every load of the gateway since the restart read those same bytes, so an agreement it then sees is sound in the sense of D4. This holds while the file is not edited again after the restart. A further edit is a further run of the whole procedure.

**If neither is done, duplicate orders for at most 16 names are accepted** (`steer.md`, point 18), and this is what they are. (Amend 7.) A switch made under a live claim is this case too ("Zero claims before the saved gateway and before the saved release"). Sixteen is the number of rows the file can hold (D7), whatever the allow-list was; it bounds the names and not the orders. The saved release issues a claimed name on the old path every time it is asked, with no limit of its own on how often, or renews it on a night on which its block is due and is the one the renewal selects, while the gateway may renew the same name from the requests file. The two orders come from two ACME accounts, and only the CA's limits bound the old path's. The gateway orders a name once in a renewal period when the order succeeds, and after a failure again after one hour, then two, then four, doubling until it is one a day. Both certificates are valid for the name. An exact `[[cert]]` block wins the selection while it is usable (D2, D7), and from the hand-over of the reload that installed it the name is `manual` and the gateway orders it no more, unless the pin lists the name: the pin comes first, the name is then not `manual`, and a block ends nothing while the pin entry stands. If that reload is refused or never happens, the stored certificate goes on being served and renewed. To detect which holds, the files on disk and the journal's hand-over line are not enough. `mjolnir-gateway config check --json` shows the name as `manual` for the files as they are, with `requested` true while its row is in `names` and false for a name that is being withdrawn or held, but a load that was built before the install can be handed over after it with the same requests digest, and the install's own reload can then fail (review round 4). The evidence is what the running gateway serves: a handshake at the origin with that server name returns the certificate of the block's file, compared by fingerprint, which proves the selection, and the journal shows no order for the name after it; the declaration in the running gateway is checked as well (amend 7). To end the state: withdraw by hand as above. When the new controller is activated again later, `status/0` lists as outranked those of them that still have a row in `names` (after the by-hand removal there is no row, and nothing is listed), the old renewal leaves them out, and the operator withdraws each request or removes each block (D1).

**The gateway goes back last** (`steer.md`, point 31). The evidence that a claim has ended comes from the gateway of this change: the agreement and the running entry of D4 for `withdraw/1`, and the hand-over line of task G2 for the by-hand procedure. The saved gateway binary gives one piece of evidence, its `bad_request` to a controller that is running (D4). It logs no hand-over line and has no requests list to report, and a binary from before the socket answers nothing at all. So whenever a rollback includes the gateway, the withdrawals, and the by-hand procedure where the controller cannot run, are completed and verified while the gateway of this change is still installed, and only then is the saved gateway installed. For "restore both" the order is: steps 1 to 3a above, or the by-hand procedure through its step 4; then the saved gateway; then step 3b, the saved controller release.

*If the saved gateway was installed first.* With the new controller running, a withdrawal completes on that binary's `bad_request`, by itself and whatever the base configuration declares; with a claim outstanding that is the incident described above (amend 7). Without a controller that can run, the by-hand procedure is not run on that binary: its step 4 cannot be done there, and no waiting produces the line. The way back is forward. Install the gateway of this change again, run the procedure in full, and then install the saved gateway.

*If the gateway of this change cannot start.* This is the one case in which neither is possible. (Amend 7.) Where the switch was already made under a claim, what follows is recovery from that incident and not the safe rollback, and the rollout record says so. It is a limit of what the operator can show, and the claim is then ended on four facts that the operator checks, none of which is a report of the gateway, and since amend 7 on a fifth, checked first: no name of the rollout record has an issuer by the pin or by a domain in the final `gateway.toml`, the pin above all, because the saved binary orders what the pin lists. The four: the controller is stopped; the requests file is removed and its directory synced (`sync -f /etc/mjolnir`); the gateway has been restarted since the removal; and the digest of the executable the gateway's process runs (`sha256sum /proc/<pid>/exe`, with the main PID of the unit) equals the digest recorded at A0 for the saved binary. That binary never reads the requests file and orders no requested name, which is known from its source and not from anything it says. The restart is kept, so that no process of a newer binary is left. The allow-list is emptied before a controller of this change is started again, and that controller is dormant from that start. A step further back, beyond the socket, is the procedure of `add-gateway-serving-query`; the same four facts hold there with the digest the operator recorded for that earlier binary before installing it.

**The binary this change restores is the one `add-gateway-serving-query` deployed.** That change lands first, and this one does not edit the unit, so restoring the saved binary is: stop the service, replace the binary, start it. It does not cross the point at which the unit gained its socket. Going further back than that is the procedure of `add-gateway-serving-query`, with its measured order of stop, removal of the socket, restore and start.

### Rehearsal, before A1

In a Mjolnir VM, with the stand-in CA issuing short-lived certificates and the previous gateway binary at hand:

1. The whole of A3 to A5 against the stand-in CA, renewal included, with a second name that is not on the allow-list issued and renewed by the old path.
2. The previous gateway binary started on a state with a requested, renewed and still usable proof name: it serves the proof name's bundle, orders nothing for it, and starts with the requests file, the two records and the lock file present.
3. The saved controller release started beside the new gateway with a requests file present: the old path works and the gateway keeps renewing the requested name.
4. The two ways back to the saved controller release: with the withdrawals first, and without them, with a due proof name, an old-path call for it, and a reload that is delayed and one that is refused.
5. Admission across the switch: a one-shot of the old path that outlives the controller's restart, and the order of the rollback with a request for the name sent at each of its steps.
6. The gateway going back last: the ordinary order for restoring both, and the forward path after the saved gateway was installed too early.
7. (Amend 7.) A held name through the safe order of a rollback, with a caller posting it and the renewal run at every step, and one deliberate overlap (TR11); and the split read of a base edit, settled by a restart before the withdrawal (TR12).

The steps need fixtures of their own and do not run as one sequence; `tasks.md` says which state each starts from (TR1 to TR12).

**There is no Let's Encrypt staging leg** (`steer.md`, point 14). The production gateway answers every request for `/.well-known/acme-challenge/<token>` on port 80 itself, before any routing, with 404 for a token it does not hold (`main.rs`, `try_serve_http01`), and a gateway has one ACME directory. A second gateway in a VM behind it can therefore never receive a challenge, and the production gateway cannot be pointed at staging without moving the six DNS-01 names there as well. Acceptance is the stand-in CA in the tests and the rehearsal, and then a proof name issued by Let's Encrypt production on the production gateway (A3). The first independent check of public routing and of the CA's policy therefore uses one production order; the reviewer's preference for an isolated public staging proof is recorded in the answers below.

## D11. `mjolnir-nq5x` stays separate

`mjolnir-nq5x` (an app owner can bind a hostname nobody entitled them to, and get its certificate) is not fixed here, and on production this change does not widen it: only a name the operator put on the allow-list can enter the requests file, so no tenant can cause a request by themselves.

What the request path does better than the old path, for the names on it:

- A request cannot obtain a certificate for a name the base configuration declares or reserves (D2, enforced in the gateway; the 409 of D7 is only the early answer). On the old path the same call retargets the operator's `[[cert]]` block.
- A requested name cannot replace a certificate held under an operator's authority (D3).
- First certificates for requested names are limited and cannot delay operator names or renewals (D6).

What it changes for the worse, and what `add-certificate-handover` therefore inherits when it opens admission to every name:

- **A failed request persists.** On the old path a failed issue leaves nothing behind. Here the name stays in the file and the gateway tries again after each wait, up to once a day, whether or not the binding still exists, until an operator withdraws it.
- The limit of 1,000 names is global. There is no allocation per owner.
- A requested name whose certificate has expired counts as a renewal (D6) and is attempted ahead of first certificates, once a day at most.

Carried through admission, so the entitlement check has what it needs:

- Every row records the binding kind, the app or site it resolved to, and the caller (D4). `CertRequests.request/2` is the only function through which a name enters the file.
- *Reassignment.* When a name that is already requested is requested again through another binding or by another caller, the row's binding fields are updated to the newer one. The name stays, and nothing is ordered because of it.
- *Withdrawal.* Nothing withdraws a request automatically. `withdraw/1` is an operator rpc.
- *The registry.* Admission reads the registry to find the app that has the domain and never writes it. A row names the app, never a VM, so it holds nothing that a deploy or a domain edit could make stale. This fits the `Registry.set_domain` of `add-gateway-serving-query` unchanged.

## D12. What the next nodes inherit

**`add-certificate-handover` (`mjolnir-08hs.8`).** It inherits everything above as built and proven on proof names, and changes four things this design fixes on purpose: admission opens to every name (the allow-list ends), the two reads come from the gateway for every name (and `partial` gives way to a refusal), the old path and its timer are retired, and the existing blocks are adopted. It adds the provenance word `adopted`, which this change reserves. It also owes a first-issue count that survives a restart, before admission goes beyond proof names (`steer.md`, point 20). What production evidence it needs before it starts is decided when it is prepared, and it is not "wait sixty days" (`steer.md`, point 15).

**`mjolnir-08hs.3` (single issuance state).** It inherits, per name: the authority word, the provenance entries, the bundle, the attempt record, the TXT ids; and for the store: one lock file and the two sections that use it. Every write goes through the store module, `cert authority set` included, so .3 changes one place. Left to .3: one file or SQLite, the single commit point in place of the lock plus rename, merging the records, making the cursor durable, and the crash tests A1, A2, A5, A6. Account persistence is not per-name state: `acme/account.json` is written by the ACME module when the account is opened, and a registered key that was not written is kept in memory and written later. This design recommends that .3 put the account key inside its commit point. The requests file is input written by the controller and is not issuance state.

**`mjolnir-08hs.6` (separate issuer process).** Not decided here, and not closed off. A separate process would need four things that cross in memory today: (1) the wanted list and requests going in, and the per-name and account state coming back for the answers of D7; (2) publication of a stored certificate to the serving process without a reload; (3) the challenge answer and its lifetime; (4) the Cloudflare token, which the serving unit reads today. The store lock already works between processes. Confining the token to the DNS-01 path, as D5 does, moves no credential out of the serving process; that isolation comes only with .6.

## Review questions this design expects

1. The gateway, a public endpoint, parses a file the controller writes from API calls. It is size-limited, count-limited, read with the same name check as the configuration, and can neither stop a start nor a reload (D4). On production only operator-named names reach it (D9).
2. A base reassignment lets one issuer replace a certificate obtained under another authority (D3). Only an operator edit of `gateway.toml` or the operator's own command causes it, the incumbent stays throughout, and the bundle rule (newer, valid, that single name) still holds.
3. A reload waits for an issuer section that is in progress (D3). A section holds only local file work, so the wait is the length of a few syncs; the proxy path does not wait at all.
4. The challenge table answers any token for any Host. So does the webroot today; tokens come from the CA and are not guessable.
5. The query socket gains a second operation (D7). It reads memory only, returns no key and no path, and is behind the same caller check and limits; no message of the CA or of the loader crosses it.
6. Deploying the gateway changes the scheduling of the six production DNS-01 names (D6, "The six production DNS-01 names under this loop": each due name still has one turn in a round and a failure does not block the others; a failed name is retried when its wait ends, a failed zone lookup after ten minutes, and a new token alone no longer ends an account hold). That is the one effect of step A1 on certificates that exist today; the undo is the saved binary.
7. Two issuance paths exist side by side until `add-certificate-handover`. The rules that keep a name on one of them are D1's five, the fifth being the one edit to the old path, and the tests of the old path beside the new one are TC32, TC44 to TC46 and rehearsal steps 1 and 4. With the saved controller release the fifth rule does not exist, and D10 says what replaces it.

## Answers to review rounds 1 to 5

Round 5 is answered first, then round 4, then round 3, then round 2, which decides where the round-1 items now live. Each code citation of the reviews was read again in the working tree, which matches `899b72c6` and `87eec25f` on those paths. Nothing in any review is disputed. Requirement names are those of the deltas under `specs/`; task and test numbers are those of `tasks.md`.

### Amend 7 (2026-12-30): code review round 3, and the reviews of its first three texts

**The seam (gateway code review round 3, item 2; controller code review round 3, item 3).** Both reviews describe one sequence, and both are right. The contract said who excludes the old path while a request exists and never who does while the base configuration orders the name, and the code released the claim on an idle row. D4, "A name the base configuration orders", is the rule. The gateway review's two facts make its clear answer more than a sample: with no base owner left there is no eligible candidate in the acknowledged generation, and a selection made before the hand-over fails the generation check.

**The three reviews of the text (`advise-7`, `advise-8`, `advise-9`).** Each found the rule sound and claim (a) kept, and each sent the text around the rule back. Nothing in them is disputed. What this fourth text does with their items, by the orchestrator's decisions (`steer.md`, points 37 to 39):

- *The rollback* (advise-7 item 1, advise-8 item 1, advise-9 item 1). One safe procedure, zero claims first, for the saved gateway and for the saved release. The route with the controller stopped, and its four conditions for the renewal unit, are deleted. A switch under a live claim is an incident with no bound on the orders. D10, "Zero claims before the saved gateway and before the saved release"; TR11.
- *Edits of the base configuration* (advise-7 items 2 and 5, advise-8 item 2). The base configuration is frozen during the proof phase. The rules edit by edit are deleted; what is left is the restart before a withdrawal when the freeze was broken. D10, "The base configuration is frozen during the proof phase"; TR12.
- *A running row, and one outcome* (advise-7 item 3, advise-8 item 4, advise-9 item 4). D4's table and the delta's list of six: durability owed first, then the checked old peer, then every other failure, then running, held, clear, and the same list again after a turn has ended.
- *Durability, and the start* (advise-7 item 4, advise-8 item 3, advise-9 items 2 and 3). D4, "The final write" and "The value published at start": one value, published before the process starts, in place of the two alternatives of the second text, the refusal that began with the process in the third, and the fallback to the allow-list at a start.
- *The bound of one duplicate order* (advise-7 item 5). Withdrawn. D1 says that nothing bounds the calls.

*The fifth text (`advise-10`; `steer.md`, point 40).* One blocking item: an owner removal from a shell races the controller's installs. D10, "An owner is removed under the controller's lock"; task C13; TC61; TR13. Its "should change" items are taken as additions: TC62 to TC65, the watches under C11 and C12, and the qualified scenarios of the delta. Decisions A to D and the rule are unchanged.

*The closing edit (`advise-11`, which accepts the fifth text).* Its four "should change" items are taken as written: no live withdrawal of a route or alias; C13's matching and bytes; gates that observe real reads and a change of the file (TC61, TR13); and the global `503 certificate_requests_unresolved` before a retained claim (TC45, TC60, TC65, the delta).

*Should change, advise-9.* Taken: the timing of TR11 ("through 3a", refusal through each durable release); the deliberate overlap with the post held before its block is installed; the narrower promises of "Taking a proof name out" (a readable, resolved inventory; an automatic owner, and not any declaration); the fingerprint as proof of selection only; the summaries of D1 and the rollback table scoped to an available, resolved value; the pin kept; the stored-directory refusal scoped to admission; TR12 made deterministic. Dropped with the text they concerned: the corrections to the leg with the controller stopped, and to the sentence about the next night's renewal in it. Nothing was declined.

### Round 5, must fix

**1. The first-certificate guarantee. Withdrawn, as decided (`steer.md`, point 30).** Both traces of the review are right. The promise began anew at the end of a local retry and assumed that a name with a free place has had no turn, while "Rechecks and retries" beside it already said that the name waits for the next round; and with the cursor at the top, the name behind is attempted before the failed name can have its second turn. D6 no longer has the count P, the deadline from an instant t, the order claim, or the restart at the end of a retry. A first certificate has the round's promise: for a list that does not change, a name that is runnable and stays so has its next turn within two rounds, 264 minutes on production, and nothing is said about which first certificate comes first. "Rechecks and retries" was checked against this and needed no change: ten minutes plus two rounds after the failed turn began is the same statement, counted from the turn, and the recheck's one round is the case of a name that has not had a turn in the current round. Two sentences that rested on the withdrawn claims are changed with it: the point in "The pass, and the round inside it" that called every name that becomes runnable during a round a name without a turn in it, and the last line of the scenario "A turn that fails before its attempt does not move the cursor", which asserted an order among first certificates. The cursor stays as the rule of choice, and the row of the table for a lock that is not free stays as it is. TG76 and TG77 are the two traces as clock tests with a fixed list, each asserting "inside two rounds" and no order among first certificates; TG67 now reads the cursor right after the failed start.

**2. Evidence for the by-hand procedure on an older gateway. The order is fixed instead, as decided (`steer.md`, point 31).** D10, "The gateway goes back last": withdrawals, and the by-hand procedure where the controller cannot run, are completed and verified while the gateway of this change is installed, and only then is the saved gateway installed; the row "restore both" of the rollback table has that order. If the saved gateway was installed first, the procedure is not run there: the gateway of this change is installed again and the procedure run in full. The case in which that gateway cannot start is stated as a limit, with four facts the operator checks, the last being the digest of the running executable against the digest A0 now records for the saved binary. The restart is kept in every branch. A checked peer's `bad_request` to a running controller remains evidence, as D4 says. Rehearsal TR10 runs the ordinary order and the forward path, apart from TR8; tasks A0 and A6.

### Round 5, builder must watch

The five items are lines in `tasks.md` marked "Watch R5", under the tasks they concern: items 1 and 2 under G6, item 3 under C1, item 4 under G10 and C2, item 5 under TR8. Three of them point at a sentence that contradicted another, and those sentences are corrected here, one clause each, so that the text and the Watch line agree. Item 1: the rule for a name added during a round said "no other runnable name", under which two added names wait for each other and the round cannot end; D6 and the requirement "The issuer takes work in a stated order" now say a name that was in the list before it, with the order of arrival among added names, and the scenario "Two requests added during one turn" pins it. Item 3: `status/0` was described as returning the number of requests while D10's rollback reads the claimed names from it; D4 now says the names. Item 5: the last sentence of TR8 reported an outranked name after the rows were removed by hand; it is moved to the part of the run before the procedure. The six-minute accounting of item 2 is left to the Watch line: the bounds of "Turns" hold when the issuer dispatches the next turn at once, and the round's bound charges the gap.

### Round 4, what bounds it

The orchestrator did not ask for the four points to be closed in general. It bounded the proof phase (`steer.md`, points 23 to 27), and each answer below is made inside that bound: an operator-run trial of at most 16 names in total, each of them new to certificates on the old path (D9). The review's claim (b), that the path of request, issue, serving, renewal and withdrawal works with one program ordering for a name at every moment, is made for that phase, and D9 and the proposal say so.

### Round 4, must fix

**1. Competing work through the switch and the cleanup. Closed by refusals at admission and by the order of D10.** *Entering.* A name with files on the old path is refused (`409 name_has_old_path_files`). The one-shot creates its output directory before it speaks to the CA and nothing removes it, so a one-shot that outlives the controller's restart refuses its own name; for the moment before that directory exists, A3 has the operator check that no one-shot is running (D7, "Admission of a new name"). *Leaving.* A name that has a directory in the store and no request is refused (`409 name_has_stored_directory`), on an answer asked inside the admitting call, so a completed withdrawal cannot be undone by the call that arrives next; TC41 and TC46 no longer require that it can. The rollback to the saved release now begins by emptying the allow-list, withdraws every claimed name as `status/0` lists them, and checks that none is left before the activation. A directory is removed only for a name that is not claimed and that the base configuration does not declare, which leaves the directory of an outranked request to its issuer, and the loss of a recorded wait is stated with what the operator does about it (D10). Requirement "A request for an allow-listed name writes only the requests file", the changed text of "A withdrawn request ends renewal and nothing else", and the member `directory` in the `certificates` requirement. Tests TC53 to TC55 and TC57, TG73, rehearsal TR9.

**2. The accepted exception was not bounded by outstanding names. Closed by counting rows.** A new name is refused with `503 certificate_requests_full` while the file holds 16 rows, requested and withdrawing together, whatever the allow-list says (D7). The targets of a rollback are the claimed names of `status/0`, compared with the rollout record, which keeps a name after it leaves the list (D10). Tests TC52 and TC56, the second being the review's rotation.

**3. The first-certificate and recheck promises. Restated for a fixed list, as decided (`steer.md`, point 25).** The first counterexample moves a name's place by appending requests. The promises now hold for a list that does not change and begin anew at an addition; a name added during a round takes its first turn after every name already waiting in it; and the first-certificate promise keeps order apart from time, and says that a turn is not an attempt and that a turn which fails locally does not move the cursor (the order and time claims of that promise were withdrawn after round 5, above). With at most 16 names in the proof phase the tail cannot be filled again without end. The second counterexample asks for a lookup in a round in which the name has had its turn. The recheck is now eligibility for the name's next turn; a round is bounded at (D + 16) × 6 minutes, 132 on production; and the recheck is promised within twelve hours plus one round (D6). Requirements "The issuer takes work in a stated order" and "No order for a zone the token cannot see". TG69 is rewritten, TG67 is extended, TG74 and TG75 are the two traces the review asks for, and TG21 and TG54 stay as the cases of a fixed list.

**4. Replacement by hand. Ruled out, as decided (`steer.md`, point 26), with one procedure kept.** D4 says, where the file is defined, that the controller is its only writer and that an edit by hand is outside the contract. The by-hand procedure of D10 is the exception: the controller stopped, the change made durable, the gateway restarted, and the first hand-over line of the new process read. The review's replay with a restored W was checked against it and cannot occur there: it needs a load that outlives the last edit, and a restart leaves none; it also needs a running controller that finds its bytes unchanged. Requirement "A certificate request reaches the running gateway". Rehearsal TR8 uses the procedure with the restart.

### Round 4, builder must watch

The six items are lines in `tasks.md` marked "Watch R4", under the tasks they concern: item 1 under C11; items 2 and 3 under G6; item 4 under TR8, and D10's text on detecting a live block is corrected; item 5 under A6, with the restart after a token change (`steer.md`, point 22), and D10's text on the accepted orders is corrected; item 6 under C1 and G10.

### Round 4, for the owner

Both are recorded in D10 as `steer.md` point 27 decides: the rollout record keeps a name from its admission until its directory is gone, on the list or off it, and the first request of A3 is a real order with Let's Encrypt production. That a restart of the gateway clears the count of ten and an account hold stays as D6 states it, and the durable count stays owed by `add-certificate-handover`.

### Round 4, notes on the amend's other hunks

- *The origin of a running turn when a new declaration outranks it.* The entry of a running turn keeps the origin under which the turn started, a request or the base configuration; the method of a base turn may change when its attempt starts (task G10, Watch R4.6; task G14).
- *The requests digest cannot identify an edit of the base file.* D10 no longer takes the hand-over line as evidence that a block is live. It takes the served certificate.
- *Removing a live file differs from starting a host that never had one.* Removing the file is now the by-hand procedure, with its restart (D10).

### Round 3, the claim

The review found claim (a), "unchanged for every name not on the new path", true with qualifications, and each is taken. The scheduling of the six names changes and had a gap: must-fix 2, and D6 now compares the loop with `899b72c6` row by row. A changed Cloudflare token alone no longer ends an account hold: stated in D5 and in that comparison, and the deployed test that expects the reset is changed to expect the hold to survive (TG66). "With the list empty the controller behaves as before" was too broad: D9 now says "empty and no requests file" and what holds with a file left from a proof. Claim (c) is true for serving; exclusive renewal and a safe return to the old path are must-fix 1 and 3.

### Round 3, must fix

**1. One name could have two ordering programs. Fixed here, as the orchestrator decided (`steer.md`, point 18).** While a name has a row in the requests file or an incomplete withdrawal, the old path starts no order for it: `issue/2` refuses it with `409 name_has_certificate_request` and `renew_due/1` leaves it out of its due list (D1, "The one edit to the old path"). This is the one place where this change edits the old path, and for a name that is not claimed both functions run the code of before. Taking a name off the allow-list no longer moves it to the old path (D9, D10). The release is a complete withdrawal, which includes that no turn of the gateway is still running for the name (D4). For the saved controller release, which cannot know the file, D10 gives the order (withdraw every proof name first), the withdrawal by hand with the journal's hand-over line as evidence, and the accepted case with its cost, its detection and its end. The review's remark that a pin and a block coexist, so "manual always wins" cannot be the invariant, is why the rule is about the request and not about the block. The slug check before a name returns to the old path is in D10. A name with a request and a block has no renewer until the operator decides, and is reported (D1). Requirement "The old path refuses a name that has a certificate request", and the MODIFIED text of "Certificate requests are admitted only for names on the store allow-list". Task C11; tests TC42 (rewritten), TC44 to TC46, TC49, TC50, and rehearsal TR7 and TR8 for the two ways back to the saved release with a due name, a concurrent old-path call, and a delayed and a refused reload.

**2. The scheduler could strand the six names, and its bounds conflicted. Fixed here, as specified.** D6: a turn is the unit, with one budget of five minutes from the choice and preparation inside it, as in `899b72c6`. Every turn that ends without a certificate has a state and a future retry time ("How a turn can end"): a failed zone lookup, a client that cannot be set up and an exhausted budget get ten minutes; the token, a zone that is not visible, and a held or blocked name are looked at again on a reload and after twelve hours, also during continuous work; a reload ends no ten-minute retry and no wait. Within a round no name has a second turn, which is the progress rule of `899b72c6` and is what keeps a failing first name from being chosen again in front of the others. The promises are restated on the start of a turn, with capacity (twelve turns an hour), the higher-priority work (names ahead, one turn each), the case of a name that stops being runnable (the review's eleven first names), serial starts after an account wait, and a first-certificate bound whose allowance term and turn term are both counted (that bound was withdrawn after round 5, above). The per-name floor after a success is enforced by the round, in turns and not in minutes, so a short-lived certificate that is due again at once does not get a second turn in front of others; a certificate that is due when it arrives also keeps its recorded wait, as today. The process-local ten and the durable wait are kept. Requirements "The issuer takes work in a stated order", "The issuer wakes for work that becomes due", and the MODIFIED "No order for a zone the token cannot see" and "One ACME certificate per name". Task G6; tests TG51 to TG56 (rewritten) and TG63 to TG70.

**3. An agreeing observation could not authorize cleanup. Fixed here, as specified, with one mechanism for withdrawal and acknowledgement.** D4: every write of the requests file has bytes of its own (a random `write` value), and the gateway runs one load at a time from its read to its hand-over (D3, now a requirement). An agreement on the digest is then a statement about the newest hand-over, which no earlier reload can undo. A withdrawal has a state of its own in the file, `withdrawing`, during which the name stays claimed and cannot be requested again, and it is complete only on an answer that shows the agreement, no turn still running for the name, and durable bytes; or on `bad_request` from a gateway built before this change. Only then may the old path take the name, the directory be deleted, or the name be requested again; D10's steps say so, and its deletion step no longer rests on "acknowledged". With no answer the withdrawal stays pending, and D10 gives the procedure by hand for the saved controller and for a host without a socket. Requirements "A withdrawal is complete only on evidence from the gateway", and the changed text of "A certificate request reaches the running gateway", "Certificate requests arrive in one file" and the `gateway-serving-query` delta (the entry of a running turn). Tasks G2, G10, C1; tests TG71, TG72, TC41 (rewritten), TC47, TC48, TC51.

### Round 3, builder must watch

Each of the nine items is a line in `tasks.md` under the task it concerns, marked "Watch" with its number: 1 under C1 and C7; 2 under G3, G5 and G6; 3 under G3; 4 under G5 and G10; 5 under G2 and C1; 6 under C2 and C3; 7 under C2; 8 under the rehearsal; 9, the table of coverage by delta, under the two lists of tests. Three of them changed text here because a must-fix item touched the same place: the scope of the empty-list claim (item 1; D9), a held or blocked name being read again on a reload and the longer retry deadline (item 2; D6), and `Serving.ask/2` with its bounded questions (item 6; D7).

### Round 3, for the owner

**1. A first-issue count that survives a restart.** Recorded by the orchestrator (`steer.md`, point 20) as owed by `add-certificate-handover` before admission is widened beyond proof names, and added to that draft's list of what it owes. In this change the count stays in memory and the requirement says so.

**2. An isolated public staging proof.** Not taken: the orchestrator decided against a Let's Encrypt staging leg (`steer.md`, point 14). D10 states the consequence the reviewer names, that the first independent check of public routing and CA policy uses a production order.

**3. An owner and a review date for each proof name.** Taken: D10, "The rollout record", and rollout task A3.

### Round 3, notes under "checked and sound"

The deployed test that expects a new token to reset an account hold is updated to expect the hold to survive (TG66). The other notes confirm the design as written; the remark that crossing the socket-unit boundary needs the sibling's stop and cleanup procedure is in D10.

### Round 2, must fix

**1. An ordering point for issuer decisions and commits. Fixed here.** D3, "The ordering point": one store lock; a start section whose end is defined as the start of the order; a commit section that holds the lock from the last read through the rename and the sync; the hand-over of a reloaded configuration to the issuer excluded by both sections; `cert authority set` under the same lock; no network wait inside. The comparison is of the whole word, so `request` and base `http-01` differ. Transfer happens only in a start section, so only when due; nothing wakes the issuer after `set` except a reload, and the command says so; a changed word is reported as `transfer_pending` and by `cert authority show`. A transfer back to a request needs `cert authority set`. Requirements "Issuer decisions and commits have one ordering point" and "Authority moves without losing the served certificate". Task G3; tests TG14 to TG19 and TG46 to TG50 (the last check through the commit against a reload and against `set`, a queued withdrawal, a withdrawal during preparation, a request that becomes a base name and loses that declaration before and after the transfer).

**2. Clocks the scheduler can keep. Fixed here, and changed again after round 3 (see round 3, item 2: turns and rounds replace "chooses again after every attempt", and the bounds are restated).** D6 is rewritten around three definitions (a wait is an eligibility time; an attempt is counted at its start, which is not the CA's order; a name is runnable or not) and promises only what follows. The retry of a failed name is no longer promised ten minutes after its wait: it is promised a turn, under stated conditions. The account's wait is a condition of every bound. The pass selects again after every attempt and ends only when nothing is runnable, so a wait that ends during a long pass is served in that pass. Sleep is computed from future events only, with separate retry times for a zone that is not visible and for a failed local write, so there is no spin under a hold. The F formula is replaced by a turn guarantee over the cursor (P names ahead, one attempt each). The cursor's behaviour when its name is removed is stated, and an expired certificate of the name's own counts as a renewal. The five-minute failure bound is qualified by the allowance. The limit per process lifetime is kept. Requirements "The issuer takes work in a stated order", "The issuer wakes for work that becomes due", "First certificates for requested names are limited within one process lifetime", "An account failure is not a name's failure", and the MODIFIED "One ACME certificate per name". Task G6; tests TG20 to TG26 (rewritten) and TG51 to TG59.

**3. Acknowledging the list that is in force. Fixed here.** D4: the gateway reports `in_force` (with `missing` and `none` as values of their own) and `last_read` (with a digest only where bytes were read); `in_force` changes when a reload takes effect, not when the file is read. The controller observes for as long as it is active: after agreement too, during socket loss too, and reloads again when a later answer shows no agreement. A change inside the ten-second limit is owed one reload, not dropped. A failed directory sync after the rename is an uncertain commit with its own error, and durability is re-established on the unchanged retry and at every observation. Requirements "Certificate requests arrive in one file" and "A certificate request reaches the running gateway". Tasks G2, C1; tests TG7, TG8, TG60 and TC5 to TC11, TC35 to TC37.

**4. Site rules and wire types. Fixed here.** The site branch adds a request only when the request would be the name's declaration in force; for a name the base configuration declares, no request is written on either branch (D7, step 1). "Stays served" is now "stays in the store and is served when the ordinary selection picks it" (D2 rule 5, "Renewal of a requested name does not depend on bindings"). `POST` returns ISO 8601 and `GET` returns OpenSSL's date text and an array of names; both are stated with their source and pinned by separate fixtures (D7, "What existing callers see"; TC38). Two entries for one host: the gateway's bulk answer carries `selected`, from the listener's own selection, and the list in this change has a fixed rule that needs no dates (the block when there is one). Requirements "A name on the store allow-list is issued by request" and the MODIFIED "Certificate list shows live site aliases to any lister" (`site-certs`), "The controller reports a certificate when the gateway serves it" (`gateway-certs`), and the `gateway-serving-query` delta. Tasks C2, C3, G10; tests TC15, TC18, TC19, TC38 to TC40, TG61.

**5. Admission across H1, and a deadline from the frozen inventory. Moved to `add-certificate-handover`**, section "Owed from review round 2 of add-one-certificate-store", item 5.

**6. Proof of the effective configuration at H5 and on undo. Moved**, same section, item 6.

**7. Recovery progress per row. Moved**, same section, item 7.

**8. Resuming after an allowed undo. Moved**, same section, item 8. One part concerns this change and is answered in D10: a proof name is not an inventory row, and the rollback table says what serves and what renews it on each path.

**9. Rollback composed with the sibling's unit lifecycle. Moved**, same section, item 9. For this change's own rollback D10 states the boundary: it restores the binary `add-gateway-serving-query` deployed, under the same unit, and does not cross the point where the unit gained its socket.

### Round 2, can follow

**1. Adoption implementation.** Moved with adoption to `add-certificate-handover`, as owed item 10.

**2. CA and operational limits.** Taken here in D6: a place is taken in the start section, before the CA is asked, so an ambiguous timeout and an order the CA accepted before `begin` failed are both counted (TG58); a longer `Retry-After` is kept for a name and for the account (TG59); a restart can release ten more names and the requirement says so; no bound speaks for the CA. Monitoring of deferrals and retry times is the `wanted` list of D7. Entitlement and requests without a binding stay visible under D11.

**3. Rehearsal mechanics.** The part about the old renewal's rpc and its output directories moved with the handoff rehearsal, as owed item 11. Rehearsal step 1 of D10 runs the old path beside the new one and inherits the same caution: the one-shot defaults to a public CA, so that step first shows an isolated setup against the stand-in (TR2).

**4. Test coverage by delta.** The assertions the table names for requirements that stay here are test lines now: an unpinned manual name suppressing DNS-01 and an HTTP-01 alias with unchanged Iroh routing (TG5, TG13), a kill after the claim and before the bundle (TG17), `show` and `set` on a missing directory (TG47), the cap of two provenance entries (TG19), a queued withdrawal (TG48), a missing file after success and exactly 1,000 names (TG60, TG6), same-class expiry order and the rolling boundary (TG20, TG54), no key read by the controller and one loader invocation (TC1, TC2), a real deadline with slow reads (TC12), the sync after an uncertain commit (TC36), the outranked `requested` flag (TG40), one snapshot during publication and 1,000 leaves with failures in one answer (TG36, TG37). The rows for adoption, the freeze and the handoff moved.

### Round 2, notes under "checked and sound"

"Define 'next answer' from catalog publication" is done in D7 ("When a stored certificate appears", and "Served is read from the catalog alone"). The note for `mjolnir-08hs.3` and `.6` is taken into D12: operator mutations and the lock go into the single commit design, and confining the token to the DNS-01 path is not credential isolation.

### Round 1

**1. Incompatible requirements for HTTP-01.** D5 makes the token, the zone lookup, the TXT record and the cleanup steps of the DNS-01 path only, and takes the token out of the account's identity. "No order for a zone the token cannot see" is MODIFIED to cover DNS-01 names only. Tests TG9, TG10. Round 2 called this partly settled because the renewal requirement of `site-certs` promised serving with ACME off; that is round-2 item 4.

**2. No unique answer from the loader.** D2 (tie rule, reserved names) and D8 (a row for every declared, reserved and requested name). Round 2: settled. Tests TG11 to TG13, TG40, TG43.

**3. A recorded method is not provenance.** D3: two records, the reading table, the recovery cases, `cert authority set`. Round 2: the two reads did not order a concurrent change; that is round-2 item 1.

**4. Limits and progress.** D6. Round 2: the clocks contradicted one another; that is round-2 item 2.

**5. A request that never reaches the issuer.** D4. Round 2: equality can be stale; that is round-2 item 3.

**6. Adoption.** Moved to `add-certificate-handover` (its D1). Round 2 called copy and verification settled.

**7. Renewal deadline and baseline.** Moved to `add-certificate-handover` (its D3), with round-2 items 5 and 6.

**8. Rollback restores bytes, not renewal.** Moved to `add-certificate-handover` (its D2 and D4), with round-2 items 5 to 9. In this change the old renewal is never stopped, so there is nothing of it to restore.

**9. Information lost in D7.** D7: the lookup host apart from the names, `cert_present` as a boolean with `cert_state`, the TLS listener as a condition, the observation before the write. Round 2: the two date formats and the list; that is round-2 item 4.

**10. Two loader policies.** D7 and D8: one tolerant invocation. Round 2: settled. Tests TG40, TC20, TC21.

**Can follow 1 to 3 of round 1** (entitlement, boundary tests, the next two nodes) stand as answered in revision 3: D11, the test lines TG6 to TG8, TG36, TG38 to TG41 and TC22, and D12.

### After the sibling's amends

Revision 3 brought this contract in line with `add-gateway-serving-query` at commit `3e226057`. That change has since been amended three times more; its `steer.md` points 8 to 22 say what will hold, and this revision follows them. Its points 16 to 19 take the rebuilt VM stop out of that change and into `add-serialised-vm-stop`, so the sibling has no stop step in its reconciler any more. Nothing in this contract used the stop. What this contract takes from the sibling is the socket, its request and answer framing, the peer check, and the client entry point, which is `Mjolnir.Gateway.Serving.ask/2` since its third amend (commit `4fd53cad`): it answers questions inside a bounded process and returns a bounded result. This contract said `Serving.fetch` before and now says `Serving.ask/2` throughout, with the questions of D7.

1. **`off` governs route confirmation only.** The one point revision 3 asked the sibling to change is decided that way. Certificate reads ask the socket under every value of the setting (D7; test TC28).
2. **The peer check trusts every process in the gateway unit's control group, under a stated unit invariant.** This change keeps the invariant: no child process, no unit edit, default `KillMode`, no `Delegate=` (D1; task G12). `cert authority set` is run by hand outside the unit and listens on nothing.
3. **The socket path is managed under a lock file in the runtime directory.** That lock is the sibling's and guards bind and cleanup of the socket. The store lock of D3 is another file in another directory and guards the store. Neither operation takes the other's lock.
4. **`bad_request` means "this gateway does not have the operation"**, the answer's instant, reads only through the sibling's one entry point, and no message text in an answer stand as in revision 3 (D7).
5. Task P2 stays: read the sibling once more as built before starting.
