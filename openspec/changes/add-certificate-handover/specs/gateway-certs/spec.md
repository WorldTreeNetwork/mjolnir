# gateway-certs

Deltas of `add-certificate-handover`. **Provisional draft, not reviewed.**
These requirements were moved out of revision 3 of
`add-one-certificate-store` as they stood. They are written against the
living spec of today; the changes this capability also needs to
requirements that `add-one-certificate-store` adds are listed in
[`design.md`](../../design.md), under "Owed to the spec deltas once
add-one-certificate-store is folded", and are not in this file yet.
"The store", "the requests file", "authority" and "provenance" are the
terms of that change. "The nightly renewal" is the controller's timer
that reissues one `[[cert]]` block a night.

## REMOVED Requirements

### Requirement: Edits to the gateway config are serialized
<!-- base: 8d6c2afc16005d00a81f92ae789cd4b79d802881 openspec/specs/gateway-certs/spec.md -->
Replaced by "The controller does not write the base gateway configuration": with no controller edit of that file there is nothing left to serialize.

## ADDED Requirements

### Requirement: The controller does not write the base gateway configuration
The controller SHALL NOT write or edit `gateway.toml`, SHALL NOT order certificates, and SHALL NOT read or write a private key of the gateway. To obtain a certificate, for any name, it SHALL add the name, with the binding and the caller it was requested through, to the requests file. It SHALL take the name's declaration from one invocation of the gateway's tolerant loader and SHALL write nothing when: the name is `manual` or reserved (`409 name_managed_by_gateway`); the gateway does not report HTTP-01 support (`503 certificate_requests_unsupported`); the file is full and the name is not in it (`503 certificate_requests_full`). For a name the base configuration declares with `dns-01` or `http-01` it SHALL write no request and SHALL report what the gateway serves.

#### Scenario: Custom domain
- GIVEN an app with custom domain `shop.example.com`
- WHEN its owner issues a certificate
- THEN `shop.example.com` is in the requests file with binding `app`, that app, and that caller
- AND `gateway.toml` has the bytes it had before

#### Scenario: Nothing starts the one-shot issue
- GIVEN any name an app or a site alias binds
- WHEN a certificate is issued for it, and when a night passes
- THEN no `mjolnir-gateway cert issue` process was started by the controller
- AND no file under `/etc/mjolnir/certs` was written

#### Scenario: Reserved name
- GIVEN the gateway reports `api.example.net` as reserved by the base configuration with no issuer
- WHEN an app owner who bound that name issues a certificate
- THEN the status is 409 and the error is `name_managed_by_gateway`
- AND the requests file is unchanged and the gateway is not reloaded

#### Scenario: Concurrent requests
- GIVEN fifty requests for fifty different names arrive together
- WHEN all have returned
- THEN the requests file lists all fifty

### Requirement: New certificate installs can be frozen
The controller SHALL have a setting with the values `open` and `frozen`. It SHALL treat an unset value as `open`, and a value that is set and is neither word as `frozen`. The running controller SHALL report the value in force in its own process to the operator. While frozen it SHALL refuse a certificate request for a name that is not in the requests file and that the base configuration does not declare, with `503 certificate_installs_frozen` and a message that says existing certificates keep being served and renewed and when the pause is due to end; it SHALL write nothing for that name; it SHALL NOT withdraw a request; and it SHALL answer for every other name as when open.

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
