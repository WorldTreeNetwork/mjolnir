# gateway-certs

What is built. Folded from
[`add-gateway-apex-certs`](../../changes/archive/2026-12-29-add-gateway-apex-certs/proposal.md)
on 2026-12-29 (node `mjolnir-9514`). Decisions: ADR
[`0024`](../../../docs/decisions/0024-gateway-apex-certs.md). Design:
archived [`design.md`](../../changes/archive/2026-12-29-add-gateway-apex-certs/design.md).
Certificates for app domains and site aliases over HTTP-01:
[`site-certs`](../site-certs/spec.md).

## Purpose

The gateway serves whatever certificates it has and issues the rest in
the background, one ACME certificate per name, so one bad name cannot
take another down. The gateway is the only judge of its configuration:
the controller asks it for apexes and for validation, and stops a
replaced VM only after the gateway has applied the new route.

`[acme].domains` is an optional pin that replaces the computed name
list. Without it every `[[domain]]` suffix is a wanted name, and one
whose zone the token cannot see is skipped at issuance.

## Requirements

### Requirement: The gateway serves before it issues
At startup the gateway SHALL load cached and configured certificates and begin serving without waiting for ACME or Cloudflare. A failed, slow or impossible issuance SHALL NOT stop it. A malformed configuration SHALL prevent startup. A reload signal at any point during startup SHALL NOT leave the gateway stopped. A reload that cannot read its configuration SHALL keep the running one.

#### Scenario: Restart with a bad name
- GIVEN valid stored certificates and a new configured name that cannot be issued
- WHEN the gateway restarts
- THEN it serves the stored certificates
- AND the failure is logged

### Requirement: One ACME certificate per name
When ACME is enabled, each wanted name whose zone the token can see SHALL have its own certificate. Failure for one name SHALL NOT prevent issuance, renewal or serving for another, and SHALL delay the names after it by at most five minutes per pass.

#### Scenario: One name fails
- GIVEN two names due for issuance and the first fails
- WHEN the issuance pass runs
- THEN the second name receives its certificate

### Requirement: Wanted names come from the base configuration
Wanted names SHALL be each `[[domain]]` suffix, its one-label wildcard when enabled, and the hostname of each base `[[route]]` and `[[alias]]`. `[acme].domains`, when set, SHALL replace that list. Entries in `gateway.d` SHALL NOT add a name, and `[[cert]]` entries SHALL NOT remove one. An exact name SHALL be ordered even when a wildcard covers it.

#### Scenario: Drop-in route
- GIVEN a drop-in route for `app.example.com` under a non-wildcard apex
- WHEN names are computed
- THEN `app.example.com` is absent

#### Scenario: New wildcard that cannot issue
- GIVEN `shop.example.com` has its own certificate and `wildcard` is then enabled for `example.com`
- AND the wildcard cannot be issued
- WHEN `shop.example.com` is due
- THEN its own certificate is renewed

### Requirement: Wildcard is a domain setting
`[[domain]]` SHALL accept a boolean `wildcard`, independent of `fallthrough`. When omitted it SHALL be true for `iroh`, `parked` and `sites`, and false for `none`. It SHALL NOT change routing.

#### Scenario: Wildcard on a none apex
- GIVEN ACME is enabled without `[acme].domains`
- AND a `[[domain]]` with `fallthrough = "none"` and `wildcard = true` in a zone the token covers
- WHEN the gateway reloads
- THEN certificates for the apex and its one-label wildcard are issued without a restart
- AND an unmatched name under it is still not routed to Iroh

### Requirement: No order for a zone the token cannot see
The gateway SHALL confirm the DNS zone for a name before it creates an ACME order. When the zone is not visible it SHALL skip that name and check again on the next reload.

#### Scenario: Foreign zone
- GIVEN an apex whose zone the token cannot see
- WHEN issuance runs
- THEN no ACME order is created for it

### Requirement: Issuance is single-flight and backed off
At most one issuance pass SHALL run at a time, and reloads during a pass SHALL coalesce. An attempt SHALL be recorded durably before its order is created. After any incomplete attempt, including across a restart, that name SHALL wait at least one hour.

#### Scenario: Two reload signals
- GIVEN a newly wanted name
- WHEN two reload signals arrive 100 ms apart
- THEN one certificate is ordered for it

### Requirement: Certificate selection by server name
Selection SHALL prefer an exact `[[cert]]`, then an exact stored name, then a one-label stored wildcard, then the previous combined certificate, each only if it covers the name. A certificate that is expired, inside the expiry refusal window, not yet valid or mismatched with its key SHALL be passed over. An absent name, or a name nothing covers, SHALL receive the default certificate.

#### Scenario: Upgrade
- GIVEN only the previous combined certificate is stored
- WHEN the new gateway starts
- THEN every name that certificate covers, and no usable `[[cert]]` does, is served by it until a stored certificate covers it

#### Scenario: Unusable exact certificate
- GIVEN an expired `[[cert]]` for `a.example.com`, no stored certificate for that name, and a usable stored `*.example.com`
- WHEN a client connects to `a.example.com`
- THEN the wildcard certificate is served

### Requirement: Explicit entries match by full hostname
A `[[route]]` or `[[alias]]` SHALL be matched by its full hostname before apex fallthrough is considered, whichever declared apex it names.

#### Scenario: Nested apex added
- GIVEN a route with apex `example.com` and subdomain `shop.team`, and an alias with subdomain `team`
- WHEN `team.example.com` is declared and the gateway reloads
- THEN `shop.team.example.com` still reaches the same backend
- AND `team.example.com` still reaches the alias

### Requirement: The gateway validates configuration for the controller
`mjolnir-gateway config check` SHALL load the configuration as the server would, without network access or writes, and fail on anything the server would refuse. The controller SHALL take apexes from it and SHALL validate generated routes with it before publishing them. When route generation is enabled and the check fails, the controller SHALL leave the published routes unchanged and retry, and setting a domain SHALL return `503 gateway_config_unreadable`.

#### Scenario: New apex
- GIVEN an operator adds a `[[domain]]` to the gateway config
- WHEN a caller sets an app domain under it
- THEN the domain is accepted without a controller restart

#### Scenario: Invalid config, then repaired
- GIVEN the base config has a suffix the gateway refuses
- WHEN the route reconciler runs
- THEN the generated route file is unchanged
- AND after the config is repaired the routes are rendered without another VM event

### Requirement: An app binding cannot break routing
Binding an app domain, by setting it or by deploying, SHALL refuse a name that is not canonical DNS with `400 invalid_fqdn` and a host with a `[[route]]` outside the generated file with `409 host_reserved`. A deploy SHALL apply these checks, including to an inherited domain, before it replaces a running VM, and SHALL stop the previous VM only after the gateway has applied a configuration in which the domain points to the new VM and no host points to the previous one. When that is not confirmed the previous VM SHALL keep running, and a deploy whose request is still open SHALL name it. The previous VM is the one displaced by the registry write. After waiting for confirmation, a deploy SHALL NOT stop a VM that any other app entry or configured extra domain named at any moment from the replacement on, even if that reference was not being served or has since gone. Stored values that break either rule SHALL lose only their own route.

#### Scenario: Protected host
- GIVEN `call.example.com` has a unix route in a drop-in
- WHEN an app owner sets that domain
- THEN the status is 409
- AND the gateway config still loads

#### Scenario: Redeploy with an unreadable config
- GIVEN a running app with a custom domain and a gateway config that fails the check
- WHEN the app is redeployed
- THEN the deploy returns 503 and the running VM is not replaced

#### Scenario: Route cannot be published
- GIVEN a redeploy that passed the first check
- AND the gateway then rejects the reload
- WHEN the new VM is ready
- THEN the previous VM keeps running and serving
- AND the deploy reports the failure

#### Scenario: Confirmation is missed
- GIVEN the gateway applied the new route but the controller could not confirm it
- WHEN the wait ends
- THEN both VMs keep running, and no later publication stops either
- AND the deploy reports the route as unconfirmed and names the previous VM

#### Scenario: Previous VM adopted while waiting
- GIVEN a deploy that replaced VM A with VM B and is waiting for confirmation
- WHEN the owner adopts A back and B's route is then confirmed
- THEN A keeps running
- AND it also keeps running if B was adopted again before the deploy decided

#### Scenario: Another app starts using the previous VM
- GIVEN a deploy that replaced VM A with VM B in one app, while a second app without a domain also names A
- WHEN the second app is given a domain and is then moved to another VM, before the deploy decides
- THEN A keeps running

#### Scenario: Hidden reference to the previous VM
- GIVEN a deploy that replaced VM A with VM B in one app, while an extra domain also leads to A but another app's custom domain wins that hostname
- WHEN that custom domain is cleared before the deploy decides
- THEN A keeps running

#### Scenario: Overlapping deploys
- GIVEN deploys B and C of an app served by A, both started while A was current
- WHEN B commits and stops A, and C then commits but is not confirmed
- THEN C names B as the previous VM
- AND B keeps running

### Requirement: Edits to the gateway config are serialized
Every controller edit of the base gateway config SHALL hold one lock from read to rename, and SHALL preserve unrelated changes.

#### Scenario: Install during pin removal
- GIVEN a certificate install and the removal of `[acme].domains` start together
- WHEN both finish
- THEN the new certificate entry is present and the name list is absent
