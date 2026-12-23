# ADR 0023 — Verified blob downloads and publications

2026-12-23 · Accepted direction · Implementation pending · Beads epic `mjolnir-weew`

This extends [ADR 0003](0003-blob-store-mesh.md). The [blob-store spec](../../openspec/specs/blob-store/spec.md)
defines shipped behavior. This decision grants no network exposure and changes
no durability promises. Record protocol changes in OpenSpec before rollout.

## Ownership

Mjolnir owns a standalone Rust transfer library in its native workspace.
Extract the reusable parts of API Proxy's `crates/blob-transfer` behind
versioned interfaces. A client can link it without BEAM, B2, a proxy runtime
or a secret store. Check license and dependency compatibility before moving
code. Run the same conformance fixtures in both consumers before retiring
duplicate logic.

- The library plans missing ranges, schedules providers, decodes proofs,
  applies backpressure and writes verified extents. HTTP and Iroh implement
  the same source interface. A local file or sparse cache implements the sink.
- Blob Door owns ingestion, B2 range reads, proof construction and the SSD
  cache. A separate read gateway enforces policy before accessing any of them.
  Keep the existing overlay PUT route off the public listener.
- API Proxy retains secret custody, BEAM leases, worker fencing, the restricted
  adapter and its release gate. IdentiKey defines the blob-use profile.
  Recrypt owns encryption and key grants. Edgebox first publishes an image
  and later becomes an optional provider.

The starting points are API Proxy's ADR 0002, living blob-transfer spec and
`fetch.rs`, `transport.rs`, `auth.rs` at da5f390, IdentiKey Protocol's
`docs/standards/identikey-capability-v1.md` at d04d432, Recrypt's
`hybrid::decrypt_range` at 0be9ed9 and Hydrate's `src/hash.rs`.
Recheck revisions, wire formats and qualification evidence at implementation.

## One download, two representations

Resolve a signed name once. Pin the expected BLAKE3 root of stored bytes,
length and encoding for the entire operation, including recovery. An explicit
trusted root and length work without a name. Provider hints only locate bytes.

1. **Storage.** Keep B2 canonical at `blob/b3/{base58}`. Generate the postorder
   Bao outboard at ingest using 16 KiB groups. Small objects fit in one group.
   Validate sidecars against the data, protect them against independent overwrite
   and publish proof readiness only after durable confirmation. Preserve legacy
   object acceptance. Repair missing or corrupt indexes in a bounded background
   job. A verified read fails explicitly while unavailable. Test empty objects,
   group boundaries, the final short group and cross-project vectors.
2. **HTTP.** Serve raw GET and HEAD with stable length, strong representation
   ETag, single byte ranges, If-Range, 206, Content-Range and 416 per
   [RFC 9110](https://www.rfc-editor.org/rfc/rfc9110.html#section-14). Authorize
   the actual response, including full-body fallback. Avoid transparent
   recompression. A separate versioned proof endpoint streams Bao range frames
   for the pinned object. Never treat ordinary 206 as evidence of integrity.
   Coalesce adjacent origin reads and fetch only required B2 data and index
   spans on a cold miss. Reject unexpected full responses before buffering.
3. **Verification.** Decode against the pinned root, size and requested offsets
   before exposing bytes. Cap requests, fragments, proof overhead, buffers,
   concurrent peers and disk use. Use checked 64-bit offsets and bounded
   windows even for outboards and progress maps. Replace the fetcher's
   in-memory result map with a streaming sink. Batch adjacent groups.
   Keep object size, per-grant wire budget and idle deadlines independent.
   Renew authorization between windows when necessary.
4. **Resume.** Write verified data durably before committing its extent to a
   crash-safe journal keyed by object and destination. Reverify uncertain or
   locally mutable extents. Never infer coverage from file length. Retry only
   gaps, penalize corrupt sources and atomically expose a completed file.
   Distinguish requested-range completion from whole-object completion.
   Test process death, disk full, cancellation, changed aliases and slow sinks.
   Measure peak memory for a multi-GiB transfer and sparse offsets beyond
   1 TiB under a fixed working-set budget.

## Publications and authorization

A publication is an owner's signed policy for an immutable reference.
Bind namespace, name, sequence, root, length, media type, safe filename,
visibility and validity to the issuer. Verify namespace authority, pin data
and proofs before committing metadata, and advance aliases atomically with
monotonic sequence checks. Protect clients against stale heads with expiry
and remembered sequence. Keep prior releases addressable under retention.
A public alias resolves to a stable publication URL. Raw hash reads require
a matching live publication or an authorized grant. Deduplication confers
no publishing rights. Require an authenticated ownership receipt for publish,
including deduplicated uploads. Verify the authenticated full upload even
on a dedup hit, or require an explicit publishing delegation from an owner.
A legacy PUT, HEAD or known hash supplies no such receipt. Unpublish one
reference independently of others. Account for pins, in-flight retention and backup before reclamation.

Use a single durable host sequencer for publication order. B2 holds canonical
blob bytes and version-pinned journal backups. If the primary is lost, require
independent evidence of the last committed state and exclusion of the old
host before restoring. Stay offline while either remains uncertain.

A dedicated offline Edgebox identity authorizes the CI key for upload, release
and head updates only. Renew the signed head weekly for up to 90 days. On
expiry, mutable aliases return 503. Permanent URLs follow release retention
and withdrawal independently.

The legacy overlay allows cross-guest reads by hash. Give managed objects a
separate B2 security boundary (for example a dedicated bucket with the same
key layout), credentials and cache namespace from the first publication.
Legacy GET, HEAD, PUT and .obao paths must never reach managed state. Preserve
existing cross-guest behavior for legacy objects. Migration cannot make
previously exposed bytes secret. Encrypt personal and guild data above storage
from the first private pilot, before efficient partial decryption ships.

Public metadata is readable by design. Keep private metadata, proof paths,
HEAD, errors and cache hits behind the same policy. Separate cache keys by
representation and publication. Use short revalidation for aliases, private
no-store for restricted responses and explicit cache lifetimes for releases.
Withdrawal stops new origin access under that policy. Previously cached
public bytes and delivered keys cannot be recalled.

For private reads adopt a shared IdentiKey Biscuit blob-use profile. Trust
configured issuers, validate the signature chain and permit attenuation only.
Bind namespace, audience, read operation, exact hash and length or finite
manifest closure, allowed intervals, expiry, cumulative wire budget and
policy epoch. Keep publish, ingest, list and delete separate. An approved
short-lived bearer link deliberately grants possession-based access. Limit
that mode to a separate HTTP share audience. API Proxy always requires holder
proof. Exchange an opaque revocable handle, redact it from logs and prevent
referrer leakage.
For holder-bound grants verify fresh single-use challenges binding token
identity, holder, audience, endpoint/session, scope, budget and expiry.
Derive holder facts from verified possession. A ticket, IP, login or
proxy-use token cannot satisfy this check.

Attenuation retains existing holder checks. To delegate to another key,
require issuer-mediated regrant after checking delegation authority. Preserve
all ancestor restrictions, shared budget and revocation lineage. Deny the
handoff if any constraint cannot be preserved.

Check every request against live authority. Reserve cumulative bytes including
proofs and retries across concurrent providers using one ledger or disjoint
leases. Charge descendants against the parent ceiling. Bound revocation delay
by lease expiry, cancel on epoch changes, and fail closed on stale authority.
Define offline policy explicitly. Audit decisions without tokens or payloads.

Use half-open internal intervals. Distinguish requested, authorized and proof
coverage. For native proofs require explicit authorization for every disclosed
group, including expanded edges. Never round a grant outward. A trusted gateway
can verify privately and return an exact raw slice. Use separate objects for
independently provable confidential fields.

## Rollout and evidence

1. Establish B2 range and proof correctness on a private fixture.
2. Extract the downloader and CLI. Preserve API Proxy's loopback provider
   directory, binds, disabled discovery and relay, 1 GiB object and 2 GiB
   session limits until its own qualification. Audit worker import limits
   separately. The general library takes explicit deployment limits.
3. Publish Edgebox's versioned image, checksum and build record from narrowly
   authorized CI. Advance latest only after verifying all three. Exercise
   browser download, curl resume, verified restart and rollback to a previous
   release via a newer signed head before retiring image-http.
4. Qualify restricted downloads against replay, attenuation, revocation,
   cross-tenant access and budget races. No production grant before adoption.
5. Enable opt-in Iroh providers via Mjolnir and Lightning Mesh. Configure
   listener interfaces, advertised addresses, authenticated peer directory,
   permitted relays and outbound destinations separately. Reject unapproved
   redirects, discovery, push and address hints. Test direct, relayed and
   denied routes, provider loss and mixed-source corruption. API Proxy's
   signed qualification remains independent.
6. Fetch and verify ciphertext before Recrypt decrypts selected ranges on
   the authorized client. Keep keys away from providers. Bind plaintext
   offsets to authenticated encryption metadata. Exercise wrong-key and
   corrupt-range failure. Public release images remain plaintext.
7. Pilot SSD-backed Edgebox replicas with explicit pins, quotas, failure
   domains, scrub and repair. Count only complete durable verified copies.
   Then evaluate erasure coding over ciphertext stripes. Authenticate a
   versioned manifest binding the original root, size, codec, k-of-n parameters,
   padding, shard roots and placement policy. Verify shards and reconstructed
   ranges against the original commitment with retained proofs. Test loss,
   repair, rebalancing and insufficient shards. Keep B2 canonical until a
   separate durability decision backed by restore evidence.
