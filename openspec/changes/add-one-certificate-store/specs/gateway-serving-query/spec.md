# gateway-serving-query

Delta of `add-one-certificate-store`. The capability is created by
`add-gateway-serving-query`, which is built and folded first. This delta
adds one reading operation to the socket that change defines and changes
none of its requirements. Design: [`design.md`](../../design.md), D7.

## ADDED Requirements

### Requirement: The running gateway answers which certificates it serves
On the same socket, with the same framing, peer check and limits as the serving operation, the gateway SHALL answer a `certificates` request with every certificate in its catalog (names, source, recorded issuer, validity and leaf fingerprint) and, for each name with a declared issuer other than `manual`, the issuer's state and its last error. When the request names a host, the answer SHALL also give the certificate the TLS listener would select for that server name at that instant, obtained from the same selection the listener uses, with whether it covers the name and whether it was selected as an exact entry. The answer SHALL contain no private key and no file path. The operation SHALL change nothing, SHALL NOT take a lock the proxy path takes, and SHALL NOT change the generation of the serving answer. A certificate stored by the issuer SHALL appear in the next answer without a reload.

#### Scenario: What a handshake would receive
- GIVEN an exact `[[cert]]` for `a.example.com`, a stored certificate for `b.example.com`, a stored `*.example.com`, and no certificate that covers `other.test`
- WHEN the gateway is asked for each of `a.example.com`, `b.example.com`, `c.example.com` and `other.test`
- THEN each answer names the certificate a TLS handshake for that name receives, by its fingerprint
- AND `exact` is true for the first two and false for `c.example.com`
- AND `covered` is false for `other.test`

#### Scenario: A certificate stored between two reloads
- GIVEN the gateway is asked for a requested name and answers that it is not covered
- WHEN the issuer stores that name's certificate and the gateway is asked again, with no reload in between
- THEN the answer gives the new certificate as served and exact
- AND the generation of the serving answer is what it was

#### Scenario: A failed attempt
- GIVEN the CA refuses the order for a requested name
- WHEN the gateway is asked
- THEN that name's state is `failed` and its last error is the CA's message
- AND the certificate served for the name, if there was one, is unchanged

#### Scenario: Nothing secret
- GIVEN a catalog with `[[cert]]` entries and stored bundles
- WHEN the gateway is asked for all certificates
- THEN the answer holds no private key and no path of a certificate or key file

#### Scenario: Another local user
- GIVEN a process running as a user that is neither root nor the gateway's user
- WHEN it sends a `certificates` request
- THEN the connection is closed and it has received nothing

#### Scenario: A gateway without the operation
- GIVEN a gateway built before this change
- WHEN the controller sends a `certificates` request
- THEN the answer is an error
- AND the controller treats it as no answer: `cert_present` is null and an issue that added its request returns `pending`
