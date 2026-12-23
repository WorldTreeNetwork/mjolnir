# blob-store

## ADDED Requirements

### Requirement: Private reads use the Mjolnir blob-use profile

The verifier SHALL require the D3 signed authority, matching namespace
and service, explicit issuer, pinned holder check and read scope. Reject
invalid chains, conflicting facts, holder assertions and unknown predicates.
Default to denial. Proxy fixtures and unrelated rights confer no access.

#### Scenario: A proxy test token is not a Mjolnir grant
- GIVEN a postcard token whose profile field is `synthetic-blob-use-only`
- AND a signature over bytes that begin with `identikey/blob-use/v1\0`
- WHEN the gateway policy evaluates it
- THEN the decision is denial
- AND the counting store records no read

#### Scenario: A redeem token is not a blob grant
- GIVEN a valid secret-tokenator Biscuit with a `right` fact and no
  `blob_profile("mjolnir/blob-use/v1")` fact
- WHEN it is presented to the holder audience
- THEN the decision is denial
- AND the counting store records no read

#### Scenario: No configured issuer denies
- GIVEN a well-formed `mjolnir/blob-use/v1` token and an empty issuer list
- WHEN the gateway starts
- THEN every read is denial
- AND the policy does not generate an issuer key

### Requirement: Holder proof binds the token and the scope

The verifier SHALL enforce D5 with a fresh service and session bound
challenge, atomic nonce consumption, verified Ed25519 possession and a
signature by the same key over the exact token identity, request and scope.
Only then inject the holder fingerprint. Issuance never consults storage.

#### Scenario: Scope swap fails
- GIVEN a valid response and a profile signature over scope digest A
- WHEN the same signature is presented with a token whose scope digest is B
- THEN the decision is denial
- AND the nonce is consumed

#### Scenario: Raw-key fingerprint is rejected
- GIVEN a holder key whose auth-challenge fingerprint is not Blake3 of the
  raw public key
- WHEN the proof claims the raw-key Blake3 as the holder
- THEN the decision is denial

#### Scenario: Nonce issue does not touch storage
- GIVEN a stored object
- WHEN a client requests a challenge nonce
- THEN the counting store records no read
- AND the nonce is 32 bytes

### Requirement: HTTP credentials stay in one header

The gateway SHALL accept only one Authorization credential as defined in
D4. Require one additional proof field for holder reads. Deny query or cookie
credentials, duplicate fields and noncanonical encoding. Suppress secrets
in logs. Return the ordinary missing response for failed authorization,
without consulting storage.

#### Scenario: The credential is not in the URL
- GIVEN a valid holder token placed in `access_token` and no Authorization header
- WHEN the client requests a stored object
- THEN the response is `404` with code `not-found`
- AND the counting store records no read
- AND the log line does not contain the token

#### Scenario: Present and absent stay identical
- GIVEN one stored object and one absent hash
- WHEN the same rejected bearer is sent for both
- THEN the status, code, and body match
- AND neither request reads storage

### Requirement: Grants do not widen intervals

The gateway SHALL require D6 containment of the actual selection, including
fallbacks, in the effective grant. Reject unaligned proof requests before
reading storage. Never widen an interval. A manifest allows only explicit
members of its authenticated finite snapshot.

#### Scenario: Full-body fallback outside the interval
- GIVEN a grant for `[0, 16384)` of a longer object
- WHEN the client sends that range with an `If-Range` that does not match
- THEN the decision is denial
- AND no length and no object byte is sent

#### Scenario: An unaligned proof does not grow the grant
- GIVEN a grant for `[0, 16384)` and a proof query `[1, 16384)`
- WHEN the policy evaluates the query
- THEN the decision is denial
- AND no index read occurs

#### Scenario: Empty object
- GIVEN `blob_len(0)` and `blob_interval(0, 0)`
- WHEN the client requests the empty raw object
- THEN the allow covers exactly `0..0`
- AND any other interval is denial

### Requirement: Attenuation cannot change the holder

The verifier SHALL evaluate every block. Only a configured issuer may
change a holder, after validating D7 delegation permission, recipient
binding and ancestor constraints. Reject any unsupported restriction.
Record parent linkage before releasing a child. Regrant never replenishes
capacity.

#### Scenario: A holder appends another key and is refused
- GIVEN a token whose holder check names key A
- WHEN key B presents it with a valid proof for B
- THEN the decision is denial

#### Scenario: Regrant without delegation mints nothing
- GIVEN a token with no `blob_delegate("1")` fact
- WHEN the current holder asks the issuer to regrant to key B
- THEN no new token is produced
- AND the original token still authorizes key A

#### Scenario: A narrowed parent cannot be widened
- GIVEN a token attenuated to one interval and a parent remainder of 1000
- WHEN the issuer regrants to key B
- THEN the new token contains that interval and no other
- AND its budget is at most 1000
- AND a request by B outside that interval is denial

#### Scenario: A child cannot outspend the parent
- GIVEN a child token whose `blob_budget` fact is 100 and a parent remainder of 40
- WHEN the child reserves 50 bytes
- THEN the reserve is denial
- AND the parent remainder stays 40

### Requirement: Revocation fails closed

The verifier SHALL check the live epoch and grant ancestry on every
request and renew active leases within five seconds, bounded by expiry.
Fail closed on missing or stale state. Renewal preserves holder, scope,
session and counters. Revoke descendants transitively.

#### Scenario: Epoch advance stops the next read
- GIVEN an allowed grant whose lease has not yet expired
- WHEN the live epoch advances
- THEN the next authorize is denial
- AND the counting store records no further read

#### Scenario: Revoking the parent revokes the child
- GIVEN a regranted child of token P
- WHEN P's token identity is revoked
- THEN the child's next read is denial

#### Scenario: Renewal does not reset the counter
- GIVEN a grant that has charged 100 bytes
- WHEN the holder renews with the same scope digest
- THEN the charged count remains 100
- AND a different scope digest is denial

#### Scenario: Unreadable revocation state denies
- GIVEN a valid token and a revocation set that returns a read error
- WHEN the policy evaluates the token
- THEN the decision is denial

### Requirement: One ledger charges disclosed bytes

Reserve before origin work and settle once using D9. The ledger SHALL
charge actual selection and proof overhead across providers, descendants,
attenuation and retries. Charge unresolved reservations in full. Proxy
deployment caps SHALL NOT constrain the general gateway.

#### Scenario: Concurrent reserves
- GIVEN a remaining budget of 100 bytes and two requests that each reserve 60
- WHEN they are evaluated together
- THEN one decision is an allow
- AND the other is denial
- AND the remainder is 40

#### Scenario: A dropped response is not refunded
- GIVEN a reserve of 1000 bytes
- WHEN the client disconnects before the body finishes
- THEN the ledger charges 1000
- AND a retry reserves against the reduced remainder

#### Scenario: Proof overhead counts
- GIVEN a 16384-byte proof interval of a two-group object and a remaining budget of 16384
- WHEN the policy includes the required 64-byte parent pair
- THEN the reserve does not fit
- AND the decision is denial
- AND no index read occurs

#### Scenario: Attenuation cannot reset accounting
- GIVEN a grant with 90 of 100 bytes spent
- WHEN a new attenuated encoding requests 11 bytes from another provider
- THEN the original ledger denies the reservation before any read

#### Scenario: A large stored object can have a small grant
- GIVEN a 3 TiB object on the general gateway and a grant for its last group
- WHEN a valid proof request fits the remaining budget
- THEN the proxy deployment cap does not reject the request

### Requirement: Share handles are a separate audience

Accept expiring opaque 32-byte handles only on the dedicated HTTP share
audience. Store a domain-separated digest. Enforce D6 coverage, ancestry,
expiry and D9 accounting. The holder audience and API Proxy SHALL reject
share handles. Redact all credentials.

#### Scenario: A share handle does not satisfy the holder audience
- GIVEN a live share handle for a stored object
- WHEN it is sent to a request that requires `mjolnir-blob-holder`
- THEN the decision is denial
- AND the counting store records no read

#### Scenario: A biscuit does not satisfy the share audience
- GIVEN a valid holder biscuit
- WHEN it is presented as the share credential
- THEN the decision is denial

#### Scenario: Revoked handle
- GIVEN a share handle that was used once and then revoked
- WHEN the same header is sent again
- THEN the decision is denial
- AND the log does not contain the handle
