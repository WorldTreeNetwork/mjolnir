# gateway-certs

Deltas of `add-one-certificate-store`. "The store" is the per-name
directory tree under `<state>/acme/names/`. "The requests file" is
`cert-requests.json` beside the base configuration. "The pin" is
`[acme].domains`. "Authority" is the store's record of who may replace a
name's certificate; "provenance" is its record of what produced the
certificate stored now. "The store allow-list" is the controller setting
`MJOLNIR_CERT_STORE_NAMES`. "The old path" is the controller's one-shot
issue that installs a `[[cert]]` block, with its nightly renewal; this
change leaves it in place, edits it only to refuse a name that has a
certificate request, and every name while its published value is unresolved,
and removes no requirement. "A turn" is the issuer's
whole work on one name: its preparation, its order and the storing of the
result. Design:
[`design.md`](../../design.md).

## MODIFIED Requirements

### Requirement: One ACME certificate per name
<!-- base: 8d6c2afc16005d00a81f92ae789cd4b79d802881 openspec/specs/gateway-certs/spec.md -->
When ACME is enabled, each DNS-01 name whose zone the token can see, and each HTTP-01 name, SHALL have its own certificate, ordered by the gateway's issuer and kept as one file holding key and chain in that name's directory of the store. Failure for one name SHALL NOT prevent issuance, renewal or serving for another, whichever issuer either has. A turn SHALL end within five minutes of the instant its name was chosen, with the work before the order counted in those five minutes, so a turn that fails, at whatever point, SHALL delay the start of the next turn by at most five minutes; a failed attempt for a first certificate of a requested name SHALL also use one place of the allowance for such certificates, as a successful one does. A failed issue SHALL leave the certificate that is being served in place.

#### Scenario: One name fails
- GIVEN two names due for issuance and the first fails
- WHEN the issuance pass runs
- THEN the second name receives its certificate

#### Scenario: A refused HTTP-01 renewal keeps the served certificate
- GIVEN an HTTP-01 name with a usable stored certificate inside its renewal lead
- AND the CA refuses the order
- WHEN the issuance pass runs
- THEN the same certificate is still served for that name
- AND the bundle file is unchanged
- AND the name waits at least one hour before its next attempt

#### Scenario: A failing HTTP-01 name does not starve the others
- GIVEN three HTTP-01 names are due and the CA refuses the first
- WHEN the issuance pass runs
- THEN the second and the third receive their certificates in that pass

#### Scenario: Preparation counts against the five minutes
- GIVEN a DNS-01 name whose zone lookup takes four minutes and then succeeds, and a second name that is due
- WHEN the issuance pass runs
- THEN the first name's turn ends no later than five minutes after it was chosen
- AND the second name's turn starts then

#### Scenario: A failed first certificate used its place
- GIVEN ten places for first certificates, nine used, and two newly requested names
- AND the CA refuses the first of the two
- WHEN the issuance pass runs
- THEN the second is reported as deferred until a place becomes free
- AND it is not attempted within five minutes of that failure

### Requirement: Wanted names come from the base configuration
<!-- base: 8d6c2afc16005d00a81f92ae789cd4b79d802881 openspec/specs/gateway-certs/spec.md -->
Subject to the order of "Every wanted name has one declared issuer", the DNS-01 names SHALL be each `[[domain]]` suffix, its one-label wildcard when enabled, and the hostname of each base `[[route]]` and `[[alias]]`, leaving out every name whose deciding apex has a `certificates` value other than `"dns-01"` and every name that has a base `[[cert]]`. The pin, when set, SHALL replace that list and SHALL be the DNS-01 names exactly, whatever `certificates` and `[[cert]]` say. Entries in `gateway.d` SHALL NOT add a name. An exact name SHALL be ordered even when a wildcard covers it.

#### Scenario: Drop-in route
- GIVEN a drop-in route for `app.example.com` under a non-wildcard apex
- WHEN names are computed
- THEN `app.example.com` is absent

#### Scenario: New wildcard that cannot issue
- GIVEN `shop.example.com` has its own certificate and `wildcard` is then enabled for `example.com`
- AND the wildcard cannot be issued
- WHEN `shop.example.com` is due
- THEN its own certificate is renewed

#### Scenario: Apex kept out of DNS-01
- GIVEN no pin, and a `[[domain]]` for `example.org` with `certificates = "http-01"` and a base route `zine.example.org`
- WHEN names are computed
- THEN neither `example.org`, `*.example.org` nor `zine.example.org` is a DNS-01 name
- AND no TXT record and no DNS-01 order is created for any of them

#### Scenario: Manual certificate
- GIVEN no pin, and a base `[[cert]]` for `shop.example.com` under a `dns-01` apex with a base route for that host
- WHEN names are computed
- THEN `shop.example.com` is not a DNS-01 name

#### Scenario: The pin is unchanged
- GIVEN the pin lists six names, one of which also has a `[[cert]]` and another of which is under an apex with `certificates = "none"`
- WHEN names are computed
- THEN the DNS-01 names are those six

#### Scenario: A configuration shaped like production
- GIVEN twelve `[[domain]]` blocks of which eight have `certificates = "http-01"` and one `"none"`, the base routes of production, no `[[cert]]` for a name under the wildcard apex, and no pin
- WHEN names are computed
- THEN the DNS-01 names are the six formerly pinned names and the five exact names under the wildcard apex
- AND no name in a zone the token cannot write is among them

### Requirement: No order for a zone the token cannot see
<!-- base: 8d6c2afc16005d00a81f92ae789cd4b79d802881 openspec/specs/gateway-certs/spec.md -->
The gateway SHALL confirm the DNS zone for a DNS-01 name before it creates an ACME order for it. When the zone is not visible it SHALL skip that name and check again on the next reload or twelve hours after the lookup, and not sooner; the check after twelve hours SHALL be made also when the issuer has not slept in between, SHALL be made in the name's next turn under "The issuer takes work in a stated order", and SHALL NOT be made outside a turn or as a second turn in a round. A zone lookup that fails, by an error of the API, a timeout or an answer that cannot be read, SHALL NOT be taken for a zone that is not visible: the name SHALL be reported as waiting for a local retry, SHALL be tried again ten minutes after its turn began and not sooner, also when a reload arrives, and the other names SHALL have their turns meanwhile. An HTTP-01 name SHALL NOT need a zone, the Cloudflare token, or any request to Cloudflare, and while the token cannot be read the gateway SHALL skip the DNS-01 names only.

#### Scenario: Foreign zone
- GIVEN a DNS-01 apex whose zone the token cannot see
- WHEN issuance runs
- THEN no ACME order is created for it

#### Scenario: A zone lookup that keeps failing
- GIVEN a DNS-01 name that is due soonest and whose zone lookup fails every time, a second DNS-01 name in a visible zone that is due, and a requested name that is due
- WHEN the issuance pass runs, and the gateway is reloaded four times in the following ten minutes
- THEN the second name and the requested name receive their certificates
- AND the first name is reported as waiting for a local retry with kind `dns`, and no order exists for it
- AND exactly one zone lookup was made for the first name in those ten minutes, and the next is made after them

#### Scenario: The recheck after twelve hours during continuous work
- GIVEN a DNS-01 name whose zone was found not visible, and an issuer that gives turns to five other names for thirteen hours, in rounds that each last less than an hour
- WHEN twelve hours have passed since the lookup, with no reload
- THEN the zone is looked up again in that name's next turn, which starts before any of the other names has had two more turns
- AND no lookup for it is made outside a turn

#### Scenario: A recheck that falls due inside a long round
- GIVEN a DNS-01 name whose zone was found not visible in its turn, and a round that is still giving first turns to other names twelve hours later
- WHEN the twelve hours have passed
- THEN no lookup for that name is made in that round
- AND the zone is looked up in the name's turn in the next round

#### Scenario: An HTTP-01 name in a foreign zone
- GIVEN an HTTP-01 name whose zone the token cannot see, and a readable token
- WHEN issuance runs
- THEN the name receives its certificate
- AND no request for that name reaches Cloudflare

#### Scenario: No token at all
- GIVEN the Cloudflare token file is missing, one DNS-01 name is due and one HTTP-01 name is due
- WHEN the issuance pass runs
- THEN the HTTP-01 name receives its certificate
- AND no order is created for the DNS-01 name
- AND no request of any kind reaches Cloudflare

## ADDED Requirements

### Requirement: Every wanted name has one declared issuer
The gateway's loader SHALL give each name at most one issuer, by the first rule that applies: `dns-01` when the pin lists it; `manual` when a base `[[cert]]` has that host; the `certificates` value of its apex when the base configuration yields the name for that apex; `http-01` when the requests file lists it. A name the base configuration yields SHALL be reserved even when that rule leaves it without an issuer, and a request for a reserved name SHALL order nothing. When more than one apex yields the same name, the apex with the longest suffix SHALL decide, whatever the order of the blocks. The gateway SHALL order a certificate for a name only through its declared issuer, and SHALL order nothing for a `manual` name, a reserved name or an undeclared name.

#### Scenario: A request cannot take an operator name
- GIVEN `sites.example.net` is a DNS-01 name with a stored certificate
- WHEN the requests file lists `sites.example.net` and the gateway reloads
- THEN no HTTP-01 order is created for it
- AND its stored certificate is unchanged

#### Scenario: A request cannot take a manual certificate
- GIVEN a base `[[cert]]` for `shop.example.com`
- WHEN the requests file lists `shop.example.com` and the gateway reloads
- THEN no order is created for it
- AND no directory for it appears in the store

#### Scenario: A name the old path installs later
- GIVEN `blog.example.com` is requested and has a stored certificate
- WHEN a `[[cert]]` block for `blog.example.com` is added to the base configuration and the gateway reloads
- THEN the name is `manual` and no order is created for it
- AND the block's certificate is served while it is usable, and the stored bundle is unchanged

#### Scenario: A requested name
- GIVEN `blog.example.com` is not declared by the base configuration
- WHEN the requests file lists it and the gateway reloads
- THEN its issuer is `http-01`

#### Scenario: A reserved name is not open to requests
- GIVEN the pin is set and does not list `api.example.net`, which is a base route of a `dns-01` apex
- AND a second apex has `certificates = "none"` and a base route `old.example.org`
- WHEN the requests file lists both names and the gateway reloads
- THEN no order is created for either
- AND each is reported as reserved, not as undeclared

#### Scenario: Two apexes yield one name
- GIVEN a `[[domain]]` for `example.net` with `certificates = "dns-01"` and a base route `vm.example.net` under it
- AND a `[[domain]]` for `vm.example.net` with `certificates = "http-01"`
- WHEN names are computed with the two blocks in either order
- THEN the issuer of `vm.example.net` is `http-01` both times

### Requirement: A domain names the issuer of its names
`[[domain]]` SHALL accept `certificates` with the values `"dns-01"`, `"http-01"` and `"none"`, and SHALL treat an absent key as `"dns-01"`. Subject to the order of "Every wanted name has one declared issuer": with `"http-01"` the suffix and the hostname of each base `[[route]]` and `[[alias]]` the apex decides SHALL be HTTP-01 names and its wildcard SHALL NOT be ordered; with `"none"` those names SHALL have no issuer. The key SHALL NOT change routing. Any other value SHALL be refused by the loader.

#### Scenario: HTTP-01 apex
- GIVEN a `[[domain]]` for `example.org` with `fallthrough = "iroh"`, `certificates = "http-01"` and a base alias `zine.example.org`
- WHEN the gateway reloads
- THEN certificates for `example.org` and `zine.example.org` are ordered over HTTP-01
- AND no order is created for `*.example.org`
- AND an unmatched name under the apex is still routed to Iroh

#### Scenario: A block outranks the key
- GIVEN that apex and a base `[[cert]]` for `zine.example.org`
- WHEN the gateway reloads
- THEN no order is created for `zine.example.org`

#### Scenario: Unknown value
- GIVEN a `[[domain]]` with `certificates = "tls-alpn"`
- WHEN `mjolnir-gateway config check` runs
- THEN it exits non-zero

### Requirement: The store records who may replace each certificate
Each name's directory in the store SHALL record its authority as one of `dns-01`, `http-01` (a name the base configuration declares) and `request` (a name in the requests file). A directory that holds a bundle and no record SHALL be read as `dns-01`. A directory that holds neither SHALL be unclaimed, like a name with no directory. A record that cannot be read, or holds anything else, SHALL block every issuer from ordering that name. An issuer SHALL write its authority durably before the first attempt record of a name it claims. A name whose only declaration is the requests file SHALL NOT be ordered while its authority is `dns-01` or `http-01`. Authority SHALL be the only record a decision to order, transfer or hold reads, and the comparison SHALL be of the whole word, so that `request` and `http-01` are different authorities. None of these cases SHALL remove or rewrite the stored bundle.

#### Scenario: A requested name is held
- GIVEN the store holds a bundle for `api.example.net` with no record, and the base configuration no longer declares that name
- WHEN the requests file lists `api.example.net` and the issuance pass runs
- THEN no order is created
- AND the bundle bytes are unchanged and the certificate is still served
- AND the name is reported as held

#### Scenario: Base HTTP-01 and requested HTTP-01 are different authorities
- GIVEN a stored certificate for `zine.example.org` with authority `http-01`, obtained while it was a base route of an `http-01` apex
- AND the operator has removed that base route, so the base configuration no longer yields the name
- WHEN the requests file lists `zine.example.org` and the issuance pass runs
- THEN no order is created and the name is reported as held
- AND its certificate is still served

#### Scenario: Crash before the record
- GIVEN the gateway is stopped after it created the directory of a new requested name and before the authority record was written
- WHEN it starts again
- THEN the directory is unclaimed, not `dns-01`
- AND the name is ordered over HTTP-01 with authority `request`

#### Scenario: Crash before the bundle
- GIVEN the gateway is stopped after the authority and the attempt record of a new HTTP-01 name are written and before its certificate is stored
- WHEN it starts again
- THEN the directory has its authority and no bundle
- AND the name is attempted again only after its recorded wait

#### Scenario: Unreadable record
- GIVEN three names whose authority record is, in turn, not readable, an unknown word, and larger than 64 bytes
- WHEN the issuance pass runs
- THEN no issuer orders any of them and each is reported as blocked
- AND their stored certificates are still served

### Requirement: Issuer decisions and commits have one ordering point
The gateway SHALL have one store lock, taken by the issuer and by `mjolnir-gateway cert authority set`. An order for a name SHALL start only at the end of a start section that, holding the lock, takes the newest configuration handed to the issuer, decides the name's declaration from it, reads the authority record, writes the authority when it claims or transfers, and writes the attempt record; a name that is no longer declared to that issuer, or is held or blocked, SHALL get no attempt record and no order. A certificate SHALL be stored only in a commit section that, holding the lock from its last read to the sync after the rename of the bundle, finds the name still declared with the word the attempt acts under and the authority record still holding that word; otherwise the certificate SHALL be dropped and the incumbent left in place. The hand-over of a newly loaded configuration to the issuer SHALL NOT happen inside either section, and SHALL be the instant at which a reload takes effect for certificates. `cert authority set` SHALL hold the lock from reading the old word to the sync of the new one. No section SHALL wait on the network, and the proxy path, the TLS listener and the query socket SHALL NOT take the lock.

#### Scenario: A reload while an order is open
- GIVEN an HTTP-01 order for `example.org` is open
- WHEN the operator changes its apex to `certificates = "dns-01"`, the gateway reloads, and the order then completes
- THEN the certificate from that order is not stored and the attempt is reported as superseded
- AND the earlier certificate is still served
- AND the next order for the name is a DNS-01 order

#### Scenario: A reload during the commit
- GIVEN the issuer has made its last check for `example.org` and has not yet renamed the bundle
- WHEN a reload that changes the name's declaration reaches its hand-over to the issuer
- THEN the hand-over completes only after the bundle is renamed and synced
- AND the certificate is stored, and the new declaration applies from the name's next attempt

#### Scenario: The operator's command during the commit
- GIVEN the issuer is inside the commit section for a requested name
- WHEN the operator runs `cert authority set <name> dns-01`
- THEN the command returns only after the bundle is renamed, and the record then reads `dns-01`
- AND had the command finished before the section began, the certificate would not have been stored

#### Scenario: A claim does not overwrite the operator's word
- GIVEN an unclaimed directory, and `cert authority set` writes `dns-01` to it while a requested name's attempt is being prepared
- WHEN the start section runs
- THEN it reads `dns-01`, creates no order, and reports the name as held
- AND the record still reads `dns-01`

#### Scenario: A queued withdrawal
- GIVEN three requested names wait behind an open order, and a reload removes the third from the requests file
- WHEN the issuance goes on
- THEN no attempt record and no order exist for the third

#### Scenario: A withdrawal during preparation
- GIVEN a requested name leaves the requests file while the account is being opened for its attempt
- WHEN the start section runs
- THEN the attempt ends with no attempt record and no order

#### Scenario: The lock cannot be taken
- GIVEN another process holds the store lock and does not release it
- WHEN the issuer reaches a start section, and in another run a commit section
- THEN the start section gives up within five seconds, creates no order, and the name is tried again after ten minutes
- AND the commit section drops its certificate at the attempt's deadline and stores nothing outside a section

### Requirement: Authority moves without losing the served certificate
An issuer SHALL take over a name recorded under another authority only when the base configuration declares it the issuer of that name, and only in the start section of an attempt, so only when the name is due; until then the record SHALL keep its word and the gateway SHALL report the name as waiting for a transfer, with the record's word and the declaration's word. A transfer SHALL rewrite the authority durably and SHALL NOT remove or rewrite the bundle. When the authority cannot be written, the name SHALL NOT be ordered and SHALL be tried again after ten minutes. A name that was transferred to a base authority and whose base declaration is then removed SHALL be held for a request, and SHALL be released only by the operator. `mjolnir-gateway cert authority set <name> <authority>` SHALL replace the authority record of an existing name directory and nothing else, SHALL refuse a name that has no directory, and SHALL tell the operator that a reload starts a pass; `cert authority show <name>` SHALL print the record, the declaration, and what the issuer will do. The certificate served for the name SHALL be the incumbent until a newer valid certificate for that single name is stored.

#### Scenario: The operator reassigns a name and the first order is refused
- GIVEN a stored certificate for `example.org` with authority `http-01` that is due, and the operator changes its apex to `certificates = "dns-01"` and reloads
- AND the CA refuses the DNS-01 order
- WHEN the pass has run and the gateway is restarted
- THEN the authority reads `dns-01`
- AND the earlier certificate is served, with the same bundle bytes
- AND when the operator changes the apex back to `"http-01"`, the authority returns to `http-01` at the name's next attempt and the name is renewed over HTTP-01

#### Scenario: A reassigned name that is not due
- GIVEN a stored certificate for `example.org` with authority `http-01`, sixty days from its renewal lead
- WHEN the operator changes its apex to `certificates = "dns-01"` and reloads
- THEN the authority record still reads `http-01` and no order is created
- AND the gateway reports the name as waiting for a transfer from `http-01` to `dns-01`

#### Scenario: A request becomes a base name and back, before a transfer
- GIVEN a requested name with authority `request` that is not due
- WHEN the base configuration declares it with `http-01`, the gateway reloads, the declaration is removed again and the gateway reloads
- THEN the authority record reads `request` throughout
- AND the name is renewed as a request when it is due

#### Scenario: A request becomes a base name and back, after a transfer
- GIVEN a requested name that became due while the base configuration declared it with `http-01`, so that its authority reads `http-01`
- WHEN the base declaration is removed and the gateway reloads, with the name still in the requests file
- THEN no order is created and the name is reported as held
- AND after `cert authority set <name> request` and a reload it is attempted when due

#### Scenario: A held name is handed over
- GIVEN a held requested name with a served certificate and authority `dns-01`
- WHEN the operator runs `cert authority set <name> request` and reloads, and the certificate is due
- THEN the name is ordered over HTTP-01
- AND the earlier certificate is served until the new one is stored, and stays if the order fails

#### Scenario: The authority cannot be written
- GIVEN a due name the base configuration reassigns, in a directory where the record cannot be replaced
- WHEN the issuance pass runs
- THEN no order is created for it and it is reported as waiting for a local retry
- AND its stored certificate is still served
- AND it is tried again after ten minutes

#### Scenario: A name without a directory
- GIVEN a name the store has no directory for
- WHEN the operator runs `cert authority set` for it
- THEN the command exits non-zero and creates nothing

### Requirement: The store records what produced each stored certificate
The store SHALL record, keyed by the fingerprint of the leaf, whether a stored certificate was obtained by the issuer under `dns-01`, `http-01` or `request`. The entry SHALL be written in the commit section before the bundle is replaced, and the record SHALL hold at most two entries. The gateway SHALL report that provenance only for a certificate whose fingerprint equals a recorded one, and SHALL report `unknown` otherwise. Provenance SHALL NOT take part in any decision to order, transfer or hold.

#### Scenario: Provenance follows the leaf, not the authority
- GIVEN a certificate obtained under `http-01` is served, and the name's authority is then changed to `dns-01` and the DNS-01 order is refused
- WHEN the gateway is asked about the name
- THEN the served certificate's provenance is `http-01` and the name's authority is `dns-01`

#### Scenario: Crash between the record and the bundle
- GIVEN the gateway is stopped after the provenance entry of a new certificate is written and before the bundle is replaced
- WHEN it starts again
- THEN the certificate that is served has the provenance it had before

#### Scenario: A certificate from before this change
- GIVEN a bundle with no provenance record
- WHEN the gateway is asked about the name
- THEN its provenance is `unknown`

#### Scenario: Three renewals
- GIVEN a name renewed three times
- WHEN its provenance record is read
- THEN it holds two entries, one of which matches the bundle in place

### Requirement: The gateway issues HTTP-01 certificates into the store
The gateway's issuer SHALL order HTTP-01 names itself, answer the challenge from the running gateway, and store the certificate in the store. It SHALL answer a challenge token only while the attempt for it is running, and SHALL stop answering when the attempt ends in any way. The webroot directory SHALL keep answering as before. Issuing or renewing an HTTP-01 name SHALL NOT write the base configuration, a drop-in, or any file outside the gateway's state directory.

#### Scenario: Issue with the configuration unchanged
- GIVEN a requested name whose port 80 reaches this gateway
- WHEN the gateway reloads
- THEN a certificate for that name is stored and served
- AND `gateway.toml` and every file in `gateway.d` have the bytes they had before

#### Scenario: Renewal writes only the store
- GIVEN an HTTP-01 name inside its renewal lead
- WHEN the issuance pass renews it
- THEN the only files that changed are in that name's directory of the store and the ACME account file

#### Scenario: Challenge answer
- GIVEN an HTTP-01 order is open with token `T`
- WHEN a client requests `/.well-known/acme-challenge/T` on port 80
- THEN the key authorization is returned
- AND after the attempt ends, by success, refusal, timeout or a dropped certificate, the same request returns 404

#### Scenario: The webroot during an order
- GIVEN an HTTP-01 order is open and a file `W` exists in the webroot directory
- WHEN a client requests `/.well-known/acme-challenge/W`
- THEN the file's content is returned

### Requirement: Certificate requests arrive in one file
The gateway SHALL read requested names from the requests file at startup and on reload. It SHALL accept at most 1 MiB and at most 1,000 names, SHALL treat a `version` other than 1 as an unreadable file, and SHALL skip any name that is not a canonical lowercase hostname of at most 253 bytes without a wildcard while keeping the valid names around it. A missing file SHALL make the list in force empty, at startup and on reload, also after an earlier file was accepted. A file that cannot be read or parsed SHALL NOT prevent startup or a reload: at startup the list SHALL be empty, and on reload the previous list SHALL stay in force while routes are published as usual. The file SHALL NOT be part of the configuration digest. The gateway SHALL report where the list in force came from: an accepted file, with the SHA-256 of its bytes; a missing file; or nothing accepted in this process. That report SHALL change when the reload takes effect for certificates and not before. It SHALL also report the outcome of its last read, and for a refused read the kind of refusal, with the digest of the refused bytes when bytes were read and no digest when none were. It SHALL take requested names from the member `names` only and SHALL ignore every member of the file it does not know. The gateway SHALL run one load at a time, from its read of the requests file to its hand-over to the issuer, so that hand-overs happen in the order of their reads and no hand-over is followed by the hand-over of an earlier read; a load that is refused or not published SHALL hand nothing over. At every hand-over it SHALL log the source of the list in force, its digest and its count.

#### Scenario: Unparseable file on reload
- GIVEN the gateway runs with two requested names
- WHEN the requests file is replaced by bytes that are not JSON, a route is added to a drop-in, and the gateway reloads
- THEN the new route is live and `applied-config` holds the new digest
- AND the two names are still wanted
- AND the gateway reports the earlier file as the list in force and the last read as refused, with the digest of the refused bytes

#### Scenario: Unparseable file at startup
- GIVEN a requests file that is not JSON
- WHEN the gateway starts
- THEN it serves its stored certificates and orders no requested name
- AND it reports that no list was accepted in this process

#### Scenario: The file is removed after it was accepted
- GIVEN the gateway runs with two requested names from an accepted file
- WHEN the file is removed and the gateway reloads
- THEN the list in force is empty and is reported as coming from a missing file
- AND no requested name is ordered, and their stored certificates stay in the store

#### Scenario: A read that returns no bytes
- GIVEN, in turn, a requests file that is a directory, one that cannot be opened, and one of 1 MiB and one byte
- WHEN the gateway reloads on each
- THEN the previous list stays in force and the last read is reported as refused with its kind and no digest

#### Scenario: Hostile names among valid ones
- GIVEN a requests file listing `../x`, `a/b`, `UPPER.example.com`, `*.example.com`, `a.example.com.` and the valid name `ok.example.com`
- WHEN the gateway reloads
- THEN `ok.example.com` is wanted and no order is created for any of the others
- AND no file or directory is created outside the store's name directories

#### Scenario: Size and version
- GIVEN, in turn, a file of exactly 1 MiB, a file with `version` 2, and a file with 1,001 valid names
- WHEN the gateway reloads on each
- THEN the first is accepted, the second leaves the previous list in force and is reported with its digest, and the third yields the first 1,000 names

#### Scenario: A second reload waits for the first
- GIVEN a reload has read a requests file that names `b.example.com` and has not yet handed its configuration to the issuer
- WHEN the file is replaced by one without that name and a second reload is signalled
- THEN the second reload reads the file only after the first was handed over
- AND the list in force is reported with the digest of the first file and then with the digest of the second, and never the first again
- AND the journal has one line for each hand-over, with that digest

#### Scenario: Members the gateway does not know
- GIVEN a requests file with the name `ok.example.com` under `names`, a `write` value, and `gone.example.com` under `withdrawing`
- WHEN the gateway reloads
- THEN `ok.example.com` is wanted and `gone.example.com` is not

#### Scenario: A request does not disturb a route publication
- GIVEN a configuration digest `D`
- WHEN a name is added to the requests file and the gateway reloads
- THEN `applied-config` still holds `D`
- AND the gateway reports the digest of the new requests file

### Requirement: The issuer takes work in a stated order
The issuer SHALL work in turns, one at a time. It SHALL choose the name of the next turn again after every turn, from the newest configuration handed to it, among the names that are runnable and have not had a turn in the current round. A name is runnable when it is declared to an issuer that may act, due, past the name's own wait and past any retry time of its own, with the account not waiting, and, for a first certificate of a requested name, with a place free. A round SHALL end, and every name SHALL again be open to choice, only when no runnable name is left that has not had a turn in it; a reload SHALL NOT end a round. A requested name that enters the list in force during a round SHALL NOT be chosen in that round while a runnable name that was in the list before it has not had a turn in it; names that enter during the same round SHALL keep the order in which they entered, and names that enter together the order of the file. The end of a wait, of a retry time or of the twelve hours of a recheck SHALL make a name eligible for its next turn and SHALL NOT give it a second turn in a round. Every turn that ends without a stored certificate SHALL leave its name not runnable until an instant in the future: the wait in its attempt record when an attempt was started; ten minutes after the turn began when the turn failed before that for a cause that is not the account's; the next reload or twelve hours when the name was found held or blocked. A reload SHALL NOT shorten a wait or a ten-minute retry time. The order SHALL be: first the names the base configuration declares, those without a usable certificate before the others and then by soonest expiry; then requested names that have a certificate of their own in the store, usable or expired, by soonest expiry; then requested names that have none, in the order of the requests file, starting after the last such name it attempted and wrapping at the end; a turn that ends before its attempt SHALL NOT move that starting point. When that last name has left the file the search SHALL start at the position it had. A pass SHALL end only when no name is runnable. From the instant a name is runnable and has not had a turn in the current round, for as long as it stays runnable and until its turn starts, the issuer SHALL give turns only to names ahead of it in this order, and at most one to each. For a name that entered the list during the round, every name that was already waiting SHALL count as ahead of it in that round.

#### Scenario: Operator names and renewals first
- GIVEN twelve newly requested names, one requested name due for renewal and one base-declared name that is due
- WHEN the issuance pass runs
- THEN the base-declared name is attempted first and the renewal second

#### Scenario: A renewal that becomes due during a pass
- GIVEN a pass that is ordering first certificates for requested names, with one order open
- WHEN the certificate of another requested name enters its renewal lead
- THEN the turn after the open one is that renewal's

#### Scenario: A wait that ends during a long pass
- GIVEN sixteen names due for renewal, each turn taking five minutes, and the first refused at minute zero with a wait of one hour
- WHEN minute sixty passes while the first round is still running
- THEN the names that have not had a turn have theirs first, and the first name has its second turn after them, in the same pass
- AND the issuer does not sleep while a name is runnable

#### Scenario: Six names, one of which fails
- GIVEN six DNS-01 names that are due, as on production, and in turn the zone lookup, the order and the storing of the result fail for the one that is due soonest
- WHEN the issuance pass runs
- THEN in each case the other five receive their certificates in that pass
- AND the failing name has no second turn before each of the five has had one

#### Scenario: A certificate that is due again at once
- GIVEN a base-declared name whose CA issues certificates that live no longer than the renewal lead, and two requested names that are due
- WHEN the issuance pass runs
- THEN the base-declared name is renewed once and the two requested names have their turns before it has another
- AND the base-declared name is not attempted again before its recorded wait ends

#### Scenario: A held name does not come back at once
- GIVEN a requested name that is found held in its turn, and no other runnable name
- WHEN ten minutes pass with no reload
- THEN the name had one turn and the issuer slept
- AND after `cert authority set` and a reload the name has a turn again

#### Scenario: The tail of the list gets its turn
- GIVEN twenty-five requested names without a certificate, of which the second is refused by the CA every time
- WHEN three sixty-minute windows have passed in one process
- THEN every one of the twenty-five has been attempted at least once
- AND the second name was attempted again only after the names behind it had their turn

#### Scenario: A request added during a round
- GIVEN a round in progress in which a base-declared renewal and the requested name `first.example.com`, which has no certificate and stands at the head of the requests file, before the cursor, are waiting for their turns
- WHEN a requests file that adds `new.example.com` at its end, after the cursor, is handed over
- THEN the renewal and `first.example.com` have their turns before `new.example.com` has its first
- AND in the next round `new.example.com` is chosen at its place in the order of the file

#### Scenario: A turn that fails before its attempt does not move the cursor
- GIVEN three requested names without a certificate, in file order, with the cursor before the first, and the store lock held by another process while the first has its turn
- WHEN the round goes on with the lock free again
- THEN the first name's turn ended with a ten-minute retry time and took no place
- AND the second and the third are attempted in that round, and the first is not chosen again in it
- AND the point from which the next first certificate is chosen was not moved by the first name's turn

#### Scenario: Two requests added during one turn
- GIVEN a round in progress with a turn running and a base-declared renewal waiting for its turn
- WHEN two requests files are handed over during that turn, the first adding `one.example.com` and the second adding `two.example.com`
- THEN the renewal has its turn, then `one.example.com`, then `two.example.com`
- AND the round ends

#### Scenario: The cursor's name is withdrawn
- GIVEN the last first certificate was attempted for the fourth of eight requested names, and that name is then withdrawn
- WHEN the next first certificate is chosen
- THEN it is for the name that was fifth

#### Scenario: An expired certificate of the name's own
- GIVEN a requested name whose stored certificate has expired, and ten newly requested names with every place used
- WHEN the issuance pass runs
- THEN the expired name is attempted, as a renewal, without a place

### Requirement: The issuer wakes for work that becomes due
While a name is runnable and no turn is in progress the issuer SHALL start a turn within 60 seconds. When no name is runnable it SHALL sleep, and SHALL wake no later than 60 seconds after the earliest future instant at which a name can become runnable: a wanted certificate enters its renewal lead; the wait of a due name ends; a place for a first certificate becomes free while such a certificate waits for one; the account's wait ends; a ten-minute retry time arrives; twelve hours have passed since the token, a zone that was not visible, or a held or blocked name was last looked at; or the pass interval ends. An instant in the past SHALL NOT be a reason to wake. A name's wait SHALL be the earliest instant at which another attempt for it may start, and SHALL NOT be a promise that an attempt starts then. While the account waits, no attempt SHALL start and the issuer SHALL wake at the end of that wait; the names that are then due SHALL have their turns one at a time, the first within 60 seconds.

#### Scenario: A renewal becomes due while the issuer sleeps
- GIVEN an idle issuer with a pass interval of twelve hours and a requested name whose certificate enters its renewal lead one hour from now
- WHEN that instant passes, with no reload
- THEN an attempt for that name starts within 60 seconds

#### Scenario: Places that become free one by one
- GIVEN ten first certificates started six minutes apart, and four more requested names waiting
- WHEN sixty minutes have passed since the first of the ten, with no reload
- THEN the four are attempted one each as a place becomes free, at about minutes 60, 66, 72 and 78

#### Scenario: A failed name with nothing ahead of it
- GIVEN a name whose order failed and whose recorded wait is one hour, and no other runnable name
- WHEN the hour has passed, with no reload
- THEN the name is attempted within 60 seconds, and not before the hour

#### Scenario: A failed name with names ahead of it
- GIVEN that name, and four runnable names ahead of it in the stated order when its wait ends
- WHEN the hour has passed
- THEN the four are attempted first and the name after them

#### Scenario: No spin while the account waits
- GIVEN the account waits for one hour and three names are due whose own waits are in the past
- WHEN the hour runs
- THEN no attempt starts and the issuer chooses at most once before the hour ends
- AND the first of the three has its turn within 60 seconds of its end
- AND when each turn takes five minutes, the second starts five minutes after the first and the third five minutes after the second

#### Scenario: A DNS-01 retry during other work
- GIVEN a DNS-01 name refused at minute zero while HTTP-01 turns go on for seventy minutes
- WHEN minute sixty has passed
- THEN the DNS-01 name has its next turn when the names that have not had a turn since minute zero have had theirs, with no reload and before the pass interval ends

### Requirement: First certificates for requested names are limited within one process lifetime
Within the lifetime of one gateway process, the issuer SHALL start at most ten attempts in any sixty minutes for requested names that have no certificate of their own. An attempt SHALL count when it starts, before the CA is asked, whatever its outcome, and a place SHALL become free sixty minutes after the attempt that took it started. This count SHALL NOT be promised across a restart: after a restart the bound on any one name is its recorded wait of at least one hour.

#### Scenario: Many new requests
- GIVEN twelve newly requested names
- WHEN the issuance pass runs
- THEN ten of them are attempted and two are reported as deferred

#### Scenario: Eleven names and ten places
- GIVEN eleven newly requested names, every place free, and orders that complete at once
- WHEN the issuance pass runs
- THEN ten are attempted at once and the eleventh is reported as deferred
- AND the eleventh is attempted within 60 seconds after sixty minutes have passed since the first of the ten started, and not before

#### Scenario: A turn that fails before its attempt uses no place
- GIVEN a newly requested name whose turn ends because the store lock is not free
- WHEN the turn has ended
- THEN no place is used, and the name is tried again after ten minutes

#### Scenario: A timeout uses a place
- GIVEN ten newly requested names, the first of which never completes its order
- WHEN the pass has run
- THEN the first attempt ended at its five-minute limit, the other nine were attempted, and no place is left in that sixty minutes

#### Scenario: An order the CA accepted and the gateway did not hear of
- GIVEN the CA accepts a new order for a requested name and its answer is lost
- WHEN the attempt fails
- THEN one place is used and the name waits at least one hour

#### Scenario: A restart
- GIVEN ten first certificates were attempted and the gateway is restarted, with five more requested names that were never tried
- WHEN the first pass after the restart runs
- THEN the five are attempted
- AND none of the ten earlier names that still lack a certificate is attempted before its recorded wait ends

### Requirement: An account failure is not a name's failure
When the ACME account cannot be opened or registered, the issuer SHALL start no attempt until the account's wait ends, SHALL NOT write or lengthen the attempt record of any name, SHALL NOT use a place for a first certificate, and SHALL report the state as the account's. When one order fails, only that name SHALL wait. A `Retry-After` from the CA that is longer than the computed wait SHALL be kept, for a name and for the account.

#### Scenario: The account cannot be registered
- GIVEN three HTTP-01 names are due and the CA refuses the account registration
- WHEN the issuance pass runs
- THEN no order is created and no attempt record exists for any of the three
- AND the gateway reports an account wait with its end, and no failure for a name
- AND when the wait ends the three names are attempted

#### Scenario: One order fails
- GIVEN the account is open and the CA refuses the order of the first of three due names
- WHEN the issuance pass runs
- THEN that name has a recorded wait and the gateway reports no account wait
- AND the other two receive their certificates

#### Scenario: The CA asks for a longer wait
- GIVEN the CA refuses an order with a `Retry-After` of three hours
- WHEN the attempt ends
- THEN the name's recorded wait is three hours, not one

### Requirement: A store directory belongs to one name
The directory of a name in the store SHALL be derived from the name so that two different names never share a directory and the directory maps back to the name.

#### Scenario: Repeated hyphens
- GIVEN the names `a--b.example.com` and `a-b.example.com`
- WHEN both are issued
- THEN each has its own directory and its own certificate

### Requirement: Certificate requests are admitted only for names on the store allow-list
The controller SHALL have a setting that lists exact hostnames, the store allow-list, which SHALL be empty when unset. It SHALL normalize each entry as it normalizes a name of the API, SHALL ignore and log as an error an entry that is not a canonical hostname without a wildcard, and SHALL use at most 16 entries. The running controller SHALL report the list in force in its own process. For a name on the list, `POST /api/certs/issue`, after its lookup and the refusals of that lookup, SHALL take the request path this capability defines. For every other name it SHALL issue as it did before this change, by the one-shot issue that installs a `[[cert]]` block, unless "The old path refuses a name that has a certificate request" refuses the name. The nightly renewal SHALL NOT consult the list and SHALL renew every `[[cert]]` block that requirement does not leave out, as before. While the published value is dormant, as "The old path refuses a name that has a certificate request" defines it (amend 8, second text: an empty list and a requests path confirmed absent are two of its three conditions), the controller SHALL answer `POST /api/certs/issue`, `GET /api/certs` and every domain status as it did before this change, SHALL read no certificate state from the gateway, SHALL create no requests file and SHALL reload nothing on account of one. With the list empty and a requests file present it SHALL answer as before for every name that has no certificate request, except while the published value is unresolved, as "The old path refuses a name that has a certificate request" says (amend 7, 2026-12-30), and SHALL go on reconciling the file with the gateway. The list SHALL govern admission and what the API reports, and SHALL NOT govern renewal: a name whose request is in the requests file SHALL stay there, and be renewed by the gateway, when the name leaves the list, and leaving the list SHALL NOT move the name to the one-shot issue.

#### Scenario: A name that is not on the list
- GIVEN the list holds `proof.example.com`, an app has custom domain `shop.example.com`, and the published value is resolved
- WHEN the owner of `shop.example.com` issues a certificate
- THEN the one-shot issue runs and a `[[cert]]` block for `shop.example.com` is installed, as before this change
- AND no requests file is written or read and the gateway is not asked about certificates

#### Scenario: The list is empty
- GIVEN the setting is not set, the requests path was confirmed absent at the start, and the published value is dormant
- WHEN a certificate is issued, the certificate list is read, a domain is set and an app's status is read
- THEN each answer equals the answer of the controller before this change
- AND no requests file exists and the gateway was not asked about certificates

#### Scenario: The nightly renewal ignores the list
- GIVEN a `[[cert]]` block for `shop.example.com` that is due, `shop.example.com` is on the list, and the published value is resolved
- WHEN the nightly renewal runs
- THEN it reissues that certificate by the one-shot issue and reinstalls the block

#### Scenario: A bad entry
- GIVEN the setting holds `proof.example.com, *.example.com, a/b`
- WHEN the controller starts
- THEN the list in force is `proof.example.com` and the two other entries are logged as errors

#### Scenario: The environment file changed after the start
- GIVEN the controller was started with an empty list and a name has since been added to the environment file
- WHEN the operator asks the running controller for its list
- THEN it reports an empty list

#### Scenario: A name leaves the list
- GIVEN `proof.example.com` is requested, stored and served, and is then removed from the list and the controller restarted
- WHEN its certificate becomes due
- THEN the gateway renews it
- AND once the published value is resolved a new `POST /api/certs/issue` for it is refused with `409 name_has_certificate_request`, and no one-shot issue starts

#### Scenario: The list is emptied with a request left
- GIVEN `proof.example.com` is requested and stored, the setting is then unset and the controller restarted, and an app has custom domain `shop.example.com` with no certificate request
- WHEN, with the published value resolved, the owner of `shop.example.com` issues a certificate, and the certificate list and that app's status are read
- THEN each answer equals the answer of the controller before this change
- AND the controller still compares the requests file with the list the gateway reports, and reloads the gateway when they differ

### Requirement: The old path refuses a name that has a certificate request
The controller SHALL treat a name as claimed while it has a row in the requests file or a withdrawal that is not complete. For a claimed name the one-shot issue SHALL NOT start, whoever asks for it and whether or not the name is on the store allow-list: while the published value is resolved `POST /api/certs/issue` SHALL answer `409 name_has_certificate_request`, saying whether the name is requested or being withdrawn, and SHALL write nothing; and the nightly renewal SHALL leave a `[[cert]]` block whose host is claimed out of the hosts it considers, SHALL log an error naming it, and SHALL renew the soonest due of the other hosts as before. The refusal SHALL come before the one-shot issue and before any install. For a name that has a row in the requests file or a withdrawal, it SHALL end only when the name's withdrawal is complete, as "A withdrawal is complete only on evidence from the gateway" defines it; for a fault-only name it ends with the fault (amend 8, fourth text). The answer `409 name_has_certificate_request` SHALL be the answer on the one-shot path; a call for a name on the store allow-list is answered by the request path, which for a name being withdrawn refuses at admission and for a name the base configuration declares with an issuer admits nothing and reports what the gateway serves. This rule SHALL NOT reach a name that is not claimed in the resolved publication: for such a name the one-shot issue SHALL behave as before this change whatever the base configuration declares. A name that never had a certificate request is such a name, except while it is fault-only, as the paragraphs below define it: then it is claimed and refused (amend 8, third text). The controller SHALL report each requested name that the gateway reports as declared by the base configuration, as a name whose request is outranked.

The one-shot issue and the nightly renewal SHALL decide from one published value and SHALL call no process (amend 7, 2026-12-30). Before each start of its process for the requests file the controller SHALL publish that value from one check of the requests path, bounded in time and part of no call of the one-shot path. The value SHALL be dormant if and only if the store allow-list is empty and the requests path is confirmed absent and (amend 8) the value published before in the same virtual machine, if there is one, holds no claim other than a fault-only one and is neither unreadable nor lost (second text), and SHALL otherwise be unresolved; a dormant value SHALL hold no claim and no fault-only name, also where the check before a start publishes it in place of a value that held fault-only names (third text); a check that fails or does not return in time confirms nothing. While it is dormant they SHALL read no file, ask no process and refuse nothing on account of this rule, also when that process never runs. While the value is unresolved, or no value is published, the controller SHALL start no one-shot issue for any name, neither through `POST /api/certs/issue` nor through the nightly renewal, which SHALL log one error for the run in the controller's journal, renew nothing and end as failed with the reason, so that its unit fails; SHALL answer `POST /api/certs/issue` with `503 certificate_requests_unresolved` and the reason for every name, a claimed name included, before any answer about a claim; SHALL keep every claim, every pending release and every fault-only name published earlier in the same virtual machine (third text: this is for a value that is unresolved, not for a dormant one); and SHALL NOT report any name as released or as not requested. The value SHALL become resolved only when that process has, in one pass, read the requests path with success and, where a file exists, synced the file and its directory; a file that is not a valid list at a start SHALL leave it unresolved, reported as unreadable and not as lacking durability, or as lost where the value was lost before, and (amend 8) no later pass SHALL resolve it, as the next paragraph states. The start of the controller SHALL NOT wait for that sync. Under a process that had resolved its value, when the requests file can no longer be read, the controller SHALL treat as claimed the names it last published as claimed and the names on the store allow-list. Apart from this, for a name that is not claimed both SHALL behave as before this change.

Within one virtual machine of the controller, a look at the requests path that finds less than was published SHALL release no name (amend 8, 2026-12-30; `steer.md`, points 50 and 51; second text). A look is one read of the path by the controller's process for the requests file. It SHALL count as finding the file damaged when something is at the path and gives no valid list; a path confirmed absent SHALL NOT count as damage, and neither SHALL a read that failed or did not return in time. The process holds a file when, before the look, it holds bytes that it read as a valid list or wrote since its start. A fault-only name is one that the controller published as claimed only because it is on the store allow-list, under a process that had resolved its value and could not use the file; the published value SHALL tell such names from every other claim, also after that process is lost, until a resolved set outside that fault or a dormant value is published, and a fault-only name SHALL NOT count as a claim for the second trigger or for dormancy. A pending release is a name in the published list of releases, where the controller SHALL put a name before the final write of its withdrawal. The name SHALL leave that list when the write was not made, or at the first sync that succeeds (third text): a name that the rows then durable no longer hold SHALL be released; a name they still hold as being withdrawn SHALL stay claimed and SHALL complete only as "A withdrawal is complete only on evidence from the gateway" says.

A value reported as unreadable or as lost SHALL be applied before both triggers and before every other rule for a look and for the check before a start. From its publication until the controller is started anew, in a new virtual machine: no look SHALL resolve the value, whether it finds the path absent, a valid list of any content, or the same file repaired; unreadable SHALL stay while looks find damage or fail and SHALL become lost at the first look that finds the path absent or a valid list; lost SHALL stay on every result, a damaged file found later and a start of the process on one included, and neither SHALL be reported as not read or as lacking durability; the controller SHALL keep every claim, pending release and fault-only name published before, SHALL write nothing to the requests file, SHALL take over no file, SHALL complete no withdrawal, and SHALL answer a withdrawal call with an error and never as pending; the refusals of an unresolved value SHALL hold for every name, with the reason; and the check before each start of the process SHALL keep the reason, so that a process that is lost, restarted or never started again changes nothing.

There SHALL be exactly two triggers, both for a value that is neither unreadable nor lost. First: the process, before it has resolved the value, finds the file damaged; the value SHALL be unresolved and reported as unreadable. Second: the process, holding no file, finds the path absent while the published value holds a claim that is neither fault-only nor a pending release; the value SHALL be unresolved and reported as lost. Where the process holds no file, the path is absent and the value holds no claim other than fault-only ones, the value SHALL resolve with no claim, or be dormant, as before this amendment. Where it holds at least one other claim and every such claim is a pending release, the controller SHALL write those names again as withdrawals, as before; a process that holds a file SHALL instead write exactly the rows it holds, adding no name from the list of releases (third text).

Before the value is resolved and outside unreadable and lost: a read that fails or does not return in time SHALL be reported as not read, also where the value lacked durability before, SHALL leave an owed sync owed, and SHALL set neither unreadable nor lost; a valid file whose sync fails SHALL be reported as lacking durability, again after such a read; and only a pass in which the read succeeded and no sync is left owed SHALL resolve the value. Under a process that holds a requests file and a value that is neither unreadable nor lost, and at a start where nothing was published, the controller SHALL behave as before this amendment. Not covered: a requests file replaced by hand with a valid list that omits a claimed name, and a controller started anew on a path that was changed without the by-hand procedure; the controller detects neither. The controller SHALL log, for a damaged file and for a lost record, that the file is not to be moved or edited while the controller runs and that the controller is to be stopped for the by-hand procedure, and for a read that failed or did not return in time, that the path is read again within a minute and the file is to be left alone; no line SHALL tell the operator to move the file.

#### Scenario: A requested name is asked for on the old path
- GIVEN `proof.example.com` has a certificate request and is not on the store allow-list
- WHEN its owner posts it to `/api/certs/issue`
- THEN the status is 409 and the error is `name_has_certificate_request`
- AND no one-shot issue started, and `gateway.toml` and the certificate directories are unchanged

#### Scenario: The nightly renewal passes a claimed block
- GIVEN `[[cert]]` blocks for `proof.example.com` and `shop.example.com`, both due, the first due sooner, and a certificate request for `proof.example.com`
- WHEN the nightly renewal runs
- THEN it reissues `shop.example.com` by the one-shot issue
- AND it starts no order for `proof.example.com` and logs an error that names it

#### Scenario: A name that is being withdrawn
- GIVEN a withdrawal of `proof.example.com` that is not complete, and the base configuration does not declare the name
- WHEN its owner posts it to `/api/certs/issue`, once with the name on the store allow-list and once with it off
- THEN the first answer is `409 certificate_withdrawal_in_progress` and the second is `409 name_has_certificate_request`
- AND neither a request row nor a one-shot issue results

#### Scenario: After a complete withdrawal
- GIVEN the withdrawal of `proof.example.com` is complete and the name is not on the store allow-list
- WHEN its owner posts it to `/api/certs/issue`
- THEN the one-shot issue runs and a `[[cert]]` block for it is installed, as before this change

#### Scenario: No requests file
- GIVEN the store allow-list is empty, the requests path was confirmed absent at the start, and the published value is dormant
- WHEN a certificate is issued by the one-shot issue and the nightly renewal runs, once with the controller's process for the requests file running and once after it failed at every start
- THEN both behave as before this change, and no requests file is read by either call

#### Scenario: A start on a requests file that cannot be trusted yet (amend 7)
- GIVEN `[[cert]]` blocks that are due for `proof.example.com`, which is on the store allow-list, and for `shop.example.com`, and a requests file that is not JSON, or one that the file system refuses to sync
- WHEN the controller starts, a certificate is posted to `/api/certs/issue` for a name that never had a request, and the nightly renewal runs
- THEN the controller has started, neither call starts a one-shot issue, the renewal logs one error and its unit fails with the reason, and the value is reported as unresolved: unreadable in the first case, not durable in the second
- AND in the second case, after a sync has succeeded, the same post starts the one-shot issue and the nightly renewal renews the block due soonest
- AND when the file turned invalid under a process that had resolved its value, the renewal leaves out `proof.example.com` and reissues `shop.example.com`

#### Scenario: Absence is not confirmed (amend 7)
- GIVEN an empty store allow-list, and either a requests path whose check fails or does not return in time, or a requests file whose process fails at every start until its supervisor gives up
- WHEN a certificate is posted to `/api/certs/issue` and the nightly renewal runs
- THEN the controller is running and neither call starts a one-shot issue

#### Scenario: A damaged file is moved away or replaced (amend 8)
- GIVEN the gateway holds a list with `proof.example.com` and takes no reload, and the controller started on a requests file that is not JSON, once with a name on the store allow-list and once with the list empty
- WHEN the file is removed, or replaced by a valid list with no name, and the controller's process for the requests file looks again, and looks once more after that process was lost and started again, and (second text) once more after the file that is not JSON was put back and the process lost again
- THEN the value is unresolved and reported as lost each time, and never dormant
- AND a `POST /api/certs/issue` for `proof.example.com` and one for a name that never had a request are answered `503 certificate_requests_unresolved`, no one-shot issue starts, the nightly renewal ends as failed, and the requests file is not written

#### Scenario: A damaged file is repaired in place (amend 8)
- GIVEN the controller started on a requests file that is not JSON
- WHEN the file is replaced, under the running controller, by the valid bytes it had before
- THEN the value stays unresolved, reported as lost, and both calls of the scenario above are refused
- AND (second text) the file keeps the bytes that were put there: the controller does not take it over and does not write it again
- AND after the by-hand procedure, in a controller started anew, the value resolves on the file as it then is

#### Scenario: The file is gone while its names are published (amend 8)
- GIVEN the published value is resolved and holds a claim for `proof.example.com`, and the gateway holds a list with that name and takes no reload
- WHEN the process for the requests file is lost, the file is removed, and the next process looks; and, as a second run, the file turns not JSON, the process is lost, the next process has looked, and the file is then removed
- THEN in both runs the value is unresolved and reported as lost, `proof.example.com` is still published as claimed, and the calls of the first scenario are refused

#### Scenario: A read that fails is not damage (amend 8)
- GIVEN an empty store allow-list, nothing published, and a requests path whose read fails, or does not return in time, at the start
- WHEN a later look finds the path absent
- THEN the value is dormant and the old path behaves as before this change
- AND while the value of the first scenario is reported as unreadable or as lost, a look that fails changes neither the state nor the reason

#### Scenario: A transient failure on a host that never had a requests file (amend 8, second text)
- GIVEN `proof.example.com` is on the store allow-list, no requests file ever existed, and the value is resolved with no claim
- WHEN a read of the path fails, so that `proof.example.com` is published as claimed, and the next read finds the path absent; and, as a second run, the process is lost between the two
- THEN in both runs the value resolves with no claim and is never reported as lost, and a `POST /api/certs/issue` for a host that is off the store allow-list and not claimed starts the one-shot issue
- AND (third text) between the failure and the absent read, and before the process is lost, a direct call of the one-shot issue for `proof.example.com` is refused as claimed (fourth text: a post for a listed name takes the request path, and after the check of a lost process every name is refused), and when the next start of the process is given an empty allow-list its check publishes a dormant value with no claim
- AND with a real request for `proof.example.com` in a file that is then removed while the process is lost, the value is reported as lost

#### Scenario: A read that fails while a sync is owed (amend 8, second text)
- GIVEN a start at which the read of the path fails, then a valid requests file whose sync fails
- WHEN the next read does not return in time, then a read succeeds with the sync still failing, then the sync succeeds
- THEN the value is reported in turn as not read, as lacking durability, as not read, as lacking durability, and is then resolved
- AND the one-shot issue is refused for every name until it is

#### Scenario: The process is lost around the final write (amend 8, second text)
- GIVEN a withdrawal of `proof.example.com` that has its clear answer, so that the name is in the published list of releases
- WHEN the process is lost just before the final write replaces the file, and in a second run just after it and before the directory is synced, and in both the file is removed before the next process looks
- THEN in both runs the next process writes `proof.example.com` again as being withdrawn, the name stays claimed, and the value is not reported as lost
- AND when the process is not lost, its final sync fails and the file is then removed, it writes again the rows it holds, without the name, and the name stays a pending release until a sync succeeds
- AND (third text) when the next process of the first run reads the file, which still has the name as being withdrawn, fails its sync, and the file is then removed, it writes exactly those rows, with the name as being withdrawn; after a sync succeeds the name is no pending release, is still claimed, and is released only on the gateway's evidence and a durable final write

#### Scenario: A request that a block outranks
- GIVEN `proof.example.com` has a certificate request and a `[[cert]]` block that the gateway has loaded
- WHEN the operator asks the running controller for its status
- THEN `proof.example.com` is reported as outranked
- AND after its withdrawal is complete the nightly renewal renews its block

### Requirement: A request for an allow-listed name writes only the requests file
For a name on the store allow-list the controller SHALL NOT write or edit `gateway.toml`, SHALL NOT start the one-shot issue, and SHALL NOT read or write a private key of the gateway. To obtain a certificate it SHALL add the name, with the binding and the caller it was requested through, to the requests file. It SHALL take the name's declaration from one invocation of the gateway's tolerant loader and SHALL write nothing when: the name is `manual` or reserved (`409 name_managed_by_gateway`); the gateway does not report HTTP-01 support (`503 certificate_requests_unsupported`); the file is full, which it is with 16 rows, counting requested names and names being withdrawn and whether or not those names are on the allow-list, and the name is not in it (`503 certificate_requests_full`). For a name that is not in the file it SHALL also write nothing when: either directory the one-shot issue uses for the name, the one its certificates are installed in or the one it writes its output to, exists or cannot be examined, also when that directory belongs to another name that shares it (`409 name_has_old_path_files`); the running gateway gives no usable answer about the name (`503 certificate_store_unobserved`); or that answer, asked while the request is being admitted, says that the store has a directory for the name (`409 name_has_stored_directory`). None of these three SHALL apply to a name that is already in the file. It SHALL add a request only when the request would be the name's declaration in force: for a name the base configuration declares with `dns-01` or `http-01` it SHALL write none, whichever binding the name was found through, and SHALL report what the gateway serves.

#### Scenario: Custom domain
- GIVEN an app with custom domain `shop.example.com`, which is on the list
- WHEN its owner issues a certificate
- THEN `shop.example.com` is in the requests file with binding `app`, that app, and that caller
- AND `gateway.toml` has the bytes it had before

#### Scenario: A name that already has a block
- GIVEN `shop.example.com` is on the list and the base configuration has a `[[cert]]` block for it
- WHEN its owner issues a certificate
- THEN the status is 409 and the error is `name_managed_by_gateway`
- AND the requests file is unchanged, and the block is still served and still renewed by the nightly renewal

#### Scenario: Reserved name
- GIVEN the gateway reports `api.example.net` as reserved by the base configuration with no issuer
- WHEN an app owner who bound that name issues a certificate
- THEN the status is 409 and the error is `name_managed_by_gateway`
- AND the requests file is unchanged and the gateway is not reloaded

#### Scenario: A name the operator declared for HTTP-01
- GIVEN the gateway reports `example.org` as declared by a `[[domain]]` with issuer `http-01`, and serves its certificate
- WHEN the owner of an app bound to `example.org` issues a certificate
- THEN the status is 200 with `status` `unchanged`
- AND the requests file is unchanged

#### Scenario: Older gateway
- GIVEN a gateway binary that does not know `config classify --json`
- WHEN a certificate is issued for a name on the list
- THEN the status is 503 and the error is `certificate_requests_unsupported`
- AND no requests file is written

#### Scenario: Sixteen rows
- GIVEN a requests file with fourteen requested names and two names being withdrawn, and `new.example.com`, which is on the list and in neither group
- WHEN its owner issues a certificate
- THEN the status is 503 and the error is `certificate_requests_full`
- AND the requests file has the bytes it had before

#### Scenario: The allow-list is replaced while sixteen names are requested
- GIVEN sixteen requested names, a list that is then replaced by one holding only `seventeenth.example.com`, and a controller restarted with it
- WHEN the owner of `seventeenth.example.com` issues a certificate
- THEN the status is 503 and the error is `certificate_requests_full`, and the requests file is unchanged
- AND the controller reports sixteen claimed names, none of which is on the list

#### Scenario: Files of the old path
- GIVEN `shop.example.com` is on the list and has no `[[cert]]` block, and the directory the one-shot issue installs its certificates in exists
- WHEN its owner issues a certificate
- THEN the status is 409 and the error is `name_has_old_path_files`
- AND no requests file is written and the gateway is not reloaded

#### Scenario: A directory that another name shares
- GIVEN `a-b.example.com` is on the list, and the output directory of an earlier one-shot issue for `a--b.example.com`, which has the same directory name, exists
- WHEN the owner of `a-b.example.com` issues a certificate
- THEN the status is 409 and the error is `name_has_old_path_files`

#### Scenario: A one-shot issue that outlives a controller restart
- GIVEN a one-shot issue for `shop.example.com` that was started through the API, has created its output directory and has not ended, and a controller that was restarted meanwhile with `shop.example.com` on the list
- WHEN its owner issues a certificate
- THEN the status is 409 and the error is `name_has_old_path_files`, and nothing is written
- AND the answer is the same after the one-shot issue has ended

#### Scenario: A stored directory without a request
- GIVEN `gone.example.com` is on the list, is not in the requests file, and the gateway answers that the store has a directory for it, which holds no certificate
- WHEN its owner issues a certificate
- THEN the status is 409 and the error is `name_has_stored_directory`
- AND the requests file is unchanged

#### Scenario: The gateway cannot be asked at admission
- GIVEN the query socket does not answer, `new.example.com` is on the list and not in the requests file, and `shop.example.com` is on the list and in it
- WHEN a certificate is issued for each
- THEN the first answer is 503 with `certificate_store_unobserved` and the requests file is unchanged
- AND the second answer is 202 with `status` `pending`

#### Scenario: Full file, name already in it
- GIVEN a requests file with 16 rows, one of them the requested name `shop.example.com`
- WHEN the owner of `shop.example.com` issues a certificate again
- THEN the status is not 503
- AND the requests file has the bytes it had before

### Requirement: A certificate request reaches the running gateway
One controller process SHALL own the requests file and SHALL replace it whole and durably: the new file synced before the rename and its directory after it. No other part of the controller and no command of the gateway SHALL write the file. A file replaced or edited by hand is outside this capability, except that the controller keeps running as stated below: what it then holds about a name that such an edit removed is not evidence of a withdrawal. Every write SHALL carry a value that no earlier write carried, so that no two writes have the same bytes, also when their rows are the same; a file the controller takes over after it was edited by hand SHALL be written once more in that way; which file it takes over, and when it writes none, is as D4, "A requests file that goes away" says (amend 8, fourth text). A failure before the rename SHALL leave the file unchanged and SHALL be reported as `503 certificate_requests_unwritable`. A failure to sync the directory after the rename SHALL be reported as `503 certificate_requests_uncertain`, SHALL leave the new bytes as the controller's list, and SHALL be repaired without a change of bytes while the same bytes remain readable and no rewrite is due under D4, "A requests file that goes away" (amend 8, fourth text): on the same request sent again and at every observation the controller SHALL sync the file and its directory again, and SHALL answer the request as admitted only once that succeeds. When the file cannot be read, is not valid, has an unsupported version, has a row the controller cannot understand, or has one name both requested and being withdrawn, the controller SHALL write nothing to it and SHALL refuse requests and withdrawals with `503 certificate_requests_unreadable`; that answer SHALL be given only while the published value is resolved, and while it is unresolved an authorized `POST /api/certs/issue` SHALL be answered `503 certificate_requests_unresolved` instead (amend 8, second text). For as long as it has a requests file or a non-empty allow-list, the controller SHALL compare the bytes it holds with the list the running gateway reports to be in force: at start, after every change, shortly after an agreement, and then at least every 60 seconds, without end. Agreement SHALL need the gateway to report an accepted file with the digest of those bytes and its last read as accepted, and SHALL be the only evidence on which the controller reports a request as acknowledged. Whenever an answer shows no agreement the controller SHALL reload the gateway, at most once in ten seconds, and a change that arrives inside those ten seconds SHALL be followed by one reload when they end. While the gateway gives no usable answer the controller SHALL reload once per change and once at start, SHALL keep asking, and SHALL report the list as not known to be in force. A withdrawal SHALL be reconciled the same way. A request for a name already in the file SHALL start an observation.

#### Scenario: The controller stops between the rename and the reload
- GIVEN the controller replaced the requests file with a new name and was stopped before it signalled the gateway
- WHEN the controller starts again
- THEN the gateway is reloaded and reports the digest of the file
- AND the name is ordered, with no further API call

#### Scenario: A refused reload
- GIVEN the gateway refuses a reload because the base configuration is invalid, and a name was added to the requests file
- WHEN the operator repairs the base configuration, with no further API call
- THEN the controller's next retry reloads the gateway and the gateway reports the digest of the file

#### Scenario: A withdrawal
- GIVEN a requested name the gateway holds
- WHEN the operator withdraws it and the first reload is lost
- THEN the controller reloads again until the gateway reports the digest of the file without that name

#### Scenario: Equal rows are not equal bytes
- GIVEN the gateway reports a file without `b.example.com` as the list in force, a reload that read a later file with `b.example.com` has not yet taken effect, and the controller now withdraws `b.example.com`, so that its file requests the same names as the first again
- WHEN the controller observes the gateway
- THEN it finds no agreement, because the digest of its file differs from the digest of the first
- AND when the delayed reload takes effect the controller finds no agreement either, and reloads the gateway
- AND it reports agreement only when the gateway reports the digest of the file it holds

#### Scenario: A file edited by hand
- GIVEN a controller process that holds a requests file, a published value that is neither unreadable nor lost (amend 8, second text), and the requests file replaced by hand with a valid copy of a file the controller wrote earlier
- WHEN the controller's next observation reads it
- THEN it takes the rows as its list and writes the file again with a new value
- AND agreement is judged on the bytes of that write

#### Scenario: The gateway restarts with a read failure
- GIVEN the controller and the gateway agree, and the gateway is restarted while the requests file cannot be read
- WHEN the file is readable again, with no API call
- THEN the controller's next observation finds that the gateway accepted no list, and reloads it
- AND the requested names are wanted again

#### Scenario: The socket returns after a lost withdrawal
- GIVEN the gateway gives no usable answer, a name is withdrawn, and the one reload sent for it is lost
- WHEN the gateway answers again and reports the list with the name
- THEN the controller reloads the gateway until it reports the list without it

#### Scenario: Two changes within ten seconds
- GIVEN a request is added and the gateway reloaded, and three seconds later a second request is added
- WHEN ten seconds have passed since the first reload
- THEN exactly one more reload is sent
- AND agreement is reported only for the file with both names

#### Scenario: A file the controller cannot understand
- GIVEN a process that had resolved its value (amend 8, second text) and, in turn, a requests file that then is not JSON, one with `version` 2, and one with a row that has no `name`
- WHEN a certificate is issued for a new name on the list
- THEN the status is 503 and the error is `certificate_requests_unreadable`
- AND the file has the bytes it had before

#### Scenario: The file cannot be written
- GIVEN the sync of the new file fails before the rename
- WHEN a certificate is issued for a new name on the list
- THEN the status is 503 and the error is `certificate_requests_unwritable`
- AND the requests file has the bytes it had before

#### Scenario: The directory cannot be synced
- GIVEN the sync of the directory fails after the rename
- WHEN a certificate is issued for a new name on the list
- THEN the status is 503 and the error is `certificate_requests_uncertain`
- AND the name is in the file, the controller reports that durability is owed, and the gateway is still brought to that list
- AND when the same request is sent again and the sync succeeds, it is answered as admitted and durability is no longer owed

### Requirement: The controller reports a certificate when the gateway serves it
For a name on the store allow-list the controller SHALL take "a certificate is served for this host" from the running gateway, through the `certificates` operation of its query socket, and from nowhere else. It SHALL read that operation only through the one socket reader capability `gateway-serving-query` defines, with that reader's check of the answering peer, its deadline and its bounds unchanged, and SHALL treat an answer from a peer that is not the gateway service, a reply that fails its checks, a missing socket, and a gateway that answers `bad_request` because it lacks the operation, alike as no answer. The setting that selects how a publication is confirmed SHALL NOT turn certificate reads off. It SHALL count a host as served only when the gateway's TLS listener is bound and the listener would select a usable certificate that covers the host, and SHALL read that from the catalog part of an answer alone. Before it adds a request it SHALL ask the gateway once and keep whether the name is already served exactly, the gateway's instance and the issuer's attempt number. After admission it SHALL wait at most 120 seconds and return: 200 with `status` `unchanged` when the name was served exactly before; 200 with `status` `installed` when the gateway comes to serve a certificate selected for exactly that name; `500 cert_issue_failed`, with the gateway's one word for the kind of failure as `reason` and no text of the CA, when the gateway reports a failed attempt for the name that is newer than the one it noted, by instance and attempt number; otherwise 202 with `status` `pending` and a null `not_after`. Without the earlier answer it SHALL NOT return `cert_issue_failed`, and it SHALL NOT return it for a turn that failed before an attempt existed, which the gateway reports without an attempt number. The request SHALL stay in the file in every case. `not_after` in the answer of `POST /api/certs/issue` SHALL be the expiry as an ISO 8601 string in UTC, the form that answer had before this change, or null. `cert_present` SHALL stay a boolean wherever it was one: for a name on the list, true only when the host is served and false otherwise, including when the gateway cannot be asked, with a new field `cert_state` of `served`, `absent` or `unknown` beside it; for a name not on the list, the value it had before this change and no `cert_state`.

#### Scenario: Served
- GIVEN the gateway stores and serves the certificate twenty seconds after the reload
- WHEN the issue request is waiting
- THEN it returns 200 with `status` `installed` and `not_after` in the form `2027-03-20T12:00:00Z`

#### Scenario: Already served
- GIVEN the gateway serves a certificate selected for exactly `shop.example.com` before the request
- WHEN its owner issues a certificate
- THEN the status is 200 and `status` is `unchanged`

#### Scenario: Not yet served
- GIVEN the gateway has not stored a certificate after 120 seconds and reports no failure
- WHEN the wait ends
- THEN the response is 202 with `status` `pending`
- AND the name is still in the requests file

#### Scenario: Stored and not yet in the catalog
- GIVEN an answer whose issuer part reports the name's attempt as stored and whose catalog part does not yet cover the host
- WHEN the issue request reads it
- THEN it does not return `installed` on that answer and asks again

#### Scenario: Refused by the CA
- GIVEN the gateway reports a failed attempt of kind `validation` for the name, with a higher attempt number than the one noted before the request
- WHEN the issue request is waiting
- THEN it returns 500 with error `cert_issue_failed` and `reason` `validation`
- AND neither the response nor the controller's log holds any text of the CA's answer
- AND the name is still in the requests file

#### Scenario: An old failure is not this request's failure
- GIVEN the gateway already reports a failed attempt for the name, and the name is waiting out its recorded wait
- WHEN its owner issues a certificate again, in the same second as that failure or later
- THEN the response is 202 with `status` `pending`, not 500

#### Scenario: A turn that failed before its attempt
- GIVEN the gateway reports for the name a failure of kind `store` with no attempt number, after the request was admitted
- WHEN the issue request is waiting
- THEN it does not return 500 on that answer, and returns 202 with `status` `pending` when the wait ends

#### Scenario: A catalog without a listener
- GIVEN a gateway whose configuration has no TLS listener and whose store holds a certificate for a host on the list
- WHEN a domain status is read
- THEN `cert_present` is false and `cert_state` is `absent`

#### Scenario: Gateway cannot be asked
- GIVEN the query socket does not answer
- WHEN a domain on the list is set and its status is read
- THEN both answers have status 200, `cert_present` false and `cert_state` `unknown`
- AND the `mj` client built before this change prints the answer without an error

#### Scenario: A gateway that lacks the operation
- GIVEN a running gateway that answers the `certificates` request with `bad_request`
- WHEN a certificate is issued for a name on the list whose request is already in the file, and a route is published
- THEN the issue returns 202 with `status` `pending`
- AND the publication is confirmed through the socket, not by inference

#### Scenario: The publication setting is off
- GIVEN the setting that selects how a publication is confirmed is `off`, and the gateway serves a certificate for a host on the list
- WHEN the status of that host's domain is read
- THEN `cert_present` is true and `cert_state` is `served`

#### Scenario: A name that is not on the list
- GIVEN an app whose custom domain is not on the list and has a `[[cert]]` block
- WHEN its status is read
- THEN `cert_present` is true, as before this change, and the answer has no `cert_state`

### Requirement: The configuration check reports issuers
`mjolnir-gateway config check --json` SHALL report `http01`, true when the gateway will order requested names, and `certificates`, one row for every name the base configuration declares or reserves and for every requested name, giving the name, the issuer or null, whether the pin, a `[[cert]]`, a `[[domain]]` or a request declared it, the apex that decided, the reason a reserved name has no issuer, and whether it is also requested. `names` SHALL be the DNS-01 names. The object's `version` SHALL stay 1. `--requests FILE` SHALL substitute a candidate requests file. `mjolnir-gateway config classify --json <host>` SHALL load as `config classify` does and SHALL report the host's class, `http01`, and that same declaration for the host, or null for an undeclared name.

#### Scenario: Outranked request
- GIVEN a base `[[cert]]` for `shop.example.com` and a requests file that lists it
- WHEN `config check --json` runs
- THEN `certificates` has one row for `shop.example.com`, with issuer `manual` declared by `cert`, marked as requested

#### Scenario: Reserved names have rows
- GIVEN the pin is set, a `dns-01` apex has a base route the pin does not list, another apex has `certificates = "none"`, and a third has `certificates = "http-01"` with its wildcard enabled
- WHEN `config check --json` runs
- THEN the unlisted route, the names of the `none` apex and the wildcard of the `http-01` apex each have a row with a null issuer and the reasons `not_in_pin`, `certificates_none` and `wildcard_needs_dns01`

#### Scenario: A configuration shaped like production
- GIVEN the twelve `[[domain]]` blocks and base routes of production, the pin, and a `[[cert]]` block for some of the names
- WHEN `config check --json` runs
- THEN `certificates` has a row for each of the 22 names the base configuration yields and for each `[[cert]]` host
- AND `names` is the six pinned names

#### Scenario: One host, tolerant loader
- GIVEN a base configuration with a requested name `blog.example.com` and a drop-in that does not parse
- WHEN `config classify --json blog.example.com` runs
- THEN it exits zero and reports the class, `http01` true, and issuer `http-01` declared by `request`

#### Scenario: A candidate requests file
- GIVEN a requests file on disk without `new.example.com` and a candidate file with it
- WHEN `config check --json --requests <candidate>` runs
- THEN `certificates` has a row for `new.example.com` declared by `request`

### Requirement: A withdrawn request ends renewal and nothing else
Withdrawing a name from the requests file SHALL leave the name's bundle and its authority record in the store. The gateway SHALL create no further order on behalf of the request, and SHALL keep serving the stored certificate whenever its ordinary selection picks it. A withdrawal SHALL NOT end an order that a declaration of the base configuration causes for the same name: the gateway goes on ordering such a name for the base configuration (amend 7, 2026-12-30). A name whose withdrawal is complete SHALL NOT be admitted again while its directory is in the store, and a request that reaches admission SHALL be refused with `409 name_has_stored_directory`; once its directory has been removed it SHALL be admitted as a name that was never requested.

#### Scenario: Withdrawn
- GIVEN a requested name with a stored certificate that is served, which the base configuration does not declare
- WHEN the operator withdraws it and the gateway holds the new list
- THEN the certificate is still served and the bundle is unchanged
- AND when the certificate enters its renewal lead no order is created for it

#### Scenario: Requested again
- GIVEN that name, its withdrawal complete, with its certificate still served
- WHEN it is issued again through the API while on the store allow-list
- THEN the status is 409 and the error is `name_has_stored_directory`, and the requests file is unchanged
- AND after its directory was removed from the store and the gateway reloaded, the same call adds the request and a first certificate is ordered for it

### Requirement: A withdrawal is complete only on evidence from the gateway
A withdrawal SHALL be one durable write that takes the name out of the requested names and records it in the same file as being withdrawn, so that a controller that restarts finds the withdrawal. From that write the controller SHALL keep treating the name as claimed until the withdrawal is complete, across its own restarts, and SHALL NOT keep that only in the memory of a process: after a restart it SHALL refuse the name from the file before it has an answer. While a name is being withdrawn the controller SHALL refuse a new request for it with `409 certificate_withdrawal_in_progress`, where the call is one that would add a request; a call for a name the base configuration declares with an issuer adds no request and is answered from what the gateway serves, as for any such name.

Each observation of the running gateway made after that write SHALL have exactly one outcome for the name, the first of these that applies (amend 7, 2026-12-30). Every later observation SHALL be judged from the first outcome again, also after a running turn has ended.

1. *Durability owed.* The controller's file is not durably written. Nothing changes, whatever the gateway answers, and the name SHALL be reported with durability owed.
2. *A gateway from before this change.* A peer that passed the gateway check answers the `certificates` request with `bad_request`. Because that gateway reads no requests file, this SHALL permit the final write of outcome 6. It is evidence about the request only and shows nothing about the base configuration.
3. *No evidence.* The gateway gives no answer, or any other error, or a reply that fails a check, or an answer that does not agree on the bytes the controller holds. Nothing changes, and the name SHALL be reported with what is missing.
4. *A running turn.* The answer has an entry for the name that is running, whatever declares it. The name SHALL stay claimed and SHALL be reported with a turn still running, and the operator's call SHALL go on waiting.
5. *Held for the base configuration.* The answer has an entry for the name that is not running and that the pin or a domain declares with an issuer. The controller SHALL report the name as held for the base configuration, with that declaration, SHALL answer the operator's call with that state, SHALL keep the name in the file's record of withdrawals, and SHALL make no final write. No number of such answers SHALL count as evidence for a release.
6. *Clear.* Any other answer that agrees: no entry for the name, or an entry that is not running and is manual or reserved. This SHALL be the permission to make the final write, which takes the name out of the record of withdrawals. The withdrawal SHALL be complete, the name released, the completion logged and the operator's call answered as complete only when that write is durably written. Until then the controller SHALL keep the name claimed and SHALL report it as unresolved.

No other observation SHALL complete a withdrawal: not an agreement seen before the write, and not the passing of time. The controller SHALL go on observing until the withdrawal is complete. The operator's call SHALL return complete or held when it reached one within its wait, and pending otherwise, except that under a value reported as unreadable or as lost it SHALL return an error (amend 8, second text), and that it SHALL return an error and not pending where the withdrawal is not known to be durable when the wait ends, or was not made; the error SHALL tell a withdrawal of which it is not known whether it was made from one that was not written, and neither is a complete withdrawal (texts, 2026-12-30; bead mjolnir-08hs.23).


The gateway SHALL begin a turn only under the configuration in which the name was chosen, so that a choice followed by a hand-over begins nothing, also when the name is declared as before, and SHALL report the list in force, the declarations and the running turn of one answer from one state. It SHALL report a turn that has begun as running in every answer until the turn ends, and the turn SHALL keep its origin, a request or the base configuration, while its method MAY change.

#### Scenario: A delayed reload
- GIVEN the gateway reports list `A` without `b.example.com`, a reload that read list `B` with it has not yet taken effect, and the operator withdraws `b.example.com`
- WHEN the controller observes the gateway before and after the delayed reload takes effect
- THEN neither observation completes the withdrawal
- AND with no declaration of the base configuration for the name, the final write is permitted only by an answer that reports the digest of the controller's file and has no entry for `b.example.com`, and the withdrawal completes when that write is durably written
- AND until then a `POST /api/certs/issue` for `b.example.com` is refused, on the request path and on the old path

#### Scenario: A turn is still running
- GIVEN the gateway agrees on the file without the name, and an order begun under the earlier list is still open for it
- WHEN the controller observes the gateway
- THEN the withdrawal is not complete
- AND the certificate of that turn is not stored, and the first answer after the turn ended is judged as any other: with agreement, a durable file and an idle entry that the pin or a domain declares with an issuer it is held, with another turn running or no agreement it waits, and with no entry, or one that is manual or reserved, the final write is made and the withdrawal completes when it is durably written

#### Scenario: The controller restarts during a withdrawal
- GIVEN a withdrawal whose write succeeded and whose completion was not seen, and the controller is restarted
- WHEN it starts
- THEN the name is still refused where a request would be added and on the old path
- AND the first answer that is clear permits the final write, with no further call

#### Scenario: A concurrent request
- GIVEN a withdrawal of `b.example.com` that is not complete, and neither the base configuration on disk nor the running gateway declares the name
- WHEN its owner issues a certificate for it while it is on the store allow-list
- THEN the status is 409 and the error is `certificate_withdrawal_in_progress`
- AND the name is not among the requested names of the file

#### Scenario: The gateway cannot be asked
- GIVEN the query socket does not answer, and a name is withdrawn
- WHEN an hour passes
- THEN the withdrawal is still reported as not complete, with no answer as the reason, and the name is still claimed

#### Scenario: A gateway from before this change
- GIVEN a running gateway that answers the `certificates` request with `bad_request`, and a name is withdrawn
- WHEN the controller observes the gateway and its file is durably written
- THEN the final write is made, whatever the base configuration declares, and the withdrawal is complete when it is durably written

#### Scenario: Durability is owed
- GIVEN the directory sync of the withdrawal's write failed, and the gateway agrees on the new bytes
- WHEN the controller observes the gateway
- THEN the withdrawal is not complete
- AND once the sync has succeeded, a clear answer permits the final write

#### Scenario: The base configuration also declares the name (amend 7)
- GIVEN `b.example.com` is requested and off the store allow-list, an apex of the base configuration declares it with `http-01`, and the operator withdraws it
- WHEN the gateway agrees on the file without the request and reports the name declared by the base configuration, with no turn running
- THEN the operator's call reports the name as held for the base configuration, and the status no longer reports it as outranked
- AND the name is still recorded as being withdrawn in the file, and a `POST /api/certs/issue` for it is refused with `409 name_has_certificate_request`

#### Scenario: The base issuer starts after the answer (amend 7)
- GIVEN that name, held, and an answer that showed it idle
- WHEN the gateway starts an order for it under the base configuration and holds it open, and the owner posts the name to `/api/certs/issue`
- THEN the status is 409 and no one-shot issue starts

#### Scenario: The base declaration is removed (amend 7)
- GIVEN that name, held, with an order of the base configuration still open
- WHEN the declaration is removed from the base configuration and the gateway reloaded
- THEN the name stays claimed and is reported with a turn still running while the gateway reports that turn, and an operator's call made then answers that the withdrawal is pending when its wait ends with no other outcome reached
- AND on the first answer that agrees and shows no declaration with an issuer and no turn for it the name is taken out of the record of withdrawals, and when that write is durably written the withdrawal is complete and the next `POST /api/certs/issue` for it starts the one-shot issue

#### Scenario: The final write is not durable (amend 7)
- GIVEN a name whose last evidence was seen, the file renamed without it, and the directory sync of that write failed
- WHEN the controller's process for the requests file is restarted, publishes its names, and its repair of the sync fails again
- THEN a `POST /api/certs/issue` for the name is refused and the status reports the name as unresolved
- AND after a sync has succeeded, the file still being the one without the name (amend 8, fourth text), the name is released and the same call starts the one-shot issue


#### Scenario: An apex removed on disk and not yet reloaded (amend 7)
- GIVEN `b.example.com`, held for the base configuration and on the store allow-list, and the apex that declared it is removed from the base file while the gateway has not reloaded
- WHEN its owner posts it to `/api/certs/issue`
- THEN the status is 409 and the error is `certificate_withdrawal_in_progress`, and no request is added
- AND before the apex was removed from the file the same call added no request and reported what the gateway serves

#### Scenario: The controller restarts while a name is held (amend 7)
- GIVEN that name, held, and the controller's process for the requests file is restarted
- WHEN the name, taken off the store allow-list, is posted to `/api/certs/issue` before the new process has published a resolved value, and again after it has and before the gateway has been asked again
- THEN the first answer is `503 certificate_requests_unresolved`, and the second is 409 with the error `name_has_certificate_request`
- AND the first answer that agrees, with the file durable, and shows the declaration idle reports the name as held again and the file is not written

### Requirement: The previous gateway serves a store this change has written
Every file this change adds to the gateway's state directory or beside the base configuration SHALL be one that the gateway build deployed before this change ignores. That build SHALL start on such a state, SHALL serve every single-name bundle in the store while ACME is enabled, and SHALL create no order for a name it did not order before.

#### Scenario: The previous binary on a store with a requested name
- GIVEN a state directory holding a requested name's bundle with its authority and provenance records and the store lock file, and a requests file beside the base configuration
- WHEN the previous gateway build starts on it with the unchanged base configuration
- THEN it starts, serves that name's certificate for its server name, and serves every other certificate as before
- AND it creates no order for that name
