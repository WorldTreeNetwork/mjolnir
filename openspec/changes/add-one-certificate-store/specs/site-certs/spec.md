# site-certs

Deltas of `add-one-certificate-store`. Issuing a certificate for a site
alias or an app domain becomes a request to the gateway, and renewal
leaves the controller. "A certificate request" is an entry for the name
in the requests file that capability `gateway-certs` defines.

## MODIFIED Requirements

### Requirement: Certificate lookup prefers an app, then a live site alias
<!-- base: ef01aac31e060147a78eaf67c8bc8f3c49cfaf46 openspec/specs/site-certs/spec.md -->

`POST /api/certs/issue` SHALL normalize the fqdn the way app custom-domain
lookup already does (trim, strip one trailing dot, downcase) and SHALL
resolve it in this order:

1. A `Deploy.Registry` custom domain → the existing app issue path,
   including the owner check.
2. Else a live site alias (`SecretStore.lookup_alias/1` hit) → a
   certificate request for any caller who already passed `vms:spawn`.
3. Else `404` with error `name_not_found`.

On the site-alias branch, before the request is added, the issuer SHALL
classify the host as the gateway would. Classification `Local` or `Iroh`
SHALL return `409 host_routed_elsewhere` and SHALL NOT add a certificate
request. Classification `Reject` or `Parked` SHALL continue, because those
dispositions reach the sites resolver.

An unreadable alias index SHALL NOT be treated as a miss. Issue SHALL
return `503 alias_index_unreadable` and SHALL NOT add a certificate
request. A missing index file remains a miss. A readable alias-index file
that does not parse SHALL be unreadable.

A wildcard SHALL be refused with `400 wildcard_not_supported` before
either lookup. A `sites:publish` token SHALL be refused with `403
insufficient_scope` and SHALL NOT issue. A tombstoned alias SHALL be a
miss. On both branches issuing SHALL add a certificate request, recording
whether an app or a site alias bound the name, which one, and the caller,
and SHALL NOT order a certificate itself. The body SHALL be `fqdn`,
`status`, and `not_after`, and SHALL NOT contain a PEM: status 200 once the
gateway serves a certificate for that exact name, and status 202 with
`status` `pending` and a null `not_after` when it does not within the wait.
`not_after`, when present, SHALL be a string in the form it had before this
change.
`app_not_found` and `name_not_found` differing is an accepted existence
oracle.

#### Scenario: Site alias issues

- GIVEN a live site alias for `blog.example.com`
- AND no deployed app has that custom domain
- AND the caller passed `vms:spawn`
- AND the gateway serves the certificate within the wait
- WHEN the caller posts `{"fqdn":"blog.example.com"}` to `/api/certs/issue`
- THEN the status is 200
- AND the body has `fqdn`, `status`, and `not_after`
- AND the body has no PEM field
- AND the certificate request for `blog.example.com` records binding `site`, that site, and the caller

#### Scenario: Not served within the wait

- GIVEN a live site alias for `blog.example.com`
- AND the gateway does not serve a certificate for it within the wait
- WHEN a `vms:spawn` caller posts that fqdn to `/api/certs/issue`
- THEN the status is 202
- AND `status` is `pending` and `not_after` is null
- AND a certificate request for `blog.example.com` exists

#### Scenario: Neither binding

- GIVEN no app custom domain and no live site alias for `gone.example.com`
- WHEN a `vms:spawn` caller posts that fqdn to `/api/certs/issue`
- THEN the status is 404
- AND the error is `name_not_found`

#### Scenario: App owner wins the whole host

- GIVEN a deployed app has custom domain `shop.example.com`
- AND a live site alias also exists for `shop.example.com`
- AND the caller does not own the app
- WHEN the caller posts that fqdn to `/api/certs/issue`
- THEN the status is 404
- AND the error is `app_not_found`
- AND no certificate request is added

#### Scenario: Sites token cannot issue

- GIVEN a caller authenticated with a `sites:publish` token
- WHEN the caller posts any fqdn to `/api/certs/issue`
- THEN the status is 403
- AND the error is `insufficient_scope`

#### Scenario: Wildcard still refused

- GIVEN any caller
- WHEN the caller posts `{"fqdn":"*.example.com"}` to `/api/certs/issue`
- THEN the status is 400
- AND the error is `wildcard_not_supported`

#### Scenario: Unparseable alias index

- GIVEN the alias index file for `blog.example.com` is readable
- AND its bytes are not a JSON alias record and not a single-colon legacy record
- AND no deployed app has that custom domain
- WHEN a `vms:spawn` caller posts that fqdn to `/api/certs/issue`
- THEN the status is 503
- AND the error is `alias_index_unreadable`
- AND no certificate request is added

### Requirement: A site-only install writes a certificate and no new apex
<!-- base: ef01aac31e060147a78eaf67c8bc8f3c49cfaf46 openspec/specs/site-certs/spec.md -->

When the subject is a live site alias and not an app custom domain, issuing
SHALL add a certificate request for that exact name and SHALL NOT change
the gateway configuration: it SHALL write no `[[cert]]` entry and SHALL NOT
add a `[[domain]]` block. An apex that is already present SHALL be left in
place. The private key and certificate chain SHALL stay on the host, in the
gateway's store.

#### Scenario: New site name does not declare an apex

- GIVEN gateway config has no `[[domain]]` for `example.com`
- AND `blog.example.com` is a site-only certificate subject
- WHEN the certificate is issued
- THEN a certificate request for `blog.example.com` exists
- AND the gateway config has the bytes it had before

#### Scenario: Existing apex that still reaches sites is left alone

- GIVEN gateway config already has `[[domain]]` suffix `example.com` with fallthrough `none` or `parked`
- AND no local route and no gateway alias claims `blog`
- AND `blog.example.com` is a live site alias and not an app custom domain
- WHEN the certificate is issued
- THEN a certificate request for `blog.example.com` exists
- AND the existing `example.com` apex is unchanged

#### Scenario: Host already routed elsewhere is refused

- GIVEN `blog.example.com` is a live site alias and not an app custom domain
- AND the gateway would classify that host as `Local` or `Iroh`
- WHEN a `vms:spawn` caller posts that fqdn to `/api/certs/issue`
- THEN the status is 409
- AND the error is `host_routed_elsewhere`
- AND no certificate request is added

#### Scenario: Unreadable alias index

- GIVEN the alias index cannot be read
- AND the failure is not a missing file
- WHEN a `vms:spawn` caller posts an fqdn that no app owns
- THEN the status is 503
- AND the error is `alias_index_unreadable`
- AND no certificate request is added

### Requirement: A site-only certificate does not move the host onto an app route
<!-- base: ef01aac31e060147a78eaf67c8bc8f3c49cfaf46 openspec/specs/site-certs/spec.md -->

Installing a certificate for a site-only name SHALL leave Host
classification unchanged. A name whose apex is undeclared SHALL still miss
the route table and reach the sites resolver. The response SHALL be the
materialized site snapshot for the whole host. The request SHALL NOT be
proxied to a VM, and SHALL NOT be split so some paths go to a site and
others to a VM.

#### Scenario: HTTPS serves the snapshot

- GIVEN a live site alias for `blog.example.com` with a materialized snapshot
- AND a stored certificate for that exact host
- AND no `[[domain]]` apex causes `blog.example.com` to classify as a local or Iroh route
- WHEN a client requests `https://blog.example.com/`
- THEN the TLS certificate matches `blog.example.com`
- AND the body is the materialized snapshot
- AND the request is not proxied to a VM

### Requirement: An unclassifiable gateway config fails closed on the site path
<!-- base: ef01aac31e060147a78eaf67c8bc8f3c49cfaf46 openspec/specs/site-certs/spec.md -->

Before a certificate request is added, the issuer SHALL ask the gateway's
tolerant loader once (`mjolnir-gateway config classify --json`) for the
host's class and for the name's certificate declaration, and SHALL use no
other loader on this path. That loader SHALL read the same gateway config
the gateway would, including route and alias declarations from gateway
drop-ins. A missing drop-in directory SHALL be ignored. A drop-in that
fails to parse SHALL be skipped, and the request SHALL go on. Drop-ins
SHALL NOT add apexes. A missing base file SHALL be an empty route table
(`Reject`) and SHALL NOT be refused by classification; because a gateway
without a base configuration orders no certificate, the request SHALL then
end in `503 certificate_requests_unsupported` and SHALL add no certificate
request. Any other failure to read or classify the base file SHALL return
`503 gateway_config_unreadable` and SHALL NOT add a certificate request.
Renewal SHALL NOT consult this classification.

#### Scenario: Unreadable gateway config

- GIVEN `blog.example.com` is a live site alias and not an app custom domain
- AND the base gateway config cannot be read, and the failure is not a missing file
- WHEN a `vms:spawn` caller posts that fqdn to `/api/certs/issue`
- THEN the status is 503
- AND the error is `gateway_config_unreadable`
- AND no certificate request is added

#### Scenario: A drop-in that does not parse

- GIVEN `blog.example.com` is a live site alias and not an app custom domain
- AND one file in `gateway.d` is not valid TOML
- AND the gateway serves the certificate within the wait
- WHEN a `vms:spawn` caller posts that fqdn to `/api/certs/issue`
- THEN the status is 200
- AND a certificate request for `blog.example.com` exists

#### Scenario: Missing base file

- GIVEN `blog.example.com` is a live site alias and not an app custom domain
- AND the base gateway config does not exist
- WHEN a `vms:spawn` caller posts that fqdn to `/api/certs/issue`
- THEN the status is 503
- AND the error is `certificate_requests_unsupported`
- AND no certificate request is added

### Requirement: Certificate list shows live site aliases to any lister
<!-- base: ef01aac31e060147a78eaf67c8bc8f3c49cfaf46 openspec/specs/site-certs/spec.md -->

`GET /api/certs` SHALL keep omitting PEMs. Its entries SHALL come from the
certificates the running gateway reports: one entry for each host the
gateway looks a certificate up by, from a `[[cert]]` block or from its
store, with `host`, `not_after`, `issuer` and `sans` as strings in the form
they had before this change. The operator SHALL see every such
certificate. Any other caller who passed the list scope SHALL see
certificates for app domains they own, plus every certificate whose host is
a live site alias. A hand-installed host that is not a live alias SHALL
remain operator-only.

When the alias index for a host cannot be read, and the failure is not a
missing file, `GET /api/certs` SHALL omit that host for a non-operator and
SHALL still return 200 with the caller's owned app hosts. It SHALL NOT fail
the list. A readable file that does not parse is that same failure. The
operator SHALL still see every certificate. When the running gateway gives
no answer, `GET /api/certs` SHALL return `503 gateway_unavailable` and
SHALL NOT return an empty list.

#### Scenario: Another login sees a site certificate

- GIVEN the gateway reports a certificate for `blog.example.com`
- AND `blog.example.com` is a live site alias
- AND the caller is not the operator and owns no app on that name
- AND the caller passed the certificate list scope
- WHEN the caller gets `/api/certs`
- THEN the list includes `blog.example.com`
- AND no entry contains a PEM

#### Scenario: Hand-installed host stays operator-only

- GIVEN the gateway reports a certificate for `zine.identikey.io`
- AND that host is not a live site alias
- AND the caller is not the operator and does not own an app on that name
- WHEN the caller gets `/api/certs`
- THEN the list does not include `zine.identikey.io`

#### Scenario: Unreadable index omits alias-only hosts

- GIVEN the gateway reports a certificate for `blog.example.com`
- AND the alias index cannot be read, and the failure is not a missing file
- AND the caller is not the operator
- AND the caller owns an app whose custom domain has its own certificate
- WHEN the caller gets `/api/certs`
- THEN the status is 200
- AND the list includes the owned app host
- AND the list does not include `blog.example.com`
- AND no entry contains a PEM

#### Scenario: A block whose host is none of its certificate's names

- GIVEN a `[[cert]]` for `shop.example.com` whose certificate names only `*.example.com`
- AND the caller owns the app with custom domain `shop.example.com`
- WHEN the caller gets `/api/certs`
- THEN the list has an entry with `host` `shop.example.com` and `sans` holding `*.example.com`
- AND its `not_after` and `issuer` are strings

#### Scenario: The gateway does not answer

- GIVEN the query socket does not answer
- WHEN the operator gets `/api/certs`
- THEN the status is 503 and the error is `gateway_unavailable`

## REMOVED Requirements

### Requirement: Renewal classifies the host again
<!-- base: ef01aac31e060147a78eaf67c8bc8f3c49cfaf46 openspec/specs/site-certs/spec.md -->
The controller no longer renews. The daily pass, its one-certificate limit and its reinstall of `[[cert]]` entries are gone; "Renewal does not depend on bindings" below and `gateway-certs` ("One ACME certificate per name") say what renews a name now.

## ADDED Requirements

### Requirement: Renewal does not depend on bindings

A name with a certificate request SHALL be renewed by the gateway for as
long as the request is the name's declaration in force (the base
configuration neither declares nor reserves the name), ACME is enabled,
and the store's authority for the name is the request's. While those hold it SHALL be renewed whether or not the name is
still an app custom domain or a live site alias, and whatever the alias
index or the gateway classification says at that time. While one of them
does not hold, the request SHALL order nothing and the certificate already
stored SHALL keep being served. Renewal SHALL NOT change the gateway
configuration and SHALL NOT add a `[[domain]]` block.

#### Scenario: Deleted alias does not capture a sibling

- GIVEN `blog.example.com` had a site alias that is now gone
- AND its certificate request still exists and its certificate is due
- AND `docs.example.com` is a different live site alias
- AND gateway config has no `[[domain]]` for `example.com`
- WHEN the gateway renews `blog.example.com`
- THEN the gateway config has the bytes it had before
- AND `docs.example.com` still classifies as a route-table miss that reaches the sites resolver

#### Scenario: Unreadable alias index does not stop renewal

- GIVEN a requested name whose certificate is due
- AND the alias index cannot be read
- WHEN the gateway's issuance pass runs
- THEN the certificate is renewed
- AND the gateway config has the bytes it had before

#### Scenario: Host that later routes elsewhere

- GIVEN `blog.example.com` has a certificate request and a certificate inside the renewal lead
- AND the gateway would now classify that host as `Local` or `Iroh`
- WHEN the gateway's issuance pass runs
- THEN the certificate is renewed

#### Scenario: A due request becomes manual, then eligible again

- GIVEN `blog.example.com` has a certificate request and a stored certificate inside the renewal lead
- WHEN the operator adds a `[[cert]]` block for `blog.example.com` and reloads
- THEN no order is created for it, and the block's certificate is served
- AND when the operator removes the block and reloads, the name is renewed over HTTP-01

#### Scenario: The alias is deleted while its renewal is running

- GIVEN an HTTP-01 order for a requested name is open
- WHEN the site alias for that name is deleted
- THEN the order completes and the certificate is stored
- AND the gateway config has the bytes it had before
