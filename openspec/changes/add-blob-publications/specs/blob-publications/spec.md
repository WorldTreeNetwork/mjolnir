## ADDED Requirements

### Requirement: Managed storage is isolated from guest storage

Managed objects SHALL be held by a separate process with its own OS user, B2
bucket, credentials, proof indexes, cache, cache budget and state. The managed
service SHALL resolve logical roots using the pinned versions in D5a. The service SHALL refuse to start if any of these overlaps guest
storage or `btrfs_root`. The guest door SHALL be unable to open managed state, cache
or credentials.

#### Scenario: Shared configuration

- GIVEN a managed configuration that names the guest bucket, the guest key, or a
  symlink into the guest cache
- WHEN the managed service starts
- THEN it exits with an error before it opens a listener

#### Scenario: A guest writes matching bytes and a false sidecar

- GIVEN a root published from managed storage
- WHEN a guest PUTs the same bytes and then a false `.obao` for that root to the
  guest door
- THEN only guest storage changes
- AND the managed object, index and proofs are unchanged

### Requirement: Neither store reveals the other

Neither service SHALL query the other or vary a response by what the other holds.
Guest storage SHALL keep its existing cross-guest reads, status codes and sidecar
behaviour.

#### Scenario: Guests keep sharing guest objects

- GIVEN two guests and the managed service installed
- WHEN one guest PUTs an object and the other GETs it from the guest door
- THEN the second guest receives the same bytes
- AND the status codes and `.obao` round trip match the behaviour before install

#### Scenario: A guest asks for a managed object by hash

- GIVEN a root stored and cached only in managed storage
- WHEN a guest sends GET, HEAD and `.obao` GET for it to the guest door
- THEN each response is the same as for a root stored nowhere
- AND the managed cache and bucket record no access

### Requirement: Managed listeners have fixed roles

The read listener SHALL accept only loopback binds and SHALL have no write
operation. The ingest listener SHALL bind only the guest overlay address or
loopback, and SHALL serve no object bytes. Public access to reads SHALL go
through the host gateway. The guest door's own read gateway SHALL remain
unproxied and deny every read.

#### Scenario: A public bind

- GIVEN a read or ingest bind of `0.0.0.0`, `::` or a public address
- WHEN the managed service starts
- THEN it refuses to start

#### Scenario: A write through the public host

- GIVEN the public download host
- WHEN a client sends PUT, POST or DELETE to any path
- THEN the response is `405` or `404`
- AND nothing is stored

### Requirement: Uploads need a signed single-use intent

Managed ingest SHALL require an intent signed by a key with the `upload` right for
that namespace. It SHALL bind namespace, exact name, service audience, root, length, expiry and a
single-use nonce from the service. The service SHALL check the intent and spend the
nonce before it reads the body.

#### Scenario: Intent misuse

- GIVEN a valid intent
- WHEN it is replayed, expired, sent for another root or audience, or signed by a
  key without `upload`
- THEN the service refuses it without storing any of the body

### Requirement: Uploads prove possession of the whole object

The service SHALL read the complete body and compute its root, SHA-256 and length,
including when the object is already stored. Success SHALL look the same for a new and
a stored object. Knowledge of a hash, or a guest-door request, SHALL NOT count as an
upload.

#### Scenario: Known hash without the bytes

- GIVEN a root already published by namespace A
- WHEN namespace B commits a release naming that root without an upload
- THEN the commit is refused as `no-receipt`
- AND a guest-door PUT, HEAD or GET of the same root does not change that

#### Scenario: Deduplicated upload by a second authorized publisher

- GIVEN a root already stored for namespace A
- WHEN another authorized publisher in A uploads the complete bytes with a valid intent
- THEN that publisher receives a receipt of its own
- AND the bucket gains no second object version
- AND the status, headers and body fields match those for a new object

#### Scenario: Incomplete body on a stored object

- GIVEN a root already stored in managed storage
- WHEN an authorized client sends a valid intent and a body that is short, long
  or has one changed byte
- THEN the upload fails and no receipt exists

### Requirement: Receipts follow durable storage

A receipt SHALL be issued only after the object and its proof index are confirmed on
B2. It SHALL bind namespace, name, intent ID, root, length and SHA-256, and SHALL expire. A receipt ID
SHALL NOT authorize anything without a signature for that namespace.

#### Scenario: The proof index cannot be written

- GIVEN an object confirmed on B2
- WHEN its index build or index write fails
- THEN the upload returns an error and issues no receipt

#### Scenario: The response is lost

- GIVEN a committed receipt whose response never reached the client
- WHEN the client asks for the receipt by its intent ID
- THEN it gets that receipt without uploading again

### Requirement: Records are signed canonical dCBOR

Every record SHALL be canonical dCBOR signed with Ed25519 through the `identikey-auth`
signing and strict verification functions, over
`dCBOR(["mjolnir-blob-publication/v1", kind, record_bytes])`. The record ID SHALL be
the BLAKE3 hash of that payload. Shared vectors SHALL fix the bytes, payloads, IDs and
signatures.

#### Scenario: Two implementations agree

- GIVEN the shared vectors for every record kind
- WHEN the service and the CLI process them
- THEN both produce the same payloads and IDs and accept the same envelopes

#### Scenario: A signature from another protocol

- GIVEN a signature by the same key over a login challenge or over another
  record kind
- WHEN it is presented as a head
- THEN it is rejected

### Requirement: Record verification is strict

Verifiers SHALL check the received record bytes and SHALL NOT re-encode them. They
SHALL reject non-canonical encoding, trailing bytes, unknown fields, versions, kinds or
algorithms, and mismatched kinds. A namespace ID SHALL be the `identikey-auth`
fingerprint of its owner key.

#### Scenario: Malformed encodings

- GIVEN validly signed records with a non-minimal integer, misordered keys, a
  duplicate key, a trailing byte, a null field or an unknown field
- WHEN each is verified
- THEN each is rejected

#### Scenario: The Sites fingerprint of the same key

- GIVEN a namespace pinned as the BLAKE3 of the bare public key
- WHEN a client resolves it
- THEN the owner-key check fails

### Requirement: Namespace authority is explicit and narrow

Only the owner key SHALL sign authority records. Each SHALL list delegate keys with
exact publication names, validity times, and separate rights for upload, release, head
and withdrawal. Authority records SHALL follow the same sequence rules as heads. The
service SHALL accept only configured namespaces.

#### Scenario: A CI key exceeds its rights

- GIVEN a delegate allowed `upload`, `release` and `head` for `edgebox-image`
- WHEN it signs a withdrawal, a record for another name, or an authority record
- THEN each is refused

### Requirement: Current authority governs new and current records

The service SHALL check the current authority when it commits a record. A head SHALL
NOT expire after the authority or delegate entry that permits it. A head whose signer
is no longer authorized SHALL NOT be served as current.

#### Scenario: A removed delegate

- GIVEN a head signed by a delegate
- WHEN the owner commits an authority record without that delegate
- THEN new records from it are refused
- AND clients refuse the head, and the alias returns `503`, until a current
  signer replaces it

### Requirement: A release is immutable and finite

A release SHALL name 1 to 16 artifacts, each with role, root, length, SHA-256, media
type and safe filename. It SHALL state its name, version, build number, visibility and
`retain_until`. Invalid or excessive values SHALL be refused, not adjusted.

#### Scenario: Unsafe presentation

- GIVEN a filename containing a separator, a leading dot, a quote or a line break
- WHEN the release is committed
- THEN it is refused

#### Scenario: Retention is too long

- GIVEN a `retain_until` beyond the configured maximum
- WHEN the release is committed
- THEN it is refused rather than shortened

### Requirement: A release commits only with complete evidence

Before commit the service SHALL confirm, for every artifact, a live receipt or an
existing release in the same namespace and name that still pins it, matching root, length and SHA-256, and
a proof index. The release, all its pins and the quota check SHALL be one
transaction.

#### Scenario: One artifact is missing

- GIVEN receipts for an image and its checksum but not its build record
- WHEN the release naming all three is committed
- THEN it is refused
- AND no pin is added

#### Scenario: The signed SHA-256 is wrong

- GIVEN a receipt whose measured SHA-256 differs from the release
- WHEN the release is committed
- THEN it is refused

### Requirement: Heads advance by one and never go back

A head SHALL name one committed, pinned release of the same namespace and name,
and SHALL NOT name a withdrawn one. Its
sequence SHALL be exactly one more than the current head, and it SHALL name the
current head's ID as its predecessor. Sequence 1 SHALL have no predecessor. The
service SHALL compare and advance atomically. Committing the current head's exact
bytes again SHALL succeed without a change. Rollback and renewal SHALL each be a new
head with a higher sequence.

#### Scenario: Two publishers race

- GIVEN a current head at sequence 7
- WHEN two different heads at sequence 8 are committed at once
- THEN exactly one succeeds
- AND the other gets `409` with the current sequence and ID

#### Scenario: Stale and skipped sequences

- GIVEN a current head at sequence 7
- WHEN a client commits sequence 6, a different record at 7, sequence 9, or
  sequence 8 with the wrong predecessor
- THEN each is refused

#### Scenario: Rollback

- GIVEN head 8 names release B and release A is still pinned
- WHEN an authorized signer commits head 9 naming release A
- THEN readers get release A
- AND nothing is uploaded again
- AND clients that saw head 8 accept head 9

#### Scenario: The target is no longer live

- GIVEN one withdrawn release and one whose pins have ended
- WHEN a head naming either is committed
- THEN the head is refused

### Requirement: Clients detect rollback

The CLI SHALL take the namespace from the caller and verify the chain from owner key to
authority, head, release and artifact. It SHALL durably save the highest authority and
head sequences with their IDs before it downloads. It SHALL refuse a lower sequence, a
different record at a saved sequence, and an expired record.

#### Scenario: The server returns an older head

- GIVEN a client that accepted head 8
- WHEN the server returns a valid, unexpired head 7
- THEN the client refuses it as a rollback
- AND no artifact is requested

#### Scenario: Conflicting heads

- GIVEN a client that accepted head 8
- WHEN it receives a different validly signed head 8
- THEN it refuses and keeps both envelopes as evidence

#### Scenario: First contact

- GIVEN a client with no saved state
- WHEN it receives an older head that has not expired
- THEN it may accept it
- AND a caller that gave a higher minimum sequence gets a refusal

### Requirement: One download stays on one release

After resolving, the CLI SHALL pin release ID, root and length for the whole operation,
including later resumes. It SHALL NOT resolve the name again for that download. Before
each start, resume and final publication it SHALL check that release by ID. Every proof request SHALL bind that ID. Provider hints and HTTP headers SHALL NOT replace a pinned value.

#### Scenario: The alias moves during a download

- GIVEN a download of release A that was killed part-way
- AND the head now names release B
- WHEN the client resumes
- THEN it fetches only missing groups of release A
- AND the finished file matches release A

#### Scenario: The pinned release is withdrawn during a download

- GIVEN a partial download of release A
- AND another live publication that shares its object
- WHEN A is withdrawn and the client resumes
- THEN the client reports withdrawal and does not fetch another release
- AND no complete output file appears

### Requirement: Commits survive crashes

The service SHALL follow D10 and D11. Reserve locally, confirm immutable
bytes, revalidate and commit via the durable host sequencer marker before local visibility
and acknowledgement. Replay only confirmed markers. An envelope alone SHALL
NOT authorize replay. Refuse replacement signatures for a committed ID.

#### Scenario: Authority expires during staging

- GIVEN an envelope without a commit marker and an expired signing authority
- WHEN restart confirms the marker is absent
- THEN the reservation is released and rebuild never publishes the envelope

#### Scenario: Killed at each step

- GIVEN a release or head commit
- WHEN the process is killed before the reservation, after it, after writing the envelope,
  after local commit, or before the acknowledgement
- THEN after restart the record is either absent or fully committed with its pins
- AND the client's identical retry succeeds
- AND the host sequencer holds at most one distinct record for that sequence

#### Scenario: The sequencer cannot confirm a commit

- GIVEN a reserved head
- WHEN its marker write has an uncertain outcome
- THEN no success is reported and new mutations wait for reconciliation

#### Scenario: A delayed writer loses its epoch

- GIVEN an earlier writer prepared a create
- WHEN another writer claims a new epoch before the create transaction
- THEN the earlier writer cannot insert the key or replace its contents

### Requirement: Recover from a proven journal frontier

The host SHALL serialize metadata in one durable sequencer. The catalog SHALL
replay only contiguous markers and verify historical authority before serving.
Backups SHALL use unique keys, exact B2 versions and verified readback. Restore
SHALL require exclusion of the old host and an independent trustworthy latest
commit position and digest. Missing or conflicting evidence SHALL prevent
serving and publishing. Never infer completeness from an archive alone.

#### Scenario: Projection loss

- GIVEN head 9 and a withdrawal in the intact sequencer
- WHEN the projection is missing or knows only head 7
- THEN the service replays through head 9 and the withdrawal before serving
- AND lost receipts require new upload proof and a 24-hour reclamation hold

#### Scenario: An authentic backup is stale

- GIVEN a backup at commit J followed by a withdrawal at J+1
- WHEN the sequencer is lost and only the earlier backup survives
- THEN the service stays offline even if all backup signatures verify

#### Scenario: Recovery with complete evidence

- GIVEN the old service is fenced and the latest commit independently established
- WHEN the exact version, length, digest, namespace and complete history verify
- THEN the operator may promote the restored journal after successful replay

#### Scenario: Conflicting journal records

- GIVEN two different valid heads at one sequence for one name
- WHEN the service rebuilds
- THEN the affected namespace is quarantined and reported

### Requirement: Pins are finite

A release's objects and indexes SHALL stay pinned while the valid unexpired head names it, while
it is among the last 3 distinct earlier targets for at most 30 days after supersession, or until `retain_until`.
Withdrawal SHALL end that release's pins. No pin SHALL lack an end condition. Reference
state SHALL be derived from pin rows.

#### Scenario: Earlier releases stay available

- GIVEN a name whose head moved through releases A, B, C, D and E
- AND every `retain_until` has passed, E has a valid head and B through D were superseded within 30 days
- WHEN reclamation runs after the grace period
- THEN B, C, D and E remain
- AND objects pinned only by A are candidates

### Requirement: Reclamation is conservative

An object SHALL NOT be reclaimable while any pin, grant, lease, recovery hold or live receipt names it, or for 7 days
after the last one ended. Reclamation SHALL be a separate command with its own
credential and a dry run by default. Reclaimed objects SHALL be recoverable for 30 days.
The serving credential SHALL NOT be able to delete. Records SHALL NOT be
reclaimed.

#### Scenario: Two publications share an object

- GIVEN namespaces A and B that each published the same root
- WHEN A withdraws its release
- THEN A's release routes return `410`
- AND B's release and the object's proofs still work
- AND the object is not reclaimable

#### Scenario: An upload races reclamation

- GIVEN an unpinned object that reclamation has marked
- WHEN a client uploads the same bytes
- THEN the upload waits or gets `503`
- AND no receipt ever names a missing object

### Requirement: Withdrawal is permanent and separate per release

A withdrawal SHALL name one release and SHALL be irreversible for that release ID.
After it commits, every new request for that release SHALL be refused, including
ranges, proofs and cache hits. If the current head names that release, its alias
SHALL return `410` and SHALL NOT fall back to another release. A running response
MAY finish within 24 hours.

A root route SHALL stay available while another live public release names the root.

#### Scenario: The current release is withdrawn

- GIVEN a head naming release B
- WHEN B is withdrawn
- THEN `latest` returns `410`
- AND it does not serve release A until a new head names A

#### Scenario: The withdrawn release is replayed

- GIVEN a withdrawn release
- WHEN its original signed envelope is committed again
- THEN it stays withdrawn

### Requirement: Public reads follow the publication

The managed public route SHALL allow a root or proof read only if a live public release names
that root, and SHALL take its length from the signed release. A release is live while it
is committed, not withdrawn and pinned.

#### Scenario: A receipt without a release

- GIVEN an uploaded object that no release names
- WHEN a client requests its root, proof or HEAD
- THEN the response is the ordinary `404`

### Requirement: Presentation comes from the signed release

Release routes SHALL set media type and filename from the release, with
`Content-Disposition: attachment` and `X-Content-Type-Options: nosniff`. Alias responses
SHALL require revalidation. Release responses MAY be cached for at most 24
hours.

#### Scenario: Presentation cannot be changed by the client

- GIVEN a release artifact
- WHEN a client requests it with a query string or header that suggests another
  filename or type
- THEN the signed values are sent

### Requirement: Download slots use a trusted client address

A public client SHALL be identified for concurrency by an address the host gateway set.
The managed read listener SHALL serve one request per connection, so a later request
cannot supply its own address.

#### Scenario: Forged client address

- GIVEN a client that already has 4 active responses
- WHEN it sends another request with a forged `X-Forwarded-For`, on a new or a
  reused connection
- THEN it does not get a fifth slot

### Requirement: Metadata disclosure is limited

Public responses SHALL disclose only the signed public records, the artifacts and
the documented compatibility fields. Receipts, nonces, upload times, source
addresses, quotas, deduplication, cache state, exposure flags and B2 details SHALL
NOT appear in responses or errors. Logs SHALL omit intents, nonces and receipt IDs.

A restricted publication SHALL be indistinguishable from an absent one on every
route.

#### Scenario: Restricted publication probe

- GIVEN a restricted release in a test configuration
- WHEN an unauthorized client requests its name, release, artifacts, root and
  proof with GET and HEAD
- THEN the responses equal those for an absent publication apart from the date
- AND no cache or B2 access occurs

### Requirement: Personal and guild objects are encrypted first

A restricted release SHALL carry an encryption descriptor for every artifact, and
clients SHALL encrypt before hashing and upload. The service SHALL refuse restricted
releases unless an operator enables them, and SHALL grant no reads of them under this
change. It SHALL NOT treat the descriptor as evidence of encryption.

A restricted release SHALL be refused if it names a root recorded as previously
exposed in guest storage.

#### Scenario: Default configuration

- GIVEN a restricted release with valid receipts
- WHEN it is committed under default configuration
- THEN it is refused

#### Scenario: The pilot client uploads

- GIVEN restricted uploads are enabled for a test
- WHEN the pilot client publishes a known plaintext
- THEN the captured body does not contain it
- AND the root is that of the ciphertext

#### Scenario: Previously exposed bytes

- GIVEN a root in the imported guest inventory
- WHEN a restricted release names it
- THEN the release is refused
- AND a public release naming it can be accepted

### Requirement: Existing Edgebox download URLs keep working

The managed gateway SHALL serve the four `/edgebox/latest` URLs and `/health` on the
existing host for GET and HEAD. Status, media type, filename, length, body and ignored
query strings SHALL match `image-http` for the same release, apart from the differences
listed in the design. `/edgebox/latest` SHALL keep all its fields and MAY add
`publication`.

#### Scenario: Parity

- GIVEN the same release in both services
- WHEN each existing URL is requested with GET, HEAD and a query string
- THEN the responses differ only in the differences listed in the design

#### Scenario: The head has expired

- GIVEN an expired head
- WHEN `latest` is requested
- THEN the response is `503`
- AND permanent URLs of retained releases still work

### Requirement: Alias downloads cannot join two versions

The `/edgebox/latest` file URLs SHALL answer directly and SHALL NOT redirect. They SHALL
ignore `Range` unless a strong `If-Range` matches the current artifact. Permanent release
URLs SHALL accept a bare `Range`.

#### Scenario: curl resumes latest after it moved

- GIVEN a partial file from release A and a head that now names release B
- WHEN `curl -L -C -` resumes `/edgebox/latest.img.xz`
- THEN curl reports that it cannot resume
- AND the partial file is unchanged

#### Scenario: curl resumes a permanent URL

- GIVEN a partial file from a permanent release URL
- WHEN `curl -C -` resumes it after the head moved
- THEN the finished file matches that release's SHA-256

#### Scenario: A browser resumes latest

- GIVEN a paused browser download with a strong `ETag`
- WHEN it resumes with `If-Range`
- THEN it gets `206` if the artifact is unchanged
- AND the whole new file with `200` if it changed

### Requirement: Edgebox CI has narrow signing authority

CI SHALL sign with a delegate limited to the Edgebox image name and to upload, release
and head rights. The key SHALL be available only to a job that runs no build code. CI
SHALL NOT hold the owner key, a B2 key or a withdrawal right.

#### Scenario: Build code looks for the key

- GIVEN a build step that prints its environment and searches its filesystem
- WHEN the workflow runs
- THEN the signing key is not in that job

### Requirement: Edgebox CI verifies before it advances

CI SHALL publish the image, checksum file and build record as one release. Before it
advances the head it SHALL download all three through the public host, verify roots and
SHA-256, and check that the build record names the same commit and digest. It SHALL NOT
advance past a release with an equal or higher build number.

#### Scenario: CI stops part-way

- GIVEN a working `latest`
- WHEN CI dies during upload, after the release commit, or during verification
- THEN `latest` still serves the previous release
- AND rerunning the job completes without manual cleanup

#### Scenario: An older build finishes last

- GIVEN builds 40 and 41, with 41 already current
- WHEN build 40 reaches the head step
- THEN its release stays committed
- AND `latest` still names build 41

#### Scenario: The build record does not match

- GIVEN a build record with another image digest
- WHEN CI verifies the release
- THEN the head does not move

### Requirement: The Edgebox cutover can be reversed

The switch from `image-http` SHALL be one host gateway route change and SHALL NOT cut
off running downloads. Until retirement, CI SHALL publish to both services so that the
old route can serve the current image. Release rollback SHALL use a new signed
head.

#### Scenario: The route is switched back

- GIVEN the public host served by the managed gateway
- WHEN the operator restores the old route
- THEN new requests reach `image-http` with the current image
- AND downloads already running on the managed gateway finish

### Requirement: Publication state survives a Mjolnir deploy

Publication state SHALL live outside the Mjolnir release tree. A deploy or a deploy
rollback SHALL NOT change it.

#### Scenario: Mjolnir is redeployed during a download

- GIVEN a verified CLI download in progress
- WHEN Mjolnir is redeployed and then rolled back to its previous release
- THEN the CLI resumes the same release and finishes
- AND head sequence, releases and pins are unchanged

### Requirement: Retirement needs evidence

`image-http` and its token SHALL NOT be retired until parity, a 14-day soak, a release
rollback, a Mjolnir redeploy and a rebuild from B2 have recorded evidence.

#### Scenario: Retirement without evidence

- GIVEN any missing evidence item
- WHEN someone proposes removing `image-http` or its token
- THEN the change is rejected against this requirement


### Requirement: Receipt and release isolation

The service SHALL verify durable data and index digests even on dedup.
Upload authority, receipts, recovery and release reuse SHALL bind the exact
namespace and name. A release-bound request SHALL enforce its release independently.

#### Scenario: Same owner, different name

- GIVEN a valid receipt for name A
- WHEN a delegate tries to publish that root for B using only that receipt
- THEN no release commits

#### Scenario: A release loses authority between windows

- GIVEN releases A and B sharing one object
- WHEN A is withdrawn before the next proof request bound to A
- THEN the request fails without falling back to B

### Requirement: Managed storage pins verified versions

The host SHALL bind each logical root to one verified pair of physical
versions through the sequencer. It SHALL never fall back to the current
version, and SHALL reject unavailable or inconsistent mappings.

#### Scenario: Lost completion response

- GIVEN the object is stored but the index response was lost
- WHEN the upload ends without verified versions
- THEN no mapping or receipt is issued and an authenticated retry uses fresh keys

#### Scenario: Conflicting readback

- GIVEN a pinned object and proof index
- WHEN a range returns a different version or storage denies access
- THEN the request fails without replacing either version

#### Scenario: Restart

- GIVEN a verified mapping stored in the sequencer
- WHEN the service restarts and an upload for the same root arrives
- THEN it verifies both pinned versions again without a new PUT
