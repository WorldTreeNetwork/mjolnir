# gateway-certs

Deltas of `add-one-certificate-store`. "The store" is the per-name
directory tree under `<state>/acme/names/`. "The requests file" is
`cert-requests.json` beside the base configuration. "The pin" is
`[acme].domains`. "Authority" is the store's record of who may replace a
name's certificate; "provenance" is its record of what produced the
certificate stored now. Design: [`design.md`](../../design.md).

## MODIFIED Requirements

### Requirement: One ACME certificate per name
<!-- base: 8d6c2afc16005d00a81f92ae789cd4b79d802881 openspec/specs/gateway-certs/spec.md -->
When ACME is enabled, each DNS-01 name whose zone the token can see, and each HTTP-01 name, SHALL have its own certificate, ordered by the gateway's issuer and kept as one file holding key and chain in that name's directory of the store. Failure for one name SHALL NOT prevent issuance, renewal or serving for another, whichever issuer either has, and SHALL delay the names after it by at most five minutes per pass. A failed issue SHALL leave the certificate that is being served in place.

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
- AND the name waits at least one hour before its next order

#### Scenario: A failing HTTP-01 name does not starve the others
- GIVEN three HTTP-01 names are due and the CA refuses the first
- WHEN the issuance pass runs
- THEN the second and the third receive their certificates in that pass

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
The gateway SHALL confirm the DNS zone for a DNS-01 name before it creates an ACME order for it. When the zone is not visible it SHALL skip that name and check again on the next reload. An HTTP-01 name SHALL NOT need a zone, the Cloudflare token, or any request to Cloudflare, and a pass in which the token cannot be read SHALL skip the DNS-01 names only.

#### Scenario: Foreign zone
- GIVEN a DNS-01 apex whose zone the token cannot see
- WHEN issuance runs
- THEN no ACME order is created for it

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

## REMOVED Requirements

### Requirement: Edits to the gateway config are serialized
<!-- base: 8d6c2afc16005d00a81f92ae789cd4b79d802881 openspec/specs/gateway-certs/spec.md -->
Replaced by "The controller does not write the base gateway configuration": with no controller edit of that file there is nothing left to serialize.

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
Each name's directory in the store SHALL record its authority as one of `dns-01`, `http-01` (a name the base configuration declares) and `request` (a name in the requests file). A directory that holds a bundle and no record SHALL be read as `dns-01`. A directory that holds neither SHALL be unclaimed, like a name with no directory. A record that cannot be read, or holds anything else, SHALL block every issuer from ordering that name. An issuer SHALL write its authority durably before the first attempt record of a name it claims. A name whose only declaration is the requests file SHALL NOT be ordered while its authority is `dns-01` or `http-01`. Authority SHALL be the only record a decision to order, transfer or hold reads. In every one of these cases the stored certificate SHALL keep being served.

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
- AND the name is ordered again only after its recorded wait

#### Scenario: Unreadable record
- GIVEN three names whose authority record is, in turn, not readable, an unknown word, and larger than 64 bytes
- WHEN the issuance pass runs
- THEN no issuer orders any of them and each is reported as blocked
- AND their stored certificates are still served

### Requirement: Authority moves without losing the served certificate
An issuer SHALL take over a name recorded under another authority only when the base configuration declares it the issuer of that name; it SHALL rewrite the authority durably before its order, and SHALL NOT remove or rewrite the bundle. When the authority cannot be written, the name SHALL NOT be ordered in that pass and SHALL be tried again in the next. `mjolnir-gateway cert authority set <name> <authority>` SHALL replace the authority record of an existing name directory and nothing else. A reload SHALL take effect before the next order starts. An attempt in flight when the declaration or the authority of its name changes SHALL finish, and its certificate SHALL be stored only if the newest loaded configuration and the authority record both still name that issuer; otherwise the certificate SHALL be dropped. The certificate served for the name SHALL be the incumbent until a newer valid certificate for that single name is stored.

#### Scenario: The operator reassigns a name and the first order is refused
- GIVEN a stored certificate for `example.org` with authority `http-01`, and the operator changes its apex to `certificates = "dns-01"` and reloads
- AND the CA refuses the DNS-01 order
- WHEN the pass has run and the gateway is restarted
- THEN the authority reads `dns-01`
- AND the earlier certificate is served, with the same bundle bytes
- AND when the operator changes the apex back to `"http-01"`, the authority returns to `http-01` and the name is renewed over HTTP-01 when due

#### Scenario: A reload while an order is open
- GIVEN an HTTP-01 order for `example.org` is open
- WHEN the operator changes its apex to `certificates = "dns-01"`, the gateway reloads, and the order then completes
- THEN the certificate from that order is not stored
- AND the earlier certificate is still served
- AND the next order for the name is a DNS-01 order

#### Scenario: Queued work follows the reload
- GIVEN a pass with three requested names waiting behind an open order, and a reload that removes the third from the requests file
- WHEN the pass continues
- THEN no order is created for the third

#### Scenario: A held name is handed over
- GIVEN a held requested name with a served certificate and authority `dns-01`
- WHEN the operator runs `cert authority set <name> request` and the certificate is due
- THEN the name is ordered over HTTP-01
- AND the earlier certificate is served until the new one is stored, and stays if the order fails

#### Scenario: The authority cannot be written
- GIVEN a name the base configuration reassigns, in a directory where the record cannot be replaced
- WHEN the issuance pass runs
- THEN no order is created for it and it is reported as blocked
- AND its stored certificate is still served
- AND the next pass tries the transfer again

### Requirement: The store records what produced each stored certificate
The store SHALL record, keyed by the fingerprint of the leaf, whether a stored certificate was obtained by the issuer under `dns-01`, `http-01` or `request`, or adopted from a `[[cert]]` block. The gateway SHALL report that provenance only for a certificate whose fingerprint equals a recorded one, and SHALL report `unknown` otherwise. Provenance SHALL NOT take part in any decision to order, transfer, hold or adopt.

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
The gateway SHALL read requested names from the requests file at startup and on reload. It SHALL accept at most 1 MiB and at most 1,000 names, SHALL treat a `version` other than 1 as an unreadable file, and SHALL skip any name that is not a canonical lowercase hostname of at most 253 bytes without a wildcard while keeping the valid names around it. A missing file SHALL be an empty list. A file that cannot be read or parsed SHALL NOT prevent startup or a reload: at startup the list SHALL be empty, and on reload the previous list SHALL stay in force while routes are published as usual. The file SHALL NOT be part of the configuration digest. The gateway SHALL report the SHA-256 of the bytes of the file it last accepted, and, when the last read was refused, that it was.

#### Scenario: Unparseable file on reload
- GIVEN the gateway runs with two requested names
- WHEN the requests file is replaced by bytes that are not JSON, a route is added to a drop-in, and the gateway reloads
- THEN the new route is live and `applied-config` holds the new digest
- AND the two names are still wanted
- AND the gateway reports the digest of the earlier file and that the last read was refused

#### Scenario: Unparseable file at startup
- GIVEN a requests file that is not JSON
- WHEN the gateway starts
- THEN it serves its stored certificates and orders no requested name

#### Scenario: Hostile names among valid ones
- GIVEN a requests file listing `../x`, `a/b`, `UPPER.example.com`, `*.example.com`, `a.example.com.` and the valid name `ok.example.com`
- WHEN the gateway reloads
- THEN `ok.example.com` is wanted and no order is created for any of the others
- AND no file or directory is created outside the store's name directories

#### Scenario: Size and version
- GIVEN, in turn, a file of exactly 1 MiB, a file one byte larger, a file with `version` 2, and a file with 1,001 valid names
- WHEN the gateway reloads on each
- THEN the first is accepted, the second and third leave the previous list in force, and the fourth yields the first 1,000 names

#### Scenario: A request does not disturb a route publication
- GIVEN a configuration digest `D`
- WHEN a name is added to the requests file and the gateway reloads
- THEN `applied-config` still holds `D`
- AND the gateway reports the digest of the new requests file

### Requirement: The issuer takes work in a stated order
Within a pass the issuer SHALL try each name at most once and SHALL choose the next name again after every attempt, from the newest loaded configuration: first the names the base configuration declares, those without a usable certificate before the others and then by soonest expiry; then renewals of requested names by soonest expiry; then requested names that have no certificate, in the order of the requests file, starting after the last such name it ordered and wrapping at the end. One order SHALL run at a time.

#### Scenario: Operator names and renewals first
- GIVEN twelve newly requested names, one requested name due for renewal and one base-declared name that is due
- WHEN the issuance pass runs
- THEN the base-declared name is ordered first and the renewal second

#### Scenario: A renewal that becomes due during a pass
- GIVEN a pass that is ordering first certificates for requested names, with one order open
- WHEN the certificate of another requested name enters its renewal lead
- THEN the order after the open one is that renewal

#### Scenario: The tail of the list gets its turn
- GIVEN twenty-five requested names without a certificate, of which the second is refused by the CA every time
- WHEN three sixty-minute windows have passed in one process
- THEN every one of the twenty-five has been ordered at least once
- AND the second name was ordered again only after the names behind it had their turn

### Requirement: The issuer wakes for work that becomes due
After a pass the issuer SHALL start the next one no later than 60 seconds after the earliest of: the pass interval; the instant a wanted certificate enters its renewal lead; the end of the recorded wait of a due name; the instant a place for a first certificate becomes free when such work was deferred; the end of an account wait. A renewal that becomes due SHALL be ordered within ten minutes plus five minutes for each due name ahead of it in the stated order.

#### Scenario: A renewal becomes due while the issuer sleeps
- GIVEN an idle issuer with a pass interval of twelve hours and a requested name whose certificate enters its renewal lead one hour from now
- WHEN that instant passes, with no reload
- THEN an order for that name is created within ten minutes

#### Scenario: Deferred first certificates
- GIVEN twelve newly requested names, of which ten were ordered and two deferred
- WHEN sixty minutes have passed since the first of the ten orders, with no reload
- THEN the two deferred names are ordered within ten minutes

#### Scenario: A failed name is tried when its wait ends
- GIVEN a name whose order failed and whose recorded wait is one hour
- WHEN the hour has passed, with no reload
- THEN the name is ordered again within ten minutes, and not before the hour

### Requirement: First certificates for requested names are limited within one process lifetime
Within the lifetime of one gateway process, the issuer SHALL create at most ten orders in any sixty minutes for requested names that have no certificate. An order SHALL count when it is created, whatever its outcome. This count SHALL NOT be promised across a restart: after a restart the bound on any one name is its recorded wait of at least one hour.

#### Scenario: Many new requests
- GIVEN twelve newly requested names
- WHEN the issuance pass runs
- THEN ten of them are ordered and two are reported as deferred

#### Scenario: A timeout uses a place
- GIVEN ten newly requested names, the first of which never completes its order
- WHEN the pass has run
- THEN the first attempt ended at its five-minute limit, the other nine were ordered, and no place is left in that sixty minutes

#### Scenario: A restart
- GIVEN ten first orders were created and the gateway is restarted, with five more requested names that were never tried
- WHEN the first pass after the restart runs
- THEN the five are ordered
- AND none of the ten earlier names that still lack a certificate is ordered before its recorded wait ends

### Requirement: An account failure is not a name's failure
When the ACME account cannot be opened or registered, the issuer SHALL order no name until the account's wait ends, SHALL NOT write or lengthen the attempt record of any name, SHALL NOT use a place for a first certificate, and SHALL report the state as the account's. When one order fails, only that name SHALL wait.

#### Scenario: The account cannot be registered
- GIVEN three HTTP-01 names are due and the CA refuses the account registration
- WHEN the issuance pass runs
- THEN no order is created and no attempt record exists for any of the three
- AND the gateway reports an account wait with its end, and no failure for a name
- AND when the wait ends the three names are ordered

#### Scenario: One order fails
- GIVEN the account is open and the CA refuses the order of the first of three due names
- WHEN the issuance pass runs
- THEN that name has a recorded wait and the gateway reports no account wait
- AND the other two receive their certificates

### Requirement: A store directory belongs to one name
The directory of a name in the store SHALL be derived from the name so that two different names never share a directory and the directory maps back to the name.

#### Scenario: Repeated hyphens
- GIVEN the names `a--b.example.com` and `a-b.example.com`
- WHEN both are issued
- THEN each has its own directory and its own certificate

### Requirement: The controller does not write the base gateway configuration
The controller SHALL NOT write or edit `gateway.toml`, SHALL NOT order certificates, and SHALL NOT read or write a private key of the gateway. To obtain a certificate it SHALL add the name, with the binding and the caller it was requested through, to the requests file. It SHALL take the name's declaration from one invocation of the gateway's tolerant loader and SHALL write nothing when: the name is `manual` or reserved (`409 name_managed_by_gateway`); the gateway does not report HTTP-01 support (`503 certificate_requests_unsupported`); the file is full and the name is not in it (`503 certificate_requests_full`). For a name the base configuration declares with `dns-01` or `http-01` it SHALL write no request and SHALL report what the gateway serves.

#### Scenario: Custom domain
- GIVEN an app with custom domain `shop.example.com`
- WHEN its owner issues a certificate
- THEN `shop.example.com` is in the requests file with binding `app`, that app, and that caller
- AND `gateway.toml` has the bytes it had before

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

#### Scenario: Concurrent requests
- GIVEN fifty requests for fifty different names arrive together
- WHEN all have returned
- THEN the requests file lists all fifty

#### Scenario: Older gateway
- GIVEN a gateway binary that does not know `config classify --json`
- WHEN a certificate is issued
- THEN the status is 503 and the error is `certificate_requests_unsupported`
- AND no requests file is written

#### Scenario: Full file, name already in it
- GIVEN a requests file with 1,000 names, one of them `shop.example.com`
- WHEN the owner of `shop.example.com` issues a certificate again
- THEN the status is not 503
- AND the requests file has the bytes it had before

### Requirement: A certificate request reaches the running gateway
One controller process SHALL own the requests file and SHALL replace it whole and durably: the new file synced before the rename and its directory after it. A replacement that is not durable SHALL be reported to the caller as an error (`503 certificate_requests_unwritable`). When the file cannot be read, is not valid, has an unsupported version, or has a row the controller cannot understand, the controller SHALL write nothing to it and SHALL refuse requests and withdrawals with `503 certificate_requests_unreadable`. At start, after every change, and repeatedly while they differ, the controller SHALL compare the digest of its file with the digest the running gateway reports and SHALL reload the gateway until they are equal; a withdrawal SHALL be retried the same way. A request for a name already in the file SHALL start that comparison.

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

#### Scenario: A file the controller cannot understand
- GIVEN, in turn, a requests file that is not JSON, one with `version` 2, and one with a row that has no `name`
- WHEN a certificate is issued for a new name
- THEN the status is 503 and the error is `certificate_requests_unreadable`
- AND the file has the bytes it had before

#### Scenario: The directory cannot be synced
- GIVEN the sync of the directory fails after the rename
- WHEN a certificate is issued for a new name
- THEN the status is 503 and the error is `certificate_requests_unwritable`
- AND the controller's list is what the file on disk holds

### Requirement: The controller reports a certificate when the gateway serves it
The controller SHALL take "a certificate is served for this host" from the running gateway, through the `certificates` operation of its query socket, and from nowhere else. It SHALL read that operation only through the one socket reader capability `gateway-serving-query` defines, with that reader's check of the answering peer, its deadline and its bounds unchanged, and SHALL treat an answer from a peer that is not the gateway service, a reply that fails its checks, a missing socket, and a gateway that answers `bad_request` because it lacks the operation, alike as no answer. The setting that selects how a publication is confirmed SHALL NOT turn certificate reads off. It SHALL count a host as served only when the gateway's TLS listener is bound and the listener would select a usable certificate that covers the host. Before it adds a request it SHALL ask the gateway once and keep whether the name is already served exactly, the gateway's instance and the issuer's attempt number. After admission it SHALL wait at most 120 seconds and return: 200 with `status` `unchanged` when the name was served exactly before; 200 with `status` `installed` and `not_after` when the gateway comes to serve a certificate selected for exactly that name; `500 cert_issue_failed`, with the gateway's one word for the kind of failure as `reason` and no text of the CA, when the gateway reports a failed attempt for the name that is newer than the one it noted, by instance and attempt number; otherwise 202 with `status` `pending` and a null `not_after`. Without the earlier answer it SHALL NOT return `cert_issue_failed`. The request SHALL stay in the file in every case. `not_after` SHALL be a string in the form the API returned before this change. `cert_present` SHALL stay a boolean wherever it was one: true only when the host is served, false otherwise, including when the gateway cannot be asked; a new field `cert_state` SHALL be `served`, `absent` or `unknown`.

#### Scenario: Served
- GIVEN the gateway stores and serves the certificate twenty seconds after the reload
- WHEN the issue request is waiting
- THEN it returns 200 with `status` `installed` and the certificate's `not_after` as a string

#### Scenario: Already served
- GIVEN the gateway serves a certificate selected for exactly `shop.example.com` before the request
- WHEN its owner issues a certificate
- THEN the status is 200 and `status` is `unchanged`

#### Scenario: Not yet served
- GIVEN the gateway has not stored a certificate after 120 seconds and reports no failure
- WHEN the wait ends
- THEN the response is 202 with `status` `pending`
- AND the name is still in the requests file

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

#### Scenario: A catalog without a listener
- GIVEN a gateway whose configuration has no TLS listener and whose store holds a certificate for the host
- WHEN a domain status is read
- THEN `cert_present` is false and `cert_state` is `absent`

#### Scenario: Gateway cannot be asked
- GIVEN the query socket does not answer
- WHEN a domain is set and its status is read
- THEN both answers have status 200, `cert_present` false and `cert_state` `unknown`
- AND the `mj` client built before this change prints the answer without an error

#### Scenario: A gateway that lacks the operation
- GIVEN a running gateway that answers the `certificates` request with `bad_request`
- WHEN a certificate is issued for a new name and a route is published
- THEN the issue returns 202 with `status` `pending`, with the name in the requests file
- AND the publication is confirmed through the socket, not by inference

#### Scenario: The publication setting is off
- GIVEN the setting that selects how a publication is confirmed is `off`, and the gateway serves a certificate for a host
- WHEN the status of that host's domain is read
- THEN `cert_present` is true and `cert_state` is `served`

### Requirement: New certificate installs can be frozen
The controller SHALL have a setting with the values `open` and `frozen`. It SHALL treat an unset value as `open`, and a value that is set and is neither word as `frozen`. The running controller SHALL report the value in force in its own process to the operator. While frozen it SHALL refuse a certificate request for a name that is not in the requests file and that the base configuration does not declare, with `503 certificate_installs_frozen` and a message that says existing certificates keep being served and renewed; it SHALL write nothing for that name; it SHALL NOT withdraw a request; and it SHALL answer for every other name as when open.

#### Scenario: A new name during the freeze
- GIVEN installs are frozen and `new.example.com` is an app's custom domain with no request
- WHEN its owner issues a certificate
- THEN the status is 503 and the error is `certificate_installs_frozen`
- AND the requests file has the bytes it had before

#### Scenario: A name that already has a request
- GIVEN installs are frozen and `shop.example.com` is in the requests file and served
- WHEN its owner issues a certificate
- THEN the status is 200 and `status` is `unchanged`

#### Scenario: The setting is missing
- GIVEN the setting is not set
- WHEN a certificate is issued for a new name
- THEN the name is added to the requests file
- AND the running controller reports `open`

#### Scenario: The setting is misspelt
- GIVEN the setting holds `frozzen`
- WHEN the controller starts and a certificate is issued for a new name
- THEN the status is 503 and the error is `certificate_installs_frozen`
- AND the running controller reports `frozen` and has logged the value as an error

#### Scenario: The handoff asks the running controller
- GIVEN the environment file holds `frozen` and the controller was started before that line was added
- WHEN the operator asks the running controller for its mode
- THEN it reports `open`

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
- GIVEN the twelve `[[domain]]` blocks and base routes of production with the keys of the rollout, and the pin
- WHEN `config check --json` runs
- THEN `certificates` has a row for each of the 22 names the base configuration yields

#### Scenario: One host, tolerant loader
- GIVEN a base configuration with a requested name `blog.example.com` and a drop-in that does not parse
- WHEN `config classify --json blog.example.com` runs
- THEN it exits zero and reports the class, `http01` true, and issuer `http-01` declared by `request`

#### Scenario: A candidate requests file
- GIVEN a requests file on disk without `new.example.com` and a candidate file with it
- WHEN `config check --json --requests <candidate>` runs
- THEN `certificates` has a row for `new.example.com` declared by `request`

### Requirement: Every certificate the old renewal served has a renewal owner
`mjolnir-gateway cert adopt plan` SHALL list every `[[cert]]` block of the base file as written, including blocks the loader does not use, and SHALL write nothing. For each it SHALL give the issuer and authority its host would have if the block were removed, an action, whether the controller's nightly renewal served it, and its renewal owner after the handoff: the gateway's DNS-01 or HTTP-01 issuer, the operator, or none. It SHALL exit non-zero while a block the nightly renewal served has no renewal owner, unless the operator named that host as accepted. It SHALL print the earliest instant at which any listed certificate would be refused.

#### Scenario: A kept block is not a renewer
- GIVEN a `[[cert]]` with a valid single-name certificate for a host that is neither declared by the base configuration nor requested
- WHEN `plan` runs
- THEN the row's renewal owner is none and `plan` exits non-zero
- AND after a request for that host exists, the row's action is `adopt` and its renewal owner is the gateway's HTTP-01 issuer

#### Scenario: Accepted by the operator
- GIVEN that first row and `--accept-unrenewed` naming its host
- WHEN `plan` runs
- THEN it exits zero and prints the host with the date its certificate ends

#### Scenario: A block the loader skips
- GIVEN a `[[cert]]` whose host is a wildcard
- WHEN `plan` runs
- THEN the block has a row with action `keep`, the reason, and renewal owner operator

### Requirement: Existing certificates are adopted by copy
`cert adopt apply` SHALL copy a certificate into the store only when it is valid now, its only name is the host, its key matches, and the host's declaration after removal of the block is `http-01`. It SHALL create the name's directory complete, with its authority, its provenance `adopted`, and key and full chain equal to the block's files as read back through the store's reader, in one step that fails when the directory exists. It SHALL refuse, before writing anything, a name whose directory exists, except that a directory already holding the same leaf under the same authority SHALL be reported as already adopted. It SHALL report a row as failed when the result was not synced to disk. It SHALL NOT replace anything in the store, and SHALL NOT change or delete the files of the block, the configuration, or any other file that existed before it ran. `cert adopt verify` SHALL run as the gateway's user and SHALL fail, naming the host, for every block removed in a candidate configuration unless, with the requests file the gateway will read: ACME is enabled in the candidate; the name has a declared issuer whose authority the store records; the listener's selection for that host, from the candidate and the store, is the stored certificate of that exact name; and its key and full chain equal the block's.

#### Scenario: Adoption
- GIVEN a `[[cert]]` for a requested name with a valid single-name certificate
- WHEN `apply` runs and the gateway reloads with the block removed
- THEN the same certificate, with the same chain, is served for that name
- AND the files of the block have the bytes and modification time they had before

#### Scenario: Undo
- GIVEN the block of an adopted name has been removed
- WHEN the saved configuration with the block is restored and the gateway reloads
- THEN the same certificate is served for that name

#### Scenario: Not adoptable
- GIVEN `[[cert]]` blocks holding a certificate with several names, a wildcard host, an expired certificate, and a host with no declaration after removal
- WHEN `apply` runs
- THEN none of them is copied
- AND `plan` gives the reason for each

#### Scenario: Killed in the middle
- GIVEN `apply` is killed at each point between its first write and its last sync, with other rows still to do
- WHEN the store is inspected and `apply` runs again
- THEN at no point did the store hold a directory with a bundle and no authority, or part of a bundle
- AND after the second run every adoptable certificate is in the store

#### Scenario: The daemon commits first
- GIVEN `apply` has inspected a name with no directory, and the running gateway then creates that directory for an order
- WHEN `apply` reaches its publishing step
- THEN the row is refused and reported
- AND every file the gateway wrote in that directory is unchanged

#### Scenario: The same certificate under another authority
- GIVEN the store holds the block's certificate for the host, with no authority record
- WHEN `apply` runs
- THEN the row is reported as a conflict and nothing is written

#### Scenario: Another certificate is already stored
- GIVEN the store holds a different certificate for the host of a block
- WHEN `apply` runs
- THEN that row is refused and reported
- AND the stored bundle is unchanged

#### Scenario: Not synced
- GIVEN the sync of the store's directory fails
- WHEN `apply` runs
- THEN the row is reported as not durable and `apply` exits non-zero
- AND a second run with a working sync reports the row as already adopted and exits zero

#### Scenario: Block removed too early
- GIVEN a candidate configuration without the block of a name that was not adopted
- WHEN `verify --candidate` runs
- THEN it exits non-zero and names that host

#### Scenario: A candidate that would not serve the copy
- GIVEN adopted names and, in turn, a candidate with ACME disabled, and a candidate in which an adopted name's authority is held
- WHEN `verify --candidate` runs on each
- THEN it exits non-zero and names the hosts
