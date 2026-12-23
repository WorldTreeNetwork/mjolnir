# Design: verified blob downloads

**Change:** `add-verified-blob-downloads`
**Status:** PENDING
**Parent:** ADR 0023, ADR 0003

The spec delta is the contract. This file holds the reasons, the measured
facts, the inventories and the budgets.

## Notation

| Symbol | Meaning |
|---|---|
| `R` | Pinned 32-byte unkeyed BLAKE3 root of the stored bytes |
| `L` | Pinned object length in bytes |
| `GROUP` | 16,384 bytes (16 BLAKE3 chunks, bao-tree block log 4) |
| `G` | Leaf groups in the object, `max(1, ceil(L / GROUP))` |
| `H` | Tree height, `ceil(log2(G))` |
| `[S, E)` | Effective interval, half-open, in bytes |
| `g` | Leaf groups inside `[S, E)` |

## Pins

### D1. Profile `bao-g16-v1`

The name fixes the hash (unkeyed BLAKE3), the group size, both encodings and
the one-interval request. Changing any of them needs a new profile name, a new
route version and a new index prefix. The profile is not negotiated.

### D2. Stored index

The index is the postorder outboard: one 64-byte pair, left CV then right CV,
for each internal node, children before parents. It has no header, length,
root or trailer. Its size is `64 * (G - 1)`, and it is absent when
`L <= GROUP`.

This is the output of `bao_tree::io::sync::outboard_post_order` with
`BlockSize::from_chunk_log(4)`. Recrypt and Hydrate produce the same bytes.
For a fixed object the index has one correct value, so two builders that race
write identical bytes.

### D3. Range response

The request names `S` and `E`. `S` is a multiple of `GROUP`. The requested end
is a multiple of `GROUP` or exactly `L`, and the effective end is
`min(E, L)`. Both sides compute the effective interval from the same inputs.

The body is the bao-tree response encoding for that interval: a preorder walk
of the pruned tree, a 64-byte pair for each visited internal node and the raw
bytes of each selected group. Nothing precedes the first pair. Its length is
known before any origin read:

```
encoded_len = (E - S) + 64 * parents(G, S, E)
parents     <= (g - 1) + 2 * H
```

`parents` is the number of internal nodes whose span intersects the interval.
The bound was checked for every interval of every tree up to 199 groups.

A library caller passes chunk range `S / 1024 .. ceil(E / 1024)`.

### D4. No length prefix, and what length means

iroh-blobs puts an 8-byte little-endian length before its Bao response. Here
both sides already hold `L`, and a second copy would invite a client to believe
it. An Iroh adapter strips the prefix, compares it with the pinned length, and
then handles the same body.

**An interior proof does not authenticate the length.** The decoder uses `L`
only to shape the tree. Any wrong length that gives the same path to the
selected groups decodes successfully. bao-tree 0.16.1 with a true length of
49,252 and interval `[16384, 32768)` gave:

| Claimed length | Result |
|---:|---|
| 32,868 / 40,000 / 49,251 / 49,253 / 65,536 | decodes, 16,384 correct bytes |
| 65,537 / 65,636 | parent hash mismatch |

The bytes are still correct at their offsets. The length claim is unproven.
Only a proof that includes the final group proves it, because the final leaf
binds its chunk counter and its size. On the final group, claims of `L - 1` and
`L + 1` failed for all 14 lengths tried, from 16,385 to 131,073.

So the length must come from a trusted source, or the client must verify the
final group first. The gateway refuses a pinned length that differs from
storage, but that check helps honest parties only. A "wrong length" fixture has
to use the final group. An interior interval is a fixture for the opposite
fact, that decoding succeeds.

### D5. Empty objects and library edges

| Input to bao-tree 0.16.1 | Behaviour |
|---|---|
| Decode with an empty chunk range | panics |
| `encode_ranges` with an empty chunk range | panics |
| `encode_ranges_validated` with an empty chunk range | returns 0 bytes |
| Interval wholly past EOF | returns the final group |
| One extra byte after the body | not reported; the byte is left unread |

The gateway and client therefore handle these cases before the library:

- `L = 0` has one interval, `[0, 0)`, and an empty body. Verification is the
  comparison `R == BLAKE3("")`.
- For `L > 0`, `S >= L` and `S >= E` are errors.
- The client reads to end of body and rejects trailing bytes.

### D6. Validated encoding, index first

Every parent on the path can be checked without object data. The gateway loads
the index spans, checks them down from `R`, and reads and checks the first
group before it sends a status. A missing or damaged index is then a clean
error, not a cut-off `200`. Later groups are checked before they are sent, and
a failure aborts the response.

A bad index can make a proof unavailable. It cannot make a false one.

### D7. Index namespace

`PUT .obao` is an open guest route that accepts any bytes, and an existing test
depends on that. The derived index lives at `proof/v1/b3/{base58}.obao`, which
no route maps to. Nothing reads a guest sidecar as proof input or as a hint.

The living spec rejects a parallel path scheme for the same objects. A derived
index is not an object: it has no hash address, cannot be fetched and can be
rebuilt. The modified requirement says so and limits the exception to it.

There is no readiness flag, since a flag could disagree with storage. The proof
is ready when the index exists at its exact size and the needed path validates.
A crash before the index write leaves it absent, which reads as unavailable.

### D8. Acceptance stays separate

`2xx` on `PUT` still means only that B2 confirmed the object. Index failure is
logged and does not change the response.

`5f45b113` builds inside the `PUT` handler and waits without a limit for one of
two builder permits. Sites calls the door with a 30-second timeout, so a small
upload behind two large builds could time out after being accepted. The delta
forbids holding the response for a permit. Use nonblocking admission and retain the open file across cache promotion. A busy builder logs the need for repair.

### D9. Gateway placement

The gateway is a second router and listener in the door process. It gets a
read-only store trait with no `put`. The living spec makes the door the only
holder of B2 credentials, and a separate process would need its own key or an
extra internal hop. `mjolnir-weew.8` can split it when managed storage has its
own credentials.

It is off unless a bind is set, and it refuses any non-loopback address. There
is no override flag. Opening it up is a later change with its own review.

### D10. Policy before lookup

The policy receives the operation, representation, root and requested interval.
An allow decision carries `L`, the allowed intervals, a principal key for
concurrency and an expiry. Because the decision supplies `L`, suffix and
open-ended ranges resolve without a metadata lookup, so nothing touches the
cache, index or B2 before authorization.

The check covers the bytes that will actually be sent. `If-Range` that no longer
matches, or an ignored `Range`, turns a small request into the whole object. If
the grant does not cover `[0, L)`, that response is denied.

A proof reveals sibling chaining values. They are digests, not neighbouring
bytes, but they let someone confirm a guess about low-entropy neighbours. Fields
that need independent confidentiality belong in separate objects, as ADR 0023
already says.

### D11. Raw range rules

Raw follows RFC 9110. The choices it leaves open are:

| Case | Result |
|---|---|
| Malformed range, unknown unit, or more than one range | Ignore `Range`; `200`, authorized as the whole object |
| `If-Range` weak, a date, or a different tag | Same |
| Open or oversized last position | Clip at EOF |
| Suffix longer than the object | Whole object as `206` |
| First position at or past EOF, or suffix of zero | `416` with `bytes */L` |
| Any range on `HEAD` | Ignored |
| Non-zero suffix on an empty object | `200`, empty body, since `Content-Range` cannot express it |
| Position larger than 64 bits | First: `416`. Last: clip |

A `416` states the length, so it is sent only when the decision covers
`[0, L)`. Under a narrower decision an out-of-range request is a denial.
`If-Match` and `If-None-Match` are evaluated after authorization and existence,
in RFC 9110 order.

The proof endpoint has no HTTP ranges. Its interval is part of the URL, so a
complete proof is `200`, not `206`.

### D12. No partial cache

This change adds no partial cache. Range reads may use a whole object already in
`objects/`, but never create one. If measurements later justify a partial cache,
it needs its own directory, verified groups only and the shared disk budget.

`GET` fills in `objects/` are not hash-checked today. On the proof path a cached
leaf that fails verification is evicted and read once from B2.

## HTTP surface

```
GET|HEAD /storage/blob/b3/{hash}
GET|HEAD /storage/proof/v1/b3/{hash}?length=L&start=S&end=E
```

Integers are unsigned decimal with no sign and no leading zero. Every parameter
is required exactly once, and unknown parameters are errors.

| Proof response header | Value |
|---|---|
| `Content-Type` | `application/vnd.mjolnir.bao-g16-v1` |
| `Content-Length` | `encoded_len` |
| `Mjolnir-Blob-Root` | base58 root |
| `Mjolnir-Blob-Length` | `L` |
| `Mjolnir-Blob-Interval` | `S-E`, half-open and clipped |
| `ETag` | `"bao-g16-v1:{hash}:{L}:{S}-{E}"` |
| `Accept-Ranges` | `none` |
| `Cache-Control` | `private, no-store, no-transform` |

The echoed headers catch mix-ups. They are not evidence.

| Status | Code | When |
|---:|---|---|
| 400 | `bad-request` | Malformed hash, parameter or interval |
| 404 | `not-found` | Denied, or allowed and absent. Identical responses |
| 405 | none | Any method except `GET` and `HEAD` |
| 409 | `length-mismatch` | Authorized, but the pinned length differs from the decision or from storage |
| 413 | `interval-too-large` | Effective interval above the cap |
| 416 | `range` | Unsatisfiable raw range |
| 502 | `origin` | B2 failed, ignored the range or returned bad bytes |
| 503 | `proof-unavailable` | Index missing, wrong size or invalid |
| 503 | `busy` | Concurrency limit reached |
| 504 | `origin-timeout` | Origin deadline passed before the status was sent |

## Budgets

Set before performance work, as `mjolnir-weew.1` requires. They are limits, not
measurements. Raising one needs a recorded reason in this file.

### Origin, for one cold proof

| Budget | Limit |
|---|---|
| Effective interval | 16 MiB (1,024 groups) |
| Data requests | 1 |
| Data bytes | Exactly `E - S` |
| Index requests | 0 if `L <= GROUP`, otherwise `max(1, H - 10)` |
| Index bytes | 256 KiB |
| `HEAD` requests | 0. Lengths come from `Content-Range` |
| Retries | 1 per span, so at most twice every row above |
| Ignored `Range` | Abort on status. At most 64 KiB reaches the application |
| Client disconnect | At most 1 MiB more read from B2 |

Index reads merge spans whose gap is at most 64 KiB. Modelled worst cases over
boundary intervals and 20,000 random ones, for 1 and 1,024 groups:

| Object | `H` | Exact nodes, 1,024 groups | Merged requests | Bytes read |
|---:|---:|---:|---:|---:|
| 16 MiB | 10 | 1,023 | 1 | 65,472 |
| 1 GiB | 16 | 1,044 | 6 | 197,056 |
| 8 GiB | 19 | 1,050 | 9 | 197,312 |
| 1 TiB | 26 | 1,064 | 16 | 197,696 |

Unmerged, a single group of a 1 TiB object needs 26 index requests. A 1 MiB gap
saves four requests and reads 2 MiB, which is not worth it. The model is not a
test. `mjolnir-weew.3` has to count real requests.

A raw range uses one data request and reads exactly the requested bytes.

### Memory, disk and time

| Budget | Limit |
|---|---|
| Buffers owned by one proof response | 1 MiB, including index spans and output queue |
| Buffers owned by one raw response | 512 KiB |
| Active gateway responses | 32 total, 4 per principal |
| Process RSS growth | 128 MiB with 32 stalled readers |
| Index builders | 2 per process, 8 MiB each |
| Index scratch | `64 * (G - 1)`: 4 GiB less 64 bytes for 1 TiB |
| Repair | 1 object per invocation, 1 full origin read, no automatic retry |
| Policy decision | 2 s, then deny |
| Origin first byte / idle | 10 s / 15 s |
| Client write idle | 30 s |

Buffer limits do not depend on `L` or `E - S`. Whole-object raw responses have
no total deadline. They end on idle timeout or when the decision expires.

## Format inventory

Read from source on 2026-12-23. Recheck revisions before relying on a row.

| Consumer | Revision | Index | Wire | Work needed |
|---|---|---|---|---|
| Blob Door | `5f45b113` | Raw postorder, 16 KiB, at `proof/v1/` | Whole objects | This change |
| Recrypt `recrypt-core` | `0be9ed9` | Same bytes, as `.obao`; empty at or below 16 KiB | None. `decrypt_range` buffers all ciphertext and decodes every group | Range source in `mjolnir-weew.15` |
| Recrypt `recrypt-storage` | `0be9ed9` | `{prefix}/b3/{base58}.obao` | Whole objects | None |
| Hydrate | `c0925ac` | Same bytes, on local disk | None. `range_groups` hashes groups on their own | See below |
| API Proxy `blob-transfer` | `da5f390` | iroh-blobs 0.103.1 store, **preorder** | Same response after an 8-byte LE length | Adapter strips and checks the prefix |
| Sites and `mj` | `5f45b113` | Always empty today | 8-byte **BE** lengths around ciphertext and outboard | None. Unrelated framing |
| Lightning Mesh | `2be5ae4` | None | None | `mjolnir-weew.13` |

Four differences would cause silent bugs:

- iroh-blobs stores preorder. Its index files cannot be copied to `proof/v1/`,
  although the size is the same.
- iroh requests can select 1 KiB chunks. Below group resolution its response has
  extra parents and does not match this profile. API Proxy requests a range in
  16 KiB steps from its start, so it matches only when that start is aligned.
- Hydrate's `range_groups` prints the plain BLAKE3 of each group. That is not
  the group's chaining value and cannot be placed in a tree.
- Recrypt's plaintext and ciphertext offsets are equal because it uses a stream
  cipher. `bao_hash` is the root of the ciphertext. This contract covers stored
  bytes only.

### Deployment limits

| Component | Limit |
|---|---|
| Blob Door | 1 TiB object, 64 GiB cache, overlay bind only |
| B2 upload | Multipart above 64 MiB, 10,000 parts |
| Sites route and `mj` | 64 MiB body, 30 s door timeout |
| API Proxy | Loopback, 1 GiB object, 2 GiB session, 128 ranges, 8 transfers, 2 per peer, 5 min deadline |

API Proxy's limits and its `ikproxy-gwk.13` qualification stay with API Proxy.
Nothing here raises them.

## Licensing inventory

Taken from manifests and license files. This is an engineering inventory, not
legal advice.

| Source | Stated license | Holder named | Reuse here |
|---|---|---|---|
| `mjolnir_blob_door` | AGPL-3.0-or-later | World Tree Network Foundation | Home of the server code |
| `mjolnir_client`, `mjolnir_api`, `mjolnir_protocol` | MIT | same | Cannot depend on AGPL crates, per `NOTICE` |
| API Proxy `blob-transfer` | **None.** No license field or file | **None** | Owner authorized MIT OR Apache-2.0 extraction on 2026-12-23 |
| Hydrate | `UNLICENSED` | None | Do not copy. Interoperate on format only |
| Recrypt `core`, `storage`, `wire` | Apache-2.0 OR BSD-2-Clause-Patent | Identikey Inc. | Allowed with notices. Not needed here |
| Recrypt `server`, `cli`, `storage-auth` | AGPL-3.0-or-later | Identikey Inc. | Do not copy into MIT code |
| `identikey-protocol` | Apache-2.0 OR BSD-2-Clause-Patent | see repository | Used by `mjolnir-weew.11` |
| Lightning Mesh | AGPL-3.0-or-later | see repository | Do not copy into MIT code |
| `bao-tree` 0.16.1, `iroh-blobs` 0.103.1 | MIT OR Apache-2.0 | n0 | Allowed |

`mjolnir-weew.1` to `.4` copy no code from another repository. They add
`bao-tree` with default features off, which brings `positioned-io` (MIT),
`range-collections`, `binary-merge`, `inplace-vec-builder` and `ref-cast` (MIT
OR Apache-2.0), and `self_cell` (Apache-2.0 OR GPL-2.0-only, taken as
Apache-2.0).

On 2026-12-23 the rights holder explicitly authorized extracting API Proxy
blob-transfer code under MIT OR Apache-2.0. Use those terms for the shared
library and preserve existing notices. This authorization does not cover
other proprietary code or change third-party dependency licenses. Keep
AGPL-specific door integration outside the permissive CLI dependency graph.

The 2026-12-23 review updated the cargo-deny 0.20.2 advisory setting
and scoped the first-party conformance crate exception explicitly. The
workspace audit now runs and still rejects existing dependency licenses.
Run `cargo deny --locked --config ../deny.toml check licenses` from each
standalone crate as well. The CLI graph flags unicode-ident (Unicode-3.0)
and webpki-roots (CDLA-Permissive-2.0). Extraction rights do not override
the repository dependency policy.

## Acceptance matrix

The fixture owner chooses names and byte patterns. Every consumer runs the same
files. Sizes below were produced by bao-tree 0.16.1 and depend only on lengths.

### Positive

| `L` | Index bytes | Interval | Encoded bytes |
|---:|---:|---|---:|
| 0 | 0 | `[0, 0)` | 0 |
| 1 | 0 | `[0, 1)` | 1 |
| 16,383 | 0 | `[0, 16383)` | 16,383 |
| 16,384 | 0 | `[0, 16384)` | 16,384 |
| 16,385 | 64 | `[0, 16384)` | 16,448 |
| 16,385 | 64 | `[16384, 16385)` | 65 |
| 32,769 | 128 | `[16384, 32768)` | 16,512 |
| 32,769 | 128 | `[32768, 32769)` | 65 |
| 49,153 | 192 | `[16384, 49152)` | 32,960 |
| 49,153 | 192 | `[49152, 49153)` | 129 |
| 100,000 | 384 | `[16384, 49152)` | 33,024 |
| 100,000 | 384 | `[98304, 100000)` | 1,824 |
| 100,000 | 384 | `[0, 100000)` | 100,384 |

`end=16384` for `L = 1` clips to `[0, 1)` and gives the same body.

### Negative

| Case | Expected |
|---|---|
| Wrong root | No byte released |
| Wrong root with `L = 0` | Rejected by the empty-root comparison |
| Wrong length, final-group interval | Decode fails for `L - 1` and `L + 1` |
| Wrong length with the same path, interior interval | Decoding **succeeds**; length stays unproven |
| Right body, wrong offset | Hash mismatch |
| One flipped bit in a parent, in a leaf | Failure at that node; that group is not released |
| Body one byte short, one byte long | Failure |
| 8-byte length prefix left in place | Failure |
| Preorder index in place of postorder, three or more groups | `proof-unavailable` |
| Truncated index, index with extra bytes | `proof-unavailable` |
| Misaligned start, misaligned end that is not `L`, `S >= E`, `S >= L` | `400` before any origin read |

With two groups there is one node, so both orders give the same index.

## Options not taken

- **Serve `.obao` and let clients build proofs.** Costs up to 4 GiB of index for
  one range, and the guest route is writable.
- **Fold proofs into `206`.** Ordinary HTTP clients would save tree nodes as
  file content.
- **Several intervals per request.** Saves some repeated parents, but
  complicates authorization, retries and budgets. Clients can send windows.
- **Expand an unaligned interval for the caller.** ADR 0023 forbids rounding a
  grant outward. The caller asks for the aligned interval it wants.
- **Store a readiness marker.** See D7.

## Unverified

- Request counts and RSS against real B2. `mjolnir-weew.3` measures them.
- That B2 always returns a usable `Content-Range` total through this SDK. If it
  does not, allow one `HEAD` and change the budget here.
- That the production B2 key can use the `proof/v1/` prefix. The runbook tells
  the operator to check before rollout.
