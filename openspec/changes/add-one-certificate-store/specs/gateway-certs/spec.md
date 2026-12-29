# gateway-certs

Deltas of `add-one-certificate-store`. "The store" is the per-name
directory tree under `<state>/acme/names/`. "The requests file" is
`cert-requests.json` beside the base configuration. "The pin" is
`[acme].domains`. Design: [`design.md`](../../design.md).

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
The DNS-01 names SHALL be each `[[domain]]` suffix, its one-label wildcard when enabled, and the hostname of each base `[[route]]` and `[[alias]]`, leaving out every name of an apex whose `certificates` is not `"dns-01"` and every name that has a base `[[cert]]`. The pin, when set, SHALL replace that list and SHALL be the DNS-01 names exactly, whatever `certificates` and `[[cert]]` say. Entries in `gateway.d` SHALL NOT add a name. An exact name SHALL be ordered even when a wildcard covers it.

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
- GIVEN twelve `[[domain]]` blocks of which eight have `certificates = "http-01"` and one `"none"`, the base routes of production, and no pin
- WHEN names are computed
- THEN the DNS-01 names are the six formerly pinned names and the five exact names under the wildcard apex
- AND no name in a zone the token cannot write is among them

## REMOVED Requirements

### Requirement: Edits to the gateway config are serialized
<!-- base: 8d6c2afc16005d00a81f92ae789cd4b79d802881 openspec/specs/gateway-certs/spec.md -->
Replaced by "The controller does not write the base gateway configuration": with no controller edit of that file there is nothing left to serialize.

## ADDED Requirements

### Requirement: Every wanted name has one declared issuer
The gateway's loader SHALL give each name at most one issuer, by the first rule that applies: `dns-01` when the pin lists it; `manual` when a base `[[cert]]` has that host; the `certificates` value of its apex when the base configuration yields the name for that apex; `http-01` when the requests file lists it. A name listed in the requests file that an earlier rule covers SHALL keep the issuer of the earlier rule. The gateway SHALL order a certificate for a name only through its declared issuer, and SHALL order nothing for a `manual` name or a name with no issuer.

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

### Requirement: A domain names the issuer of its names
`[[domain]]` SHALL accept `certificates` with the values `"dns-01"`, `"http-01"` and `"none"`, and SHALL treat an absent key as `"dns-01"`. With `"http-01"` the suffix and the hostname of each base `[[route]]` and `[[alias]]` under it SHALL be HTTP-01 names and its wildcard SHALL NOT be ordered. With `"none"` those names SHALL have no issuer. The key SHALL NOT change routing. Any other value SHALL be refused by the loader.

#### Scenario: HTTP-01 apex
- GIVEN a `[[domain]]` for `example.org` with `fallthrough = "iroh"`, `certificates = "http-01"` and a base alias `zine.example.org`
- WHEN the gateway reloads
- THEN certificates for `example.org` and `zine.example.org` are ordered over HTTP-01
- AND no order is created for `*.example.org`
- AND an unmatched name under the apex is still routed to Iroh

#### Scenario: Unknown value
- GIVEN a `[[domain]]` with `certificates = "tls-alpn"`
- WHEN `mjolnir-gateway config check` runs
- THEN it exits non-zero

### Requirement: The store records the issuer of each certificate
Each name's directory in the store SHALL record the issuer that may replace its certificate, as `dns-01` or `http-01`; a directory without a record SHALL be `dns-01`. The record SHALL be durable before the first attempt record of an HTTP-01 name and before an adopted bundle is written. An issuer SHALL replace a bundle recorded under another issuer only when the base configuration declares it the issuer of that name. A name whose only declaration is the requests file SHALL NOT be ordered while its directory is recorded under another issuer; its certificate SHALL keep being served. A record that cannot be read, or holds another word, SHALL stop every issuer from ordering that name.

#### Scenario: A requested name is held
- GIVEN the store holds a bundle for `api.example.net` with no record, and the base configuration no longer declares that name
- WHEN the requests file lists `api.example.net` and the issuance pass runs
- THEN no order is created
- AND the bundle bytes are unchanged and the certificate is still served
- AND after an operator removes that directory and reloads, the name is ordered over HTTP-01

#### Scenario: The operator reassigns a name
- GIVEN a stored HTTP-01 certificate for `example.org` and the operator changes its apex to `certificates = "dns-01"`
- WHEN the name is due
- THEN the DNS-01 issuer orders it and the record reads `dns-01`
- AND the earlier certificate is served until the new one is stored

#### Scenario: Crash before the bundle
- GIVEN the gateway is stopped after the record and the attempt record of a new HTTP-01 name are written and before its certificate is stored
- WHEN it starts again
- THEN the directory has a record of `http-01` and no bundle
- AND the name is ordered again only after its recorded wait

#### Scenario: Unreadable record
- GIVEN a name whose record holds an unknown word
- WHEN the issuance pass runs
- THEN no issuer orders it
- AND its stored certificate is still served

### Requirement: The gateway issues HTTP-01 certificates into the store
The gateway's issuer SHALL order HTTP-01 names itself, answer the challenge from the running gateway, and store the certificate in the store. It SHALL answer a challenge token only while the order for it is open. It SHALL NOT need the Cloudflare token for an HTTP-01 name. Issuing or renewing an HTTP-01 name SHALL NOT write the base configuration, a drop-in, or any file outside the gateway's state directory.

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
- AND after the attempt ends the same request returns 404

#### Scenario: No Cloudflare token
- GIVEN the Cloudflare token file is missing
- WHEN the issuance pass runs with one DNS-01 name and one HTTP-01 name due
- THEN the HTTP-01 name receives its certificate
- AND no order is created for the DNS-01 name

### Requirement: Certificate requests arrive in one file
The gateway SHALL read requested names from the requests file at startup and on reload. It SHALL accept at most 1 MiB and at most 1,000 names, and SHALL skip any name that is not a canonical lowercase hostname of at most 253 bytes without a wildcard. A missing file SHALL be an empty list. A file that cannot be read or parsed SHALL NOT prevent startup or a reload: at startup the list SHALL be empty, and on reload the previous list SHALL stay in force while routes are published as usual. The file SHALL NOT be part of the configuration digest.

#### Scenario: Unparseable file on reload
- GIVEN the gateway runs with two requested names
- WHEN the requests file is replaced by bytes that are not JSON, a route is added to a drop-in, and the gateway reloads
- THEN the new route is live and `applied-config` holds the new digest
- AND the two names are still wanted

#### Scenario: Unparseable file at startup
- GIVEN a requests file that is not JSON
- WHEN the gateway starts
- THEN it serves its stored certificates and orders no requested name

#### Scenario: Hostile names
- GIVEN a requests file listing `../x`, `a/b`, `UPPER.example.com`, `*.example.com` and `a.example.com.`
- WHEN the gateway reloads
- THEN no order is created for any of them
- AND no file or directory is created outside the store's name directories

#### Scenario: A request does not disturb a route publication
- GIVEN a configuration digest `D`
- WHEN a name is added to the requests file and the gateway reloads
- THEN `applied-config` still holds `D`

### Requirement: Orders for requested names are bounded
In one pass the issuer SHALL take names the base configuration declares first, then renewals of requested names, then requested names that have no certificate. It SHALL create at most ten orders in any sixty minutes for requested names that have no certificate.

#### Scenario: Many new requests
- GIVEN twelve newly requested names and one base-declared name that is due
- WHEN the issuance pass runs
- THEN the base-declared name is ordered first
- AND ten of the requested names are ordered and two wait

### Requirement: A store directory belongs to one name
The directory of a name in the store SHALL be derived from the name so that two different names never share a directory and the directory maps back to the name.

#### Scenario: Repeated hyphens
- GIVEN the names `a--b.example.com` and `a-b.example.com`
- WHEN both are issued
- THEN each has its own directory and its own certificate

### Requirement: The controller does not write the base gateway configuration
The controller SHALL NOT write or edit `gateway.toml`, SHALL NOT order certificates, and SHALL NOT read or write a private key of the gateway. To obtain a certificate it SHALL add the name to the requests file, which one controller process owns and replaces whole, and reload the gateway. It SHALL refuse a name the base configuration declares, unless the name is already requested, with `409 name_managed_by_gateway`, and SHALL write nothing when the gateway does not report HTTP-01 support (`503 certificate_requests_unsupported`) or the file is full (`503 certificate_requests_full`).

#### Scenario: Custom domain
- GIVEN an app with custom domain `shop.example.com`
- WHEN its owner issues a certificate
- THEN `shop.example.com` is in the requests file
- AND `gateway.toml` has the bytes it had before

#### Scenario: Operator name
- GIVEN the gateway reports `sites.example.net` as declared by the base configuration, and no request for it exists
- WHEN an app owner who bound that name issues a certificate
- THEN the status is 409 and the error is `name_managed_by_gateway`
- AND the requests file is unchanged and the gateway is not reloaded

#### Scenario: Concurrent requests
- GIVEN fifty requests for fifty different names arrive together
- WHEN all have returned
- THEN the requests file lists all fifty

#### Scenario: Older gateway
- GIVEN `config check` does not report `"http01": true`
- WHEN a certificate is issued
- THEN the status is 503 and the error is `certificate_requests_unsupported`
- AND no requests file is written

### Requirement: The controller reports a certificate when the gateway serves it
The controller SHALL take "a certificate is served for this host" from the running gateway, through the `certificates` operation of its query socket (capability `gateway-serving-query`), and from nowhere else. After adding a request it SHALL wait at most 120 seconds: when the gateway serves a usable certificate for exactly that name it SHALL return 200 with `status` `installed`, or `unchanged` when it was served before the request, and `not_after`; when the gateway reports that the attempt failed it SHALL return `500 cert_issue_failed`; otherwise it SHALL return 202 with `status` `pending` and a null `not_after`. The request SHALL stay in the file in every case. `cert_present` in a domain status SHALL be true only when the gateway serves a usable certificate that covers the host, and SHALL be null when the gateway cannot be asked.

#### Scenario: Served
- GIVEN the gateway stores and serves the certificate twenty seconds after the reload
- WHEN the issue request is waiting
- THEN it returns 200 with `status` `installed` and the certificate's `not_after`

#### Scenario: Not yet served
- GIVEN the gateway has not stored a certificate after 120 seconds and reports no failure
- WHEN the wait ends
- THEN the response is 202 with `status` `pending`
- AND the name is still in the requests file

#### Scenario: Refused by the CA
- GIVEN the gateway reports that the attempt for the name failed
- WHEN the issue request is waiting
- THEN it returns 500 with error `cert_issue_failed`
- AND the name is still in the requests file

#### Scenario: Gateway cannot be asked
- GIVEN the query socket does not answer
- WHEN a domain status is read
- THEN the status is 200 and `cert_present` is null

### Requirement: The configuration check reports issuers
`mjolnir-gateway config check --json` SHALL report `http01`, true when the gateway will order requested names, and `certificates`, one entry for each name with a declared issuer giving the name, the issuer and whether the pin, a `[[cert]]`, a `[[domain]]` or a request declared it. `names` SHALL be the DNS-01 names. The object's `version` SHALL stay 1. `--requests FILE` SHALL substitute a candidate requests file.

#### Scenario: Outranked request
- GIVEN a base `[[cert]]` for `shop.example.com` and a requests file that lists it
- WHEN `config check --json` runs
- THEN `certificates` has one entry for `shop.example.com`, with issuer `manual` declared by `cert`

### Requirement: Existing certificates are adopted by copy
`mjolnir-gateway cert adopt plan` SHALL list every base `[[cert]]` with the issuer its host would have if the block were removed and a verdict, and SHALL write nothing. `cert adopt apply` SHALL copy a certificate into the store, recorded as `http-01`, only when it is valid now, its only name is the host, its key matches, and the host's issuer after removal is `http-01`. It SHALL NOT replace a different certificate already in the store, and SHALL NOT change or delete the files of the block, the configuration, or any other file that existed before it ran. A second run SHALL change nothing. `cert adopt verify` SHALL fail, naming the host, for every block removed in a candidate configuration whose certificate is not in the store or whose name has no issuer in the candidate.

#### Scenario: Adoption
- GIVEN a `[[cert]]` for a requested name with a valid single-name certificate
- WHEN `apply` runs and the gateway reloads with the block removed
- THEN the same certificate is served for that name
- AND the files of the block have the bytes and modification time they had before

#### Scenario: Undo
- GIVEN the block of an adopted name has been removed
- WHEN the saved configuration with the block is restored and the gateway reloads
- THEN the same certificate is served for that name

#### Scenario: Not adoptable
- GIVEN `[[cert]]` blocks holding a certificate with several names, a wildcard host, an expired certificate, and a host with no issuer after removal
- WHEN `apply` runs
- THEN none of them is copied
- AND `plan` gives the reason for each

#### Scenario: Killed in the middle
- GIVEN `apply` is killed after the record of one name is written and before its bundle, with other rows still to do
- WHEN `apply` runs again
- THEN every adoptable certificate is in the store with a record of `http-01`
- AND at no moment did the store hold an adopted bundle without its record

#### Scenario: Another certificate is already stored
- GIVEN the store holds a different certificate for the host of a block
- WHEN `apply` runs
- THEN that row is refused and reported
- AND the stored bundle is unchanged

#### Scenario: Block removed too early
- GIVEN a candidate configuration without the block of a name that was not adopted
- WHEN `verify --candidate` runs
- THEN it exits non-zero and names that host
