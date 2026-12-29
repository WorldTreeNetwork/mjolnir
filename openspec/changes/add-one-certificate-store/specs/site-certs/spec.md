# site-certs

Deltas of `add-one-certificate-store`. "The store allow-list" is the
controller setting capability `gateway-certs` defines. "A certificate
request" is an entry for the name in the requests file of that capability.
For a name on the list, issuing a certificate for a site alias or an app
domain becomes a request to the gateway. For every other name this
capability stays as it is: the modified requirements below keep their
text and gain one scoped rule each, and "Renewal classifies the host
again" is not touched, because the nightly renewal still runs.

## MODIFIED Requirements

### Requirement: Certificate lookup prefers an app, then a live site alias
<!-- base: ef01aac31e060147a78eaf67c8bc8f3c49cfaf46 openspec/specs/site-certs/spec.md -->

`POST /api/certs/issue` SHALL normalize the fqdn the way app custom-domain
lookup already does (trim, strip one trailing dot, downcase) and SHALL
resolve it in this order:

1. A `Deploy.Registry` custom domain → the existing app issue path,
   including the owner check.
2. Else a live site alias (`SecretStore.lookup_alias/1` hit) → HTTP-01
   issuance for any caller who already passed `vms:spawn`.
3. Else `404` with error `name_not_found`.

On the site-alias branch, before HTTP-01, the issuer SHALL classify the
host as the gateway would. Classification `Local` or `Iroh` SHALL return
`409 host_routed_elsewhere` and SHALL NOT call Let's Encrypt.
Classification `Reject` or `Parked` SHALL continue, because those
dispositions reach the sites resolver.

An unreadable alias index SHALL NOT be treated as a miss. Issue SHALL
return `503 alias_index_unreadable` and SHALL NOT call Let's Encrypt. A
missing index file remains a miss. A readable alias-index file that does
not parse SHALL be unreadable.

A wildcard SHALL be refused with `400 wildcard_not_supported` before
either lookup. A `sites:publish` token SHALL be refused with `403
insufficient_scope` and SHALL NOT issue. A tombstoned alias SHALL be a
miss. The success body SHALL be `fqdn`, `status`, and `not_after`, and
SHALL NOT contain a PEM. `app_not_found` and `name_not_found` differing
is an accepted existence oracle.

For a name on the store allow-list the lookup, its order and every
refusal above SHALL be the same, each refusal SHALL add no certificate
request, and what follows a successful lookup SHALL be what "A name on
the store allow-list is issued by request" defines, on both branches.

#### Scenario: Site alias issues

- GIVEN a live site alias for `blog.example.com`
- AND no deployed app has that custom domain
- AND the caller passed `vms:spawn`
- WHEN the caller posts `{"fqdn":"blog.example.com"}` to `/api/certs/issue`
- THEN the status is 200
- AND the body has `fqdn`, `status`, and `not_after`
- AND the body has no PEM field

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
- AND the site-alias path does not issue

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
- AND Let's Encrypt is not called

#### Scenario: A refusal for a name on the list adds no request

- GIVEN `shop.example.com` is on the store allow-list, a deployed app has that custom domain, and the caller does not own the app
- WHEN the caller posts that fqdn to `/api/certs/issue`
- THEN the status is 404 and the error is `app_not_found`
- AND no certificate request is added

### Requirement: A site-only install writes a certificate and no new apex
<!-- base: ef01aac31e060147a78eaf67c8bc8f3c49cfaf46 openspec/specs/site-certs/spec.md -->

When the subject is a live site alias and not an app custom domain, and
the name is not on the store allow-list, install SHALL write a `[[cert]]`
entry whose host is that exact name and SHALL NOT add a `[[domain]]`
block. An apex that is already present SHALL be left in place. The private
key and certificate chain SHALL stay on the host. When the name is on the
store allow-list, issuing SHALL NOT change the gateway configuration at
all: it SHALL write no `[[cert]]` entry and SHALL NOT add a `[[domain]]`
block, and the private key and certificate chain SHALL stay on the host,
in the gateway's store.

#### Scenario: New site name does not declare an apex

- GIVEN gateway config has no `[[domain]]` for `example.com`
- AND `blog.example.com` is a site-only certificate subject
- WHEN issuance installs the certificate
- THEN a `[[cert]]` host for `blog.example.com` exists
- AND no `[[domain]]` suffix `example.com` was added

#### Scenario: Existing apex that still reaches sites is left alone

- GIVEN gateway config already has `[[domain]]` suffix `example.com` with fallthrough `none` or `parked`
- AND no local route and no gateway alias claims `blog`
- AND `blog.example.com` is a live site alias and not an app custom domain
- WHEN issuance installs the certificate
- THEN a `[[cert]]` host for `blog.example.com` exists
- AND the existing `example.com` apex is unchanged

#### Scenario: Host already routed elsewhere is refused

- GIVEN `blog.example.com` is a live site alias and not an app custom domain
- AND the gateway would classify that host as `Local` or `Iroh`
- WHEN a `vms:spawn` caller posts that fqdn to `/api/certs/issue`
- THEN the status is 409
- AND the error is `host_routed_elsewhere`
- AND Let's Encrypt is not called
- AND no new `[[cert]]` is installed

#### Scenario: Unreadable alias index

- GIVEN the alias index cannot be read
- AND the failure is not a missing file
- WHEN a `vms:spawn` caller posts an fqdn that no app owns
- THEN the status is 503
- AND the error is `alias_index_unreadable`
- AND Let's Encrypt is not called

#### Scenario: A site name on the list changes no configuration

- GIVEN `blog.example.com` is a site-only certificate subject on the store allow-list
- AND gateway config has no `[[domain]]` for `example.com`
- WHEN the certificate is issued
- THEN a certificate request for `blog.example.com` exists
- AND the gateway config has the bytes it had before

### Requirement: Certificate list shows live site aliases to any lister
<!-- base: ef01aac31e060147a78eaf67c8bc8f3c49cfaf46 openspec/specs/site-certs/spec.md -->

`GET /api/certs` SHALL keep omitting PEMs. The operator SHALL see every
installed certificate. Any other caller who passed the list scope SHALL see
certificates for app domains they own, plus every certificate whose host is
a live site alias. A hand-installed host that is not a live alias SHALL
remain operator-only.

When the alias index for a host cannot be read, and the failure is not a
missing file, `GET /api/certs` SHALL omit that host for a non-operator and
SHALL still return 200 with the caller's owned app hosts. It SHALL NOT fail
the list. A readable file that does not parse is that same failure. The
operator SHALL still see every installed certificate.

Each entry SHALL have `host`, `not_after`, `issuer` and `sans`, in the
forms they had before this change: `not_after` the text OpenSSL prints
for the end of validity, `issuer` a string, and `sans` an array of
strings. A host that has a `[[cert]]` block SHALL be listed once, from
that block, as before. For a name on the store allow-list that has no
block and for which the running gateway reports a certificate in its
store, the list SHALL have one more entry, built from the gateway's
report in those same forms, under the same visibility rules. When the
store allow-list is not empty and the running gateway gives no answer,
the list SHALL still be 200 with the entries from the blocks and SHALL
say, in a field beside `certs`, that it is partial.

#### Scenario: Another login sees a site certificate

- GIVEN an installed certificate for `blog.example.com`
- AND `blog.example.com` is a live site alias
- AND the caller is not the operator and owns no app on that name
- AND the caller passed the certificate list scope
- WHEN the caller gets `/api/certs`
- THEN the list includes `blog.example.com`
- AND no entry contains a PEM

#### Scenario: Hand-installed host stays operator-only

- GIVEN an installed certificate for `zine.identikey.io`
- AND that host is not a live site alias
- AND the caller is not the operator and does not own an app on that name
- WHEN the caller gets `/api/certs`
- THEN the list does not include `zine.identikey.io`

#### Scenario: Unreadable index omits alias-only hosts

- GIVEN an installed certificate for `blog.example.com`
- AND the alias index cannot be read, and the failure is not a missing file
- AND the caller is not the operator
- AND the caller owns an app whose custom domain has its own installed certificate
- WHEN the caller gets `/api/certs`
- THEN the status is 200
- AND the list includes the owned app host
- AND the list does not include `blog.example.com`
- AND no entry contains a PEM

#### Scenario: A site certificate in the store

- GIVEN `blog.example.com` is on the store allow-list, is a live site alias, and has no `[[cert]]` block
- AND the gateway reports a certificate for it in its store that ends on 5 March 2027 at noon UTC
- AND the caller is not the operator and owns no app on that name
- WHEN the caller gets `/api/certs`
- THEN the list includes `blog.example.com` with `not_after` `Mar  5 12:00:00 2027 GMT`
- AND its `sans` is an array holding `blog.example.com`, and its `issuer` is a string

#### Scenario: A host with a block and a stored certificate

- GIVEN `blog.example.com` is on the store allow-list and has both a `[[cert]]` block and a certificate in the gateway's store
- WHEN the operator gets `/api/certs`
- THEN the list has one entry for `blog.example.com`, the one from the block

#### Scenario: The gateway does not answer

- GIVEN the store allow-list is not empty and the query socket does not answer
- WHEN the operator gets `/api/certs`
- THEN the status is 200 and every certificate from a `[[cert]]` block is listed
- AND the body says the list is partial

### Requirement: An unclassifiable gateway config fails closed on the site path
<!-- base: ef01aac31e060147a78eaf67c8bc8f3c49cfaf46 openspec/specs/site-certs/spec.md -->

Before HTTP-01 on the site-alias branch, the issuer SHALL read the same
gateway config the gateway would, including route and alias declarations
from gateway drop-ins. A missing base file SHALL be an empty route table
(`Reject`), and issuance MAY continue. A missing drop-in directory SHALL be
ignored. A drop-in that fails to parse SHALL be skipped. Drop-ins SHALL NOT
add apexes. Any other failure to read or classify the base file SHALL return
`503 gateway_config_unreadable` and SHALL NOT call Let's Encrypt and SHALL
NOT install a `[[cert]]`. Renewal SHALL NOT consult this classification.

For a name on the store allow-list the issuer SHALL ask the gateway's
tolerant loader once, for the host's class and for the name's certificate
declaration together, and SHALL use no other loader on that path. A
drop-in that fails to parse SHALL still be skipped and the request SHALL
go on. A missing base file SHALL still be `Reject` and SHALL NOT be
refused by classification; because a gateway without a base configuration
orders no certificate, the call SHALL then end in `503
certificate_requests_unsupported`. Neither that answer nor `503
gateway_config_unreadable` SHALL add a certificate request.

#### Scenario: Unreadable gateway config

- GIVEN `blog.example.com` is a live site alias and not an app custom domain
- AND the base gateway config cannot be read, and the failure is not a missing file
- WHEN a `vms:spawn` caller posts that fqdn to `/api/certs/issue`
- THEN the status is 503
- AND the error is `gateway_config_unreadable`
- AND Let's Encrypt is not called

#### Scenario: A drop-in that does not parse, for a name on the list

- GIVEN `blog.example.com` is a live site alias on the store allow-list and not an app custom domain
- AND one file in `gateway.d` is not valid TOML
- AND the gateway serves the certificate within the wait
- WHEN a `vms:spawn` caller posts that fqdn to `/api/certs/issue`
- THEN the status is 200
- AND a certificate request for `blog.example.com` exists

#### Scenario: Missing base file, for a name on the list

- GIVEN `blog.example.com` is a live site alias on the store allow-list and not an app custom domain
- AND the base gateway config does not exist
- WHEN a `vms:spawn` caller posts that fqdn to `/api/certs/issue`
- THEN the status is 503
- AND the error is `certificate_requests_unsupported`
- AND no certificate request is added

## ADDED Requirements

### Requirement: A name on the store allow-list is issued by request

For a name on the store allow-list, after the lookup of "Certificate
lookup prefers an app, then a live site alias" has succeeded, issuing
SHALL NOT order a certificate itself and SHALL NOT install a `[[cert]]`
entry. It SHALL add a certificate request, recording whether an app or a
site alias bound the name, which one, and the caller, when and only when
that request would be the name's certificate declaration in force. For a
name the gateway's base configuration already declares with an issuer it
SHALL add no request, on the app branch and on the site-alias branch
alike, and SHALL answer from what the gateway serves. For a name the base
configuration reserves or supplies by a `[[cert]]` block it SHALL add no
request and SHALL return `409 name_managed_by_gateway`. On the site-alias
branch, classification `Local` or `Iroh` SHALL return `409
host_routed_elsewhere` before any request is added. The body SHALL be
`fqdn`, `status`, and `not_after`, and SHALL NOT contain a PEM: status 200
once the gateway serves a certificate for that exact name, with
`not_after` as an ISO 8601 string in UTC, the form this answer had before
this change; and status 202 with `status` `pending` and a null `not_after`
when the gateway does not serve one within the wait.

#### Scenario: Site alias on the list issues

- GIVEN a live site alias for `blog.example.com`, which is on the store allow-list
- AND no deployed app has that custom domain
- AND the caller passed `vms:spawn`
- AND the gateway serves the certificate within the wait
- WHEN the caller posts `{"fqdn":"blog.example.com"}` to `/api/certs/issue`
- THEN the status is 200
- AND the body has `fqdn`, `status`, and a `not_after` in the form `2027-03-20T12:00:00Z`
- AND the body has no PEM field
- AND the certificate request for `blog.example.com` records binding `site`, that site, and the caller

#### Scenario: Not served within the wait

- GIVEN a live site alias for `blog.example.com`, which is on the store allow-list
- AND the gateway does not serve a certificate for it within the wait
- WHEN a `vms:spawn` caller posts that fqdn to `/api/certs/issue`
- THEN the status is 202
- AND `status` is `pending` and `not_after` is null
- AND a certificate request for `blog.example.com` exists

#### Scenario: A site alias the base configuration already declares

- GIVEN a live site alias for `zine.example.org`, which is on the store allow-list
- AND the base configuration declares `zine.example.org` with issuer `http-01`, and the gateway serves its certificate
- WHEN a `vms:spawn` caller posts that fqdn to `/api/certs/issue`
- THEN the status is 200 and `status` is `unchanged`
- AND no certificate request is added

#### Scenario: A site alias that has a block

- GIVEN a live site alias for `blog.example.com`, which is on the store allow-list
- AND the base configuration has a `[[cert]]` block for `blog.example.com`
- WHEN a `vms:spawn` caller posts that fqdn to `/api/certs/issue`
- THEN the status is 409 and the error is `name_managed_by_gateway`
- AND no certificate request is added

#### Scenario: Host already routed elsewhere

- GIVEN `blog.example.com` is a live site alias on the store allow-list and not an app custom domain
- AND the gateway would classify that host as `Local` or `Iroh`
- WHEN a `vms:spawn` caller posts that fqdn to `/api/certs/issue`
- THEN the status is 409
- AND the error is `host_routed_elsewhere`
- AND no certificate request is added

#### Scenario: HTTPS serves the snapshot from a stored certificate

- GIVEN a live site alias for `blog.example.com` with a materialized snapshot
- AND a certificate for that exact host in the gateway's store, obtained by request
- AND no `[[domain]]` apex causes `blog.example.com` to classify as a local or Iroh route
- WHEN a client requests `https://blog.example.com/` and `https://blog.example.com/a/b`
- THEN the TLS certificate matches `blog.example.com`
- AND each body is the materialized snapshot
- AND neither request is proxied to a VM

### Requirement: Renewal of a requested name does not depend on bindings

A name with a certificate request SHALL be renewed by the gateway for as
long as the request is the name's declaration in force (the base
configuration neither declares nor reserves the name), ACME is enabled,
and the store's authority for the name is the request's. While those hold
it SHALL be renewed whether or not the name is still an app custom domain
or a live site alias, whether or not it is still on the store allow-list,
and whatever the alias index or the gateway classification says at that
time. While one of them does not hold, the request SHALL order nothing;
the certificate already stored SHALL be left in the store, and SHALL be
served when the gateway's ordinary selection picks it, which it does not
while ACME is disabled or while a usable `[[cert]]` block exists for the
host. Renewal SHALL NOT change the gateway configuration and SHALL NOT add
a `[[domain]]` block.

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
- WHEN a `[[cert]]` block for `blog.example.com` is added and the gateway reloads
- THEN no order is created for it, and the block's certificate is served
- AND when the block is removed and the gateway reloads, the name is renewed over HTTP-01

#### Scenario: ACME is switched off

- GIVEN a requested name with a usable stored certificate and no `[[cert]]` block
- WHEN the operator disables ACME and reloads
- THEN no order is created for the name and its bundle stays in the store
- AND the stored certificate is not served, because the gateway serves nothing from the store while ACME is disabled

#### Scenario: The alias is deleted while its renewal is running

- GIVEN an HTTP-01 order for a requested name is open
- WHEN the site alias for that name is deleted
- THEN the order completes and the certificate is stored
- AND the gateway config has the bytes it had before
