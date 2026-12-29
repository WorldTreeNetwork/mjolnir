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
miss. On both branches issuing SHALL add a certificate request and SHALL
NOT order a certificate itself. The body SHALL be `fqdn`, `status`, and
`not_after`, and SHALL NOT contain a PEM: status 200 once the gateway
serves a certificate for that exact name, and status 202 with `status`
`pending` and a null `not_after` when it does not within the wait.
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

Before a certificate request is added on the site-alias branch, the issuer
SHALL read the same gateway config the gateway would, including route and
alias declarations from gateway drop-ins. A missing base file SHALL be an
empty route table (`Reject`), and issuance MAY continue. A missing drop-in
directory SHALL be ignored. A drop-in that fails to parse SHALL be skipped.
Drop-ins SHALL NOT add apexes. Any other failure to read or classify the
base file SHALL return `503 gateway_config_unreadable` and SHALL NOT add a
certificate request. Renewal SHALL NOT consult this classification.

#### Scenario: Unreadable gateway config

- GIVEN `blog.example.com` is a live site alias and not an app custom domain
- AND the base gateway config cannot be read, and the failure is not a missing file
- WHEN a `vms:spawn` caller posts that fqdn to `/api/certs/issue`
- THEN the status is 503
- AND the error is `gateway_config_unreadable`
- AND no certificate request is added

## REMOVED Requirements

### Requirement: Renewal classifies the host again
<!-- base: ef01aac31e060147a78eaf67c8bc8f3c49cfaf46 openspec/specs/site-certs/spec.md -->
The controller no longer renews. The daily pass, its one-certificate limit and its reinstall of `[[cert]]` entries are gone; "Renewal does not depend on bindings" below and `gateway-certs` ("One ACME certificate per name") say what renews a name now.

## ADDED Requirements

### Requirement: Renewal does not depend on bindings

A name with a certificate request SHALL be renewed by the gateway for as
long as the request exists, whether or not the name is still an app custom
domain or a live site alias, and whatever the alias index or the gateway
classification says at that time. Renewal SHALL NOT change the gateway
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
