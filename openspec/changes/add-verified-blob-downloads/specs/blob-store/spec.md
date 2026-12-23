## MODIFIED Requirements

### Requirement: Consume recrypt-storage; do not grow a third layout

Providers and clients SHALL preserve recrypt-storage keys and hashes exactly.
Only a reproducible, noncanonical index MAY live at
`proof/v1/b3/{base58(hash)}.obao`. Object and guest sidecar routes SHALL NOT
access it. No alternate object layout is permitted.

#### Scenario: A Taskmaster-only key scheme is proposed

- GIVEN a change that stores objects at `/taskmaster/{uuid}` or under
  SHA-256 of the filename
- WHEN it is reviewed
- THEN it is rejected against this requirement

#### Scenario: Object bytes are proposed under the proof prefix

- GIVEN a change that stores object bytes, or bytes that cannot be
  rebuilt from an object, under `proof/v1/`
- WHEN it is reviewed
- THEN it is rejected against this requirement

## ADDED Requirements

### Requirement: Verified downloads use the bao-g16-v1 profile

Verified downloads SHALL use profile `bao-g16-v1`: unkeyed BLAKE3 over
the stored bytes with 16,384-byte leaf groups. The 32-byte root and the
object length SHALL be inputs to verification. They SHALL come from the
caller's trusted source and SHALL NOT be taken from a proof response,
a provider hint or an ordinary HTTP header.

A change to the hash, group size, index order, response order or framing
SHALL use a new profile name, a new route version and a new index prefix.

#### Scenario: One root across consumers

- GIVEN the shared fixtures for lengths 0, 1, 16383, 16384, 16385, 32769,
  49153 and 100000
- WHEN the door, a standalone client and the API Proxy adapter process them
- THEN all three agree on the root, the index bytes and the response bytes

#### Scenario: The server states a different length

- GIVEN a client that pinned length `L`
- WHEN a response header states another length
- THEN the client fails the operation
- AND it does not replace its pinned length

### Requirement: The proof index is a raw postorder outboard

The index for an object of length `L` SHALL be the postorder sequence of
64-byte pairs, left chaining value then right, for every internal node of
its 16 KiB group tree. It SHALL NOT contain a length prefix, header, root
or trailer. Its size SHALL be `64 * (ceil(L / 16384) - 1)` bytes. An object
of at most 16,384 bytes SHALL have no index and SHALL verify without one.

#### Scenario: Index sizes at group boundaries

- GIVEN objects of 16384, 16385, 32769 and 49153 bytes
- WHEN the door derives their indexes
- THEN the first has no index object
- AND the others have indexes of 64, 128 and 192 bytes

#### Scenario: An iroh-blobs index is supplied

- GIVEN a preorder outboard for an object of at least three groups
- WHEN it is placed at that object's index key
- THEN a proof whose path it corrupts is refused as unavailable

### Requirement: A proof covers one group-aligned interval

A request SHALL use one checked u64 half-open interval. Start MUST align to
16 KiB. End MUST align or equal pinned length. Clip end to EOF. Require
start below effective end, except [0,0) for empty objects. Reject invalid
requests before origin access and never round outward.

#### Scenario: The end is past EOF

- GIVEN an object of 100000 bytes
- WHEN a client requests `[98304, 114688)`
- THEN the effective interval is `[98304, 100000)`
- AND the response contains 1,696 object bytes

#### Scenario: An unaligned interval is requested

- GIVEN an object of 100000 bytes
- WHEN a client requests a start of 1000, or an end of 20000
- THEN the server refuses the request
- AND it does not return the enclosing groups

#### Scenario: The start is at EOF

- GIVEN an object of 32768 bytes
- WHEN a client requests a start of 32768
- THEN the server refuses the request
- AND it does not return the final group

### Requirement: A proof response is an unprefixed Bao range encoding

Send the exact Bao preorder range encoding. Each intersecting parent SHALL
emit a 64-byte pair and selected leaves emit raw bytes. Set Content-Length
to the exact size. Omit prefix and trailer. Transport adapters SHALL strip
any size prefix and reject a mismatch with pinned length.

#### Scenario: Encoded sizes match the profile

- GIVEN an object of 49153 bytes
- WHEN a client requests `[16384, 49152)` and then `[49152, 49153)`
- THEN the bodies are 32,960 and 129 bytes
- AND each equals the `Content-Length`

#### Scenario: An iroh response is adapted

- GIVEN an iroh-blobs response for the same group-aligned interval
- WHEN the adapter removes and checks its 8-byte little-endian length
- THEN the remaining bytes equal the `bao-g16-v1` body

### Requirement: Clients verify before releasing bytes

Clients SHALL pin root, length and interval, verify each path before release
and reject coding, wrong metadata, truncation or trailing bytes. Retain only
verified groups after failure. Never mark failed intervals complete. Check
empty roots against BLAKE3 of empty input. Interior proofs cannot establish
size. Require trusted length and never infer integrity from HTTP status.

#### Scenario: Tampered input

- GIVEN a wrong root, a flipped parent bit, a flipped leaf bit, or a body for
  a different offset
- WHEN the client decodes it
- THEN it fails
- AND it releases no byte of the group that failed

#### Scenario: Wrong length on the final group

- GIVEN an object of length `L` with more than one group
- WHEN a client verifies its final-group response under `L - 1` or `L + 1`
- THEN verification fails

#### Scenario: Wrong length on an interior group

- GIVEN an object of 49252 bytes and its response for `[16384, 32768)`
- WHEN a client decodes it under a claimed length of 40000
- THEN the bytes may verify
- AND the client does not report the length as proven

#### Scenario: Trailing bytes

- GIVEN a valid body followed by one extra byte
- WHEN the client decodes it
- THEN the response is rejected

#### Scenario: Empty object with the wrong root

- GIVEN a pinned length of 0 and a root that is not BLAKE3 of the empty string
- WHEN the client receives an empty body
- THEN verification fails

### Requirement: Proof indexes are derived after acceptance

After B2 confirms creation above 16 KiB, derive the protected index from
checked data, verify root and confirm index size. Guest sidecars SHALL NOT
participate. PUT acceptance SHALL remain independent of index state and
never wait for capacity. Allow two streaming builders per process with
reserved scratch. Missing, mis-sized or invalid indexes are unavailable.

#### Scenario: The index write fails

- GIVEN B2 confirms an object
- AND the index write then fails
- WHEN the `PUT` completes
- THEN it returns `201`
- AND a proof request reports `proof-unavailable`

#### Scenario: The door dies between object and index

- GIVEN B2 confirms an object and the door dies before the index is written
- WHEN the door restarts
- THEN the object can still be read by hash
- AND its proof is unavailable until repair

#### Scenario: Concurrent PUTs of the same bytes

- GIVEN several clients `PUT` the same object at once
- WHEN they complete
- THEN every index version written has identical bytes
- AND no reader sees a partial index

#### Scenario: A guest writes a false sidecar

- GIVEN an object with a derived index
- WHEN a guest `PUT`s different bytes to its `.obao` route
- THEN the legacy route behaves as before
- AND the derived index and its proofs are unchanged

#### Scenario: Both builders are busy

- GIVEN two large indexes are being built
- WHEN a third object is confirmed by B2
- THEN its `PUT` returns without waiting for a builder

### Requirement: Index repair is explicit and bounded

An operator SHALL be able to rebuild one index by object hash. Repair SHALL
stream canonical B2 bytes once and SHALL check the derived root before it
writes. It SHALL NOT trust the disk cache, an existing index or a guest
sidecar. It SHALL refuse an object above a stated size limit. A failed repair
SHALL leave the stored index unchanged and SHALL exit with an error.

A read request SHALL NOT start a repair.

#### Scenario: A corrupt index is repaired

- GIVEN an index whose bytes are wrong but whose size is right
- WHEN the operator repairs that hash
- THEN the index equals the originally derived bytes
- AND the object root and object bytes are unchanged

#### Scenario: The canonical object is corrupt

- GIVEN stored bytes that do not hash to their key
- WHEN repair runs
- THEN it fails
- AND it writes no index

### Requirement: Cold ranges read only what they need

Cold reads SHALL fetch exactly the selected bytes in one B2 range plus at
most 256 KiB of proof index in max(1, tree height − 10) reads, none for
one group. Retry a failed span once at most. Check status, range and total
before body use. Reject ignored ranges immediately. Stream with backpressure,
cancel on disconnect and cap buffers at 1 MiB for proof or 512 KiB raw.

#### Scenario: The middle of a large object

- GIVEN an 8 GiB object with an index and an empty cache
- WHEN a client requests a 16 MiB interval from its middle
- THEN B2 serves one data request of 16 MiB
- AND at most 9 index requests totalling at most 256 KiB
- AND no request for the whole object

#### Scenario: B2 ignores the range

- GIVEN an origin that answers a ranged request with `200` and the whole object
- WHEN the door reads the status
- THEN it aborts that response and reports an origin error
- AND at most 64 KiB of its body reached the application

#### Scenario: The origin body is truncated

- GIVEN an origin that closes before the requested span is complete
- WHEN the retry also fails
- THEN the client does not receive a complete response

#### Scenario: Many slow clients

- GIVEN 32 clients that stop reading 16 MiB proof responses
- WHEN the output buffers fill
- THEN process RSS grows by at most 128 MiB
- AND origin reads pause or time out

### Requirement: Partial reads never become whole-object cache entries

A raw or proof range read SHALL NOT create or replace a file in `objects/`.
It MAY read from a whole object already there. A cached group that fails proof
verification SHALL be evicted and read from B2 at most once.

#### Scenario: A range read is followed by a whole read

- GIVEN an empty cache
- WHEN a client reads a middle range and another then requests the whole object
- THEN the second client receives the whole object
- AND the first read left no file under `objects/`

#### Scenario: The cached object is damaged

- GIVEN a cached object with one damaged group
- WHEN a client requests a proof covering it
- THEN the damaged bytes are not sent
- AND the group is read from B2

### Requirement: The read gateway is separate and off by default

The gateway SHALL use its own listener and SHALL have no path to a write
operation. The overlay listener SHALL NOT serve gateway routes, and the
gateway SHALL NOT serve `PUT` or `.obao`. No gateway listener SHALL start
unless a bind address is configured. The door SHALL refuse to start if that
address is not loopback. `BLOB_DOOR_ALLOW_NONLOCAL` SHALL NOT relax this.

Enabling a non-loopback bind SHALL require a later reviewed change.

#### Scenario: Default configuration

- GIVEN no gateway bind is set
- WHEN the door starts
- THEN only the existing overlay listener is open

#### Scenario: A non-loopback bind

- GIVEN a gateway bind of `0.0.0.0`, `::` or the overlay address
- AND `BLOB_DOOR_ALLOW_NONLOCAL=1`
- WHEN the door starts
- THEN it refuses to start

#### Scenario: A write reaches the gateway

- GIVEN a running gateway
- WHEN a client sends `PUT`, `POST` or `DELETE` to any object path
- THEN the response is `405`
- AND the body is not stored

### Requirement: The gateway denies by default

Before storage access the gateway SHALL require live permission for operation,
representation, root and actual coverage including fallback. Policy supplies
length and intervals. Deny by default, on error or after 2 s. Stop on expiry.
Never widen. Missing and denied GET and HEAD responses SHALL be indistinguishable
for both formats and disclose no object, credential or cache details.

#### Scenario: Denied requests do not reveal existence

- GIVEN one stored object, one cached object, one with no index and one absent
- WHEN an unauthorized client requests raw and proof forms of each
- THEN all responses are identical apart from the date
- AND no cache, index or B2 access occurs

#### Scenario: A range grant and a stale If-Range

- GIVEN a decision that allows only `[0, 16384)` of a larger object
- WHEN the client sends that range with an `If-Range` that does not match
- THEN the full-body fallback is denied
- AND no object byte or length is sent

#### Scenario: A sidecar is requested

- GIVEN any client of the gateway
- WHEN it requests `/storage/blob/b3/{hash}.obao` or a `proof/v1/` key
- THEN no index bytes are returned

### Requirement: The gateway serves raw GET and HEAD

GET and HEAD /storage/blob/b3/{hash} SHALL serve identity bytes or metadata
with exact length, Accept-Ranges: bytes and strong "b3-{hash}" ETag. Ignore
Range on HEAD. Follow design D11 for clipped single ranges (206), whole-grant
416 with bytes */length, restricted denial, full fallback and empty suffix
handling. Never label raw responses verified.

#### Scenario: Range forms

- GIVEN an authorized object of 100000 bytes
- WHEN a client sends `bytes=0-0`, `bytes=99990-`, `bytes=-10` and
  `bytes=99990-200000` in separate requests
- THEN each returns `206` with 1, 10, 10 and 10 bytes
- AND `Content-Range` states a total of 100000

#### Scenario: Unsatisfiable ranges

- GIVEN a client authorized for all of a 100000-byte object
- WHEN a client sends `bytes=100000-` or `bytes=-0`
- THEN the response is `416` with `Content-Range: bytes */100000`

#### Scenario: If-Range

- GIVEN a client authorized for the whole object
- WHEN it sends a range with the matching strong `ETag`, and then with a weak
  or different one
- THEN the first response is `206`
- AND the second is `200` with the whole object

#### Scenario: HEAD with a range

- GIVEN an authorized object of 100000 bytes
- WHEN a client sends `HEAD` with `Range: bytes=0-9`
- THEN the response is `200` with `Content-Length: 100000` and no body

### Requirement: The gateway serves versioned proofs

GET and HEAD /storage/proof/v1/b3/{hash} SHALL require only canonical unsigned
length, start and end once each. Cap at 16 MiB. Follow the design HTTP surface
for 200 headers and ignore Range. HEAD skips data reads. Before GET status,
validate all emitted index nodes and the first group. Verify each subsequent
group before sending. Abort short on failure. Never substitute raw data.

#### Scenario: A proof decodes

- GIVEN an authorized object with a valid index
- WHEN a client requests an aligned interval of at most 16 MiB
- THEN the response decodes against the pinned root and length to exactly
  those bytes

#### Scenario: The index is missing or corrupt

- GIVEN an authorized object larger than 16 KiB
- AND an index that is missing, truncated or damaged on the requested path
- WHEN a client requests a proof
- THEN the response is `503` with code `proof-unavailable`
- AND no object bytes are sent

#### Scenario: The pinned length is wrong

- GIVEN an authorized object of 100000 bytes
- WHEN a client requests a proof with `length=100001`
- THEN the response is `409` with code `length-mismatch`

#### Scenario: The interval is too large

- GIVEN an authorized object larger than 16 MiB
- WHEN a client requests an effective interval above 16 MiB
- THEN the response is `413`
- AND no origin read occurs

#### Scenario: Corruption after the first group

- GIVEN a canonical object whose third group is damaged
- WHEN a client requests a proof covering the first four groups
- THEN the damaged group is not sent
- AND the connection closes before `Content-Length` bytes

### Requirement: Gateway concurrency is bounded

The gateway SHALL allow at most 32 active responses and 4 for each principal
named by a policy decision. Excess requests SHALL receive `503` with code
`busy` before any origin read. A slot SHALL be released on completion, error,
timeout or disconnect. Origin reads SHALL time out after 10 seconds without a
first byte or 15 seconds idle, and client writes after 30 seconds without
progress.

#### Scenario: One principal opens too many responses

- GIVEN a principal with 4 active responses
- WHEN it opens a fifth
- THEN that request is refused as busy
- AND another principal can still read

#### Scenario: Clients disconnect

- GIVEN 32 active responses whose clients disconnect
- WHEN the gateway observes the disconnects
- THEN 32 new responses can start
