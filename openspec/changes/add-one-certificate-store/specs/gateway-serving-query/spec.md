# gateway-serving-query

Delta of `add-one-certificate-store`. The capability is created by
`add-gateway-serving-query`, which is built and folded first. That change
keeps its one operation and binds every later one: an operation only
reads, an operation the gateway does not know is answered `bad_request`,
and each operation states the instant its answer describes. This delta
adds one such operation and changes none of that change's requirements.
Design: [`design.md`](../../design.md), D7.

## ADDED Requirements

### Requirement: The running gateway answers which certificates it serves
On the same socket, with the same framing, caller check and limits as the serving operation, the gateway SHALL answer a `certificates` request with: whether its TLS listener is bound; where the list of requested names in force came from (an accepted file with the SHA-256 of its bytes, a missing file, or nothing accepted in this process), and the outcome of its last read of the requests file, with the kind of a refusal and the digest of the refused bytes only when bytes were read; the number of attempts its issuer has started, the state of the ACME account and of the allowance for first certificates, a waiting account with one word for the kind of its failure; every certificate in its catalog, each with the host the catalog looks it up by given separately from the names in the certificate, its source, validity, leaf fingerprint, the CA's name, whether the TLS listener's selection for that host returns this entry, and for a stored certificate its authority and its provenance; and, for each name the configuration declares or reserves and each requested name, the declaration, the authority record as the issuer last read it, the issuer's state, the earliest time of the next attempt, and the last attempt with its attempt number and, when it failed, one word from a closed list for the kind of failure. A turn that failed before an attempt existed SHALL be reported as a failed last attempt with its kind and no attempt number. A name whose turn is running SHALL have a name entry with the state for a running turn until that turn ends, also when the name has left the configuration and the requests file in the meantime. The answer SHALL NOT contain the text of a message of the CA, of Cloudflare or of the loader; the only free text SHALL be the CA's name from a certificate, cut to 255 bytes of printable ASCII. The catalog entries, each entry's selection and the selected certificate SHALL come from one snapshot of the certificate catalog, the one the TLS listener reads, and not from the prepared answer of the serving operation. At most one entry for a host SHALL be reported as selected. When the request names a host, the answer SHALL give the certificate the TLS listener would select for that server name at that instant, obtained from the same selection the listener uses, with whether it covers the name and whether it was selected as an exact entry, and SHALL give the catalog and name entries of that host only. When the request names a host, the answer SHALL also say whether the directory of that name exists in the store at the moment of the answer, with or without a certificate in it. When the selection yields no certificate, or the TLS listener is not bound, the served certificate SHALL be null and the host SHALL be neither covered nor exact. The answer SHALL contain no private key and no file path, and SHALL stay within the socket's answer limit with 1,000 requested names. The operation SHALL change nothing, SHALL NOT take a lock the proxy path takes, SHALL NOT take the store lock, and SHALL NOT change the reload counts `started` and `finished` or the generation of the serving answer; storing a certificate SHALL change none of them either. A certificate stored by the issuer SHALL appear, without a reload, in the first answer whose catalog snapshot is taken after the catalog was replaced. The controller SHALL read this operation through the same reader as the serving operation, with the same check that the answering peer is a process of the gateway's service unit before the connection and after the answer, the same deadline and the same bounds, and SHALL use an answer whole or not at all: an answer with a field of the wrong type, a word outside its list, two selected entries for one host, or a name that is not a hostname SHALL be no answer. It SHALL read `bad_request` as "this gateway does not have the operation" and never as a missing socket.

#### Scenario: What a handshake would receive
- GIVEN an exact `[[cert]]` for `a.example.com`, a stored certificate for `b.example.com`, a stored `*.example.com`, and no certificate that covers `other.test`
- WHEN the gateway is asked for each of `a.example.com`, `b.example.com`, `c.example.com` and `other.test`
- THEN each answer names the certificate a TLS handshake for that name receives, by its fingerprint
- AND `exact` is true for the first two and false for `c.example.com`
- AND `covered` is false for `other.test`

#### Scenario: The lookup host is not one of the certificate's names
- GIVEN a `[[cert]]` for `shop.example.com` whose certificate names only `*.example.com`
- WHEN the gateway is asked for all certificates
- THEN that entry's host is `shop.example.com` and its names hold `*.example.com`

#### Scenario: Two entries for one host
- GIVEN a `[[cert]]` for `a.example.com` and a stored certificate for `a.example.com`, both usable
- WHEN the gateway is asked for all certificates
- THEN the entry from the block is reported as selected and the stored one is not
- AND when the block's certificate is inside the expiry refusal window and the stored one is usable, the stored entry is the selected one
- AND when neither is usable, neither is selected
- AND in each case the selected entry is the one a handshake for `a.example.com` receives

#### Scenario: No TLS listener
- GIVEN a gateway whose configuration has no TLS listener and whose store holds a certificate for `b.example.com`
- WHEN the gateway is asked for `b.example.com`
- THEN the answer says the TLS listener is not bound
- AND the served certificate is null and the host is not covered

#### Scenario: No selection
- GIVEN a gateway with a bound TLS listener and no usable certificate of any kind
- WHEN the gateway is asked for `b.example.com`
- THEN the served certificate is null and the host is neither covered nor exact

#### Scenario: A certificate stored between two reloads
- GIVEN the gateway is asked for a requested name and answers that it is not covered
- WHEN the issuer stores that name's certificate, the catalog is replaced, and the gateway is asked again, with no reload in between
- THEN the answer gives the new certificate as served and exact
- AND the generation of the serving answer is what it was

#### Scenario: Stored on disk, not yet in the catalog
- GIVEN the issuer has stored a certificate and the catalog has not yet been replaced
- WHEN the gateway is asked for that name
- THEN the last attempt may be reported as stored
- AND the served certificate is what the catalog held before, whole, and never a mixture

#### Scenario: Attempts are told apart without a clock
- GIVEN the CA refuses the orders of two requested names within the same second
- WHEN the gateway is asked
- THEN each name's last attempt is failed, with a kind word
- AND their last attempts have different attempt numbers, the later one higher
- AND after a restart of the gateway the answer has a different instance and no last attempt for either name

#### Scenario: A withdrawn name whose turn is running
- GIVEN an order is open for a requested name, and a reload hands over a requests file without that name
- WHEN the gateway is asked before and after that turn ends
- THEN the first answer has an entry for the name, declared by a request, with the state for a running turn
- AND the second has no entry for the name, and the certificate of that turn was not stored

#### Scenario: A turn that failed before its attempt
- GIVEN the turn of a DNS-01 name ended because its zone lookup failed
- WHEN the gateway is asked
- THEN the name's state is the one for a local retry, its last attempt is failed with kind `dns` and no attempt number, and its earliest next time is ten minutes after the turn began
- AND the number of attempts the issuer has started is what it was before that turn

#### Scenario: The requests file is acknowledged
- GIVEN the gateway runs with a requests file of digest `A`
- WHEN the file is replaced by valid bytes of digest `B` and the gateway reloads, and is then replaced by bytes that are not JSON and the gateway reloads again
- THEN the first answer after the first reload reports `B` as the list in force and the last read as accepted
- AND the answer after the second reload still reports `B` as the list in force, and the last read as refused with the digest of the refused bytes

#### Scenario: A missing file and a file that gives no bytes
- GIVEN the gateway runs with an accepted requests file
- WHEN the file is removed and the gateway reloads, and later the path is a directory and the gateway reloads
- THEN the first answer reports the list in force as coming from a missing file, with no digest
- AND the second reports that same list in force, and the last read as refused with its kind and no digest

#### Scenario: The list in force changes at the hand-over
- GIVEN a reload has read a new requests file and has not yet handed its configuration to the issuer
- WHEN the gateway is asked
- THEN it reports the earlier list as the list in force

#### Scenario: Account wait and deferred first certificates
- GIVEN the ACME account is waiting after a failed registration, and later twelve newly requested names of which two were deferred
- WHEN the gateway is asked in each state
- THEN the first answer reports the account's wait and its end, and no failed name
- AND the second reports the allowance as used up and the two names as deferred

#### Scenario: Authority and provenance are reported apart
- GIVEN a stored certificate obtained under `http-01` whose name's authority has since been set to `dns-01`
- WHEN the gateway is asked for that name after its next pass
- THEN the entry's authority is `dns-01` and its provenance is `http-01`

#### Scenario: A transfer that has not happened yet
- GIVEN a name with authority `request` that the base configuration now declares with `http-01`, and that is not due
- WHEN the gateway is asked for that name
- THEN its state is the one for a transfer that is waiting, its authority is `request`, and its declaration is `http-01` by the base configuration

#### Scenario: No text of the CA
- GIVEN the CA refuses an HTTP-01 validation with a message that quotes the body the name's own server returned
- WHEN the gateway is asked about the name
- THEN the last attempt is failed with kind `validation`
- AND no part of that message is in the answer

#### Scenario: A stored certificate moves no count
- GIVEN a serving answer with its two reload counts and its generation
- WHEN the issuer stores a certificate, a `certificates` request is answered, and the serving operation is asked again
- THEN the two counts and the generation are what they were

#### Scenario: The store lock is held
- GIVEN another process holds the store lock
- WHEN a `certificates` request is sent
- THEN it is answered within the socket's deadline

#### Scenario: A reply with a field out of its list
- GIVEN a peer in the gateway's service unit answers a `certificates` request with a state word the controller does not know, or a name with a slash in it
- WHEN the controller reads a domain status for a name on the store allow-list
- THEN the reply is not used: `cert_present` is false and `cert_state` is `unknown`
- AND the controller's log holds no bytes of the reply

#### Scenario: A directory without a certificate
- GIVEN a store whose directory for `gone.example.com` holds an attempt record and no bundle, and a configuration and a requests file that do not name that host
- WHEN the gateway is asked for `gone.example.com`
- THEN the answer says that the store has a directory for it
- AND the answer has no catalog entry and no name entry for it
- AND after the directory is removed, with no reload, the next answer says that the store has none

#### Scenario: Nothing secret
- GIVEN a catalog with `[[cert]]` entries and stored bundles
- WHEN the gateway is asked for all certificates
- THEN the answer holds no private key and no path of a certificate or key file

#### Scenario: The largest answer
- GIVEN 1,000 requested names, each with a stored certificate and a failed last attempt
- WHEN the gateway is asked for all certificates
- THEN the answer is complete and within the socket's answer limit
- AND an answer for one host holds the entries of that host only

#### Scenario: Another local user
- GIVEN a process running as a user that is neither root nor the gateway's user
- WHEN it sends a `certificates` request
- THEN the connection is closed and it has received nothing

#### Scenario: A client that does not read
- GIVEN a client that sends a `certificates` request and never reads the answer
- WHEN the socket's deadline passes
- THEN the connection is dropped
- AND proxied requests and a reload went on meanwhile

#### Scenario: A gateway without the operation
- GIVEN a gateway built before this change
- WHEN the controller sends a `certificates` request for a name on the store allow-list
- THEN the answer is `bad_request`
- AND the controller treats it as no answer: `cert_present` is false, `cert_state` is `unknown`, an issue for a name whose request is already in the file returns `pending`, and an issue for a name that is not yet in the file is refused with `503 certificate_store_unobserved`
- AND the controller does not treat the socket as missing: a publication is still confirmed by the serving operation

#### Scenario: An answer from an unverified peer
- GIVEN a process outside the gateway's service unit answers on the socket's path and reports a host as served
- WHEN the controller reads a domain status for that host, which is on the store allow-list
- THEN `cert_present` is false and `cert_state` is `unknown`
