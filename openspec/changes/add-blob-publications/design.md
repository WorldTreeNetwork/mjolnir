# Design: blob publications

**Change:** `add-blob-publications`
**Status:** PENDING
**Parent:** ADR 0023, ADR 0003

The spec deltas are the contract. This file holds formats, limits, reasons and
the cutover plan. Sources were read on 2026-12-23 at Mjolnir `71ac545f`,
identikey-protocol `d04d432` and Edgebox `f070b7f`. Recheck them before building.

## Shipped and proposed

| Area | Shipped | Proposed here |
|---|---|---|
| Guest door | Overlay `PUT`, `GET`, `HEAD`, `.obao`. No authentication | Unchanged |
| Read gateway | Loopback listener, off unless configured. The binary installs `DenyAll` | A managed instance with a publication policy |
| Policy interface | `Policy` gets operation, representation, root and headers. `Grant` has length, intervals, principal and expiry | Presentation and cache lifetime on release routes |
| Response headers | `ETag` and `private, no-store, no-transform`. Raw responses have no media type or filename | Set from the signed release |
| Proof index | Built after acceptance. Failure is logged and `PUT` still succeeds | Must be confirmed before a receipt exists |
| B2 | One bucket and one key, held by the door | Second bucket, two more keys |
| Publication records, receipts, pins, resolver | None | All of it |
| Proof source for the CLI | `mjolnir_blob_http` library | Resolver on top. The sink (`.6`) and command (`.7`) are not finished |
| Edgebox delivery | `image-http` on 8094 with a bearer token | Managed gateway |

The verified-download contract is itself a PENDING change. It is not in the
living spec.

The tree also held uncommitted edits to `proof.rs` by another agent. They were not
assessed.

## Isolation (`mjolnir-weew.8`)

### D1. A second process

| | Legacy door | Managed service |
|---|---|---|
| Unit | `mjolnir-blob-door`, runs as root | `mjolnir-blob-managed`, own unprivileged user |
| Bucket | `B2_BUCKET` in `blob-door.env` | A dedicated bucket with version-pinned pairs under `managed/uploads/v1/` |
| Environment | `/etc/mjolnir/blob-door.env` | `/etc/mjolnir-blob-managed/service.env`, `MANAGED_` prefix |
| Cache | `/var/lib/mjolnir/blobs` | `/var/lib/mjolnir-blob-managed/cache`, own budget |
| State | none | `/var/lib/mjolnir-blob-managed/state`, SQLite |
| Write listener | `10.200.0.1:7222` | `127.0.0.1:7225` |
| Read listener | same | `127.0.0.1:7224`, behind `mjolnir-gateway` |

Two routers in one process would share an address space, an environment and a
root user. The contract would then rest on every handler choosing the right
store. The variable prefix stops a copied environment file from starting one
service against the other's bucket.

The legacy unit gets `InaccessiblePaths=` for the managed state, cache and
environment. Without it, a root process could still open them.

`install-blob-door.sh` reuses the host's rclone key, and its comments say that
key cannot create buckets or child keys. An operator with a master key must
create the managed bucket, with versioning, and two bucket-scoped keys:

- **Service key:** list, read and write. No delete.
- **Reclaim key:** list and delete. Loaded only by the reclaim command.

At startup the service refuses a bucket or key ID equal to the legacy one, a
cache or state path that overlaps the legacy cache or `btrfs_root`, and
non-loopback read binds.

### D2. No crosstalk

Neither service asks the other whether a root exists. A root in both stores is
two objects. Guests may still `PUT` bytes that are also a public release. That
creates a legacy object and changes nothing in managed storage.

The first managed host has one namespace. Deduplicate within that namespace. Cross-namespace reuse requires a shared durable mapping and combined retention evidence. An upload
response is the same for a new and a stored object. **Residual:** a dedup hit
skips the B2 write and is faster, so an authenticated publisher could time it.
That matters for restricted objects, which stay disabled until `mjolnir-weew.12`
settles it.

### D3. Bytes that were already exposed

Current Edgebox images are in the legacy store. Cutover uploads them again. The
legacy copies stay readable by guests and cannot be made secret afterwards.

The migration command takes an inventory of legacy roots and records them as
`previously-exposed`. A restricted release naming one of them is refused. A
public release is allowed. This is an operator import, not a live lookup.

### D4. Restricted objects

Personal and guild objects must be encrypted above storage from the first pilot.
The service cannot tell ciphertext from other bytes, so this has two parts:

- The server refuses a restricted release whose artifacts lack an encryption
  descriptor, and refuses all restricted releases while `allow_restricted` is
  off. It is off by default.
- The pilot client must encrypt before it hashes. A test captures the upload and
  checks that the plaintext is absent.

A descriptor is a claim by the publisher, not evidence.

## Upload proof (`mjolnir-weew.8`)

### D5. Intent, full body, receipt

1. `POST /ingest/v1/challenges` returns a random 32-byte nonce valid for 5
   minutes. Nonces live in memory. A restart invalidates them.
2. The client signs an `upload` record with the nonce, audience, namespace, exact publication name, root
   and length.
3. `PUT /ingest/v1/objects/{root}` carries the record in
   `Mjolnir-Upload-Intent` as `b64:` text. The service checks the signature,
   authority, quota and nonce, and spends the nonce, before reading the body.
4. The service reads the **whole** body and computes BLAKE3 and SHA-256. It does
   this on a dedup hit too. A short, long or mismatched body earns nothing.
5. It confirms the object on B2, builds and confirms the proof index, then
   commits a receipt: `{namespace, name, intent_id, root, length, sha256, expires}`.
6. The response is `201` with the receipt ID, whether or not the object existed.

`GET /ingest/v1/receipts/{intent-id}` recovers the result if the connection
drops after step 5. Require a fresh signer proof for the same namespace and name on recovery. A receipt ID is useless
without a signing key for that namespace, so it is not a bearer credential.

A release that still pins the object is also evidence for its own namespace and name, so
republishing does not upload again. No other name or namespace can use it.
On every ingest including dedup, verify persisted content and the derived
index by streaming both back against the submitted digests and canonical
postorder bytes. A length check alone never earns a receipt.

### D5a. Managed physical storage

Keep the guest layout unchanged. Managed HTTP and signed records still use the
BLAKE3 root. Derive the physical data and index locations from one random
128-bit attempt ID, encoded as 32 lower-case hexadecimal digits. Each upload
uses a fresh prefix `managed/uploads/v1/{attempt}/` with children `data` and
`index`. An object of at most 16 KiB omits the index.

After full upload verification, look up
`publication/v1/{ns}/storage-v1/{root}` in the fenced journal. Only local
confirmed absence permits a new attempt. Never infer absence from HTTP.
Write to fresh names without conditional PUT. Require non-null version IDs
and verified exact-version GETs. Persist an immutable JSON record with
`attempt` (16 byte values), `len`, `data` (version string) and `index`
(version string or null) in a single fenced create before granting a receipt.
The journal chain and snapshot cover the mapping. A losing create fails
the request. A later authenticated request verifies the winning versions.

An incomplete attempt may leave orphaned objects. Never select an orphan
or automatically hide one. Every managed range, including a raw download,
addresses the pinned version and checks the returned ID. Failure to read
the mapping or named version stops delivery. The mapping provides storage
location only. Publication eligibility continues to require D10.
Reclamation must account for these immutable mappings before enabling
deletion or re-publication of previously reclaimed bytes.

The overlay is cleartext HTTP. The signed root protects the body and no secret
crosses the link. Today's pointer update sends a reusable bearer token over it.

## Signed records (`mjolnir-weew.9`)

### D6. Which IdentiKey API

Use the published crate `identikey-auth` 0.1.0, which Mjolnir already pins:

- `Signer::sign_classical(payload)`, with `SoftwareSigner::from_ed25519_seed` in CI
- `verify_classical(key, payload, signature)`, which is `verify_strict` for Ed25519
- `ClassicalPublicKey::fingerprint()` for namespace IDs

| Alternative | Why not |
|---|---|
| `Signer::respond` and `verify_response` | They sign a login challenge. They prove possession, and the signature covers no publication field |
| `identikey-log` `Author::sign_envelope` | `verify_envelope` decodes the subject as a log op, so it does not verify other envelopes. Not in our lock file |
| Biscuit (`identikey-capability`) | Capability tokens for agency. A release is a public statement, not a bearer right. Reads adopt it in `.11` |
| Sites `HeadRecord` | JSON that verifiers must re-serialize byte for byte. Its fingerprint also hashes the bare key |

`identikey-auth` keeps its CBOR module private, so records use the `dcbor` crate
(0.25.2, BSD-2-Clause-Patent). Its decoder has errors for non-minimal numbers,
misordered or duplicate keys, non-NFC strings and trailing bytes. Tests must
confirm each one. identikey-protocol patches its own copy of `dcbor` for wasm,
so check the unpatched crate against the shared vectors.

**Two fingerprints exist.** Sites uses BLAKE3 of the raw 32-byte key. Here a
namespace is BLAKE3 of the canonical `{alg, key}` map, as in auth-challenge v1
§5. The same key gives different values.

### D7. Serialization

```
record_bytes = dCBOR map, with "v": 1 and "kind"
payload      = dCBOR(["mjolnir-blob-publication/v1", kind, record_bytes])
signature    = Ed25519(payload)
record_id    = BLAKE3(payload)
envelope     = dCBOR({"pub": {"alg","key"}, "rec": record_bytes, "sig": {"alg","sig"}})
```

This has the shape `identikey-auth` uses for its own payloads, with a different
context string, so a login signature is never a publication signature. Verifiers
check the **received** `record_bytes`. They never re-encode.

`record_id` excludes the signature. The outer and inner `kind` must match.
Hashes, keys and IDs are byte strings. Times are unsigned epoch seconds. An
absent field is omitted, never null. Unknown fields, versions, kinds and
algorithms are errors. v1 accepts Ed25519 only.

Text forms follow the IdentiKey encoding conventions: base58 for IDs, `b64:` for
an envelope in a header. Use the `bs58` crate. The Sites encoder drops leading
zero bytes and gives a different string for such values.

### D8. Record fields

| Kind | Fields besides `v` and `kind` | Signer |
|---|---|---|
| `authority` | `ns`, `seq`, `prev`?, `issued`, `expires`, `delegates[]` of `{key, names[], ops[], nbf, exp}` | Owner key only. Its fingerprint equals `ns` |
| `release` | `ns`, `name`, `version`, `build`, `created`, `commit`?, `visibility`, `retain_until`, `artifacts[]` | Owner, or delegate with `release` |
| `head` | `ns`, `name`, `seq`, `prev`?, `release`, `issued`, `expires` | Owner, or delegate with `head` |
| `withdrawal` | `ns`, `name`, `release`, `issued`, `reason` | Owner, or delegate with `withdraw` |
| `upload` | `ns`, `name`, `aud`, `nonce`, `root`, `length`, `expires` | Owner, or delegate with `upload` |

`artifacts[]` entries hold `role`, `root`, `length`, `sha256`, `media`,
`filename` and an optional `encryption`. Roles and filenames are unique in a
release. `?` marks a field that is absent at sequence 1 or when unknown.

- `name` matches `[a-z0-9][a-z0-9-]{0,63}`. Delegates list exact names.
- `filename` matches `[A-Za-z0-9_-][A-Za-z0-9._-]{0,119}`.
- `media` is a lowercase `type/subtype` with no parameters.
- `upload` is an intent, not a publication. It is never stored on B2 or served.

The v1 codec and independent vectors in
[`mjolnir_blob_publication`](../../../native/mjolnir_blob_publication/README.md#wire-format)
fix field encodings for local qualification. Delegate keys are 32 bytes,
names and operations are unique and sorted by bytes, and each delegate
appears once. Source commit IDs are 20 or 32 raw bytes. The encryption
descriptor is a scheme and optional opaque parameters up to 1024 bytes.
Private publication stays disabled. The resolve response is one canonical
dCBOR array of three byte strings containing the exact signed authority,
head and release envelopes in that order. Reject trailing input, wrong
types and oversized envelopes before attempting verification.

Only `upload` names a service audience, because mirrors must be able to serve the
other records unchanged. Use a different owner key for each test deployment, or its
records would also be valid in production.

The ADR asks for one signed policy binding name, sequence, root, length,
presentation, visibility and validity. Here the release binds the immutable part
and the head adds sequence and validity. The head names the release by ID, so
the pair binds all of it and a rollback does not rewrite the release.

### D9. Authority

The server configuration lists accepted namespaces, their quotas and which
hostnames map to which name. A namespace not listed cannot upload.

Removing a delegate means signing the next authority record. That also
invalidates a head the delegate signed, which is what a stolen key requires. A
routine rotation goes: add the new key, re-sign the head with it, remove the old
key. A head may not expire after the delegate entry that signed it.

Releases signed by a removed delegate stay valid while a head from a current
signer names them, or while a client pins their ID. If the removal was for theft,
withdraw what that key published.

### D10. Commit order

The owner selected a single durable host sequencer, with separate SQLite
catalog projection and B2 snapshot backups. See the [failure analysis](reviews/2026-12-23-journal-options.md).
One host has serving authority. The sequencer stores writer epochs and
immutable journal entries together. Epoch validation and create-only insertion
run in the same durable transaction. A previous writer cannot commit a
delayed request after takeover. A database epoch does not fence stale readers
on a different host. Exclude the former service before any replacement.
The catalog uses SQLite WAL with `synchronous=FULL`.

```
1. Serialize namespace mutations. Validate, stage original signed bytes in
   SQLite and reserve sequence, quota and pins in one transaction.
2. Write the immutable envelope under its digest in the sequencer. Read back.
3. Revalidate authority, expiry, quotas and references. Append a create-only
   commit marker to the namespace journal. Confirm by exact read-back.
4. Apply the marker atomically in SQLite, expose the record and acknowledge.
```

The single writer appends under `publication/v1/{ns}/commits/{20-digit-index}`.
Each canonical marker binds namespace, increasing index, preceding marker
digest, exact envelope digest, record ID, effective authority ID and acceptance
time. The first owner-signed authority anchors the chain. Later authority
updates reference their predecessor. The managed service's authenticated
storage is trusted for commit order. Verify signatures and historical authority
independently. Never serve journal keys on blob routes. Require tested exclusive
writer fencing and create-only semantics before deployment.

The marker is the durable decision. Before it exists, an envelope is inert.
On timeout or uncertain write, block new mutations until reconciliation. If
absence is confirmed and validation now fails, abort the reservation, release
pins and allow sequence reuse. After a marker exists, replay it exactly,
even when a delegate subsequently expires. For a given record ID only an
identical envelope is an idempotent retry. A different signature cannot replace
it. The ingest endpoint is `POST /ingest/v1/records`.

### D11. Startup and rebuild

Serve 503 during reconciliation. Replay only contiguous confirmed markers in
order, comparing the projection checkpoint with the sequencer. Reject gaps, conflicting records,
missing envelopes, invalid historical authority and rollback below a known
checkpoint. Quarantine the affected namespace. Rebuild withdrawals, heads,
releases and pins before access. Recheck current authority for serving heads.
A missing database cannot recover uncommitted receipts. Require re-upload and
suspend reclamation until any lost receipt could have expired.
Backups are asynchronous. Export a consistent snapshot to a new private file,
upload under a fresh backup ID, read back the exact B2 version and check
length and BLAKE3. Preserve namespace, version locator, snapshot identity and
journal position in independent trusted storage. Never use object listing
order or bucket timestamps to pick a winner. A backup receipt proves what
was archived, not that nothing committed later.

On loss or possible rollback of the sequencer, isolate the old host, stop
serving and require independently established evidence of the latest durable
commit. Verify a matching archive into a fresh path and replay the full chain
before promotion. A missing, stale, conflicting or unverifiable frontier
keeps service offline. Never auto-provision an empty journal. After restore
hold reclamation for at least 24 hours and re-establish receipt coverage.

### D12. Pins and retention

A pin is a row `(release_id, root)`. Reference counts are queries over rows, not
stored counters. A release's pins hold while any of these is true:

- an unexpired valid head names it
- it is among the last 3 distinct earlier targets and fewer than 30 days have elapsed since supersession
- `retain_until` has not passed

An expired head does not prevent signed rollback to a still-retained release. Withdrawal ends all three. The first two are bounded by count and the third by
time, so no pin is open-ended.

A release is **live** while it is committed, not withdrawn and pinned. Only live
releases are served, and a new head may name only a live release. Once the pins
end its routes answer `410`, before anything is reclaimed. An older version then
needs a new upload and a new release.

An object can be reclaimed when no pin, live receipt, private grant, active read lease or recovery hold names it and 7 days have
passed since the last one ended. A response lasts at most 24 hours, so none can
outlive that grace. Reclaim marks the root in the database first, and an upload
of that root waits or gets `503`. It hides the B2 version, and the bucket keeps
hidden versions for 30 days. It is a separate command, prints a dry run by
default and is not scheduled by this change. Records are never reclaimed.

### D13. Limits

Proposed defaults, not measurements.

| Item | Limit |
|---|---|
| Record | 64 KiB. 16 artifacts, 16 delegates, 16 names each |
| Authority / head lifetime | 400 days / 90 days |
| `retain_until` | 400 days after `created` |
| Clock skew | 5 minutes |
| Nonce / receipt | 5 minutes / 24 hours |
| Outstanding nonces | 1,024, and 16 per source address |
| Pinned releases per name / names per namespace | 128 / 64 |
| Namespace bytes | Set per namespace. Counts pinned and receipted objects |
| Concurrent uploads | 2 per namespace, 4 total |
| Public response | 24 hours |

## Reads

### D14. Routes

All are `GET` and `HEAD` on the managed read listener.

| Route | Returns | `Cache-Control` |
|---|---|---|
| `/publications/v1/{ns}/{name}/resolve` | dCBOR array of the authority, head and release envelopes from one snapshot | `no-cache` |
| `/publications/v1/{ns}/{name}/releases/{id}` | The release envelope | `public, max-age=86400, immutable` |
| `/publications/v1/{ns}/{name}/releases/{id}/{filename}` | Raw artifact, with ranges | `public, max-age=86400, immutable, no-transform` |
| `/storage/blob/b3/{hash}`, `/storage/proof/v1/b3/{hash}` | The existing gateway routes, when a live public release names the root | unchanged |
| `/edgebox/...` | Compatibility routes, D18 | See D18 |

`resolve` returns one snapshot so a client cannot combine an old head with a new
authority. The proof route keeps its path and headers because `mjolnir_blob_http`
checks them exactly.

A publication download MUST carry `Mjolnir-Release-Id` on every proof
request. Look up the exact live release and requested member in a single
snapshot. Fail on withdrawal even if another release shares the root.
The client rechecks before final publication. Explicit root-only reads
without that header may use any live public release. No fallback from a
failed release-bound request to root-only access. A separate trusted private
route uses the blob-use profile and never falls back to the public policy.
Bind private resources to managed namespace ownership and retain their
data and indexes through grant and lease expiry.

An unknown public name or release is `404`. A public release that is withdrawn or
no longer pinned is `410`.
A restricted one is the ordinary `404`, identical to an absent one.

Withdrawal applies to the next request, including a resume. Responses already
running may finish within 24 hours. Shared caches may keep a release for a day.
Copies already delivered cannot be recalled.

### D15. Metadata

**Public:** record envelopes, including signer public keys, commit, version,
sizes and filenames.

**Never served or put in an error:** receipts, nonces, upload times, source
addresses, quota, dedup state, cache state, legacy exposure flags, B2 names and
any detail of a restricted publication.

Logs hold record IDs, roots, decision codes and byte counts. They leave out
intents, nonces and receipt IDs. Artifacts are always sent as attachments with
`nosniff`, because the publisher chooses the media type.

The Edgebox build record is public. It holds the base image URL, commit,
profiles and build time. Its `.sha256` file also holds an absolute build path,
because `sha256sum` is given one.

### D16. Slots

The gateway allows 32 responses in total and 4 per principal. `image-http` has
no limit. One shared `public` principal would cap the world at 4 downloads, so
the principal is the client address.

`mjolnir-gateway` replaces `X-Forwarded-For` on the **first** request of a
connection and copies later bytes unchanged. A client could forge it on a second
request. So the managed listener closes every connection after one response, and
trusts the header only from a loopback peer. People behind one NAT share 4 slots.
Excess requests get `503` with `Retry-After`.

## Client resolver (`mjolnir-weew.9`)

### D17. Checks

The caller supplies the namespace fingerprint out of band. The client checks, in
order: the owner key matches the namespace; authority signature and expiry; head
signer, `head` right and expiry; the release ID in the head; release signature,
name and visibility. Then it compares sequences with its saved state.

State is one record per `(namespace, name)` plus one per namespace for
authority, each with the highest sequence and its ID. It is synced to disk
before the download starts.

| Received | Result |
|---|---|
| Lower sequence | Refuse: rollback |
| Same sequence, same ID | Continue |
| Same sequence, different ID | Refuse: conflict. Keep both envelopes |
| Higher sequence | Save, then continue. Gaps are allowed |
| Expired | Refuse |

The journal then holds release ID, root and length. Resume uses only those. It
never resolves the name again. It does fetch the release record by ID before each
start or resume, because the proof route works by root and would keep answering if
another publication shares the object. If the release was withdrawn meanwhile, the
download fails, keeps its verified extents and does not switch.

**What a first download cannot detect.** With no saved state, a server can offer
any older head that has not expired. The window is the head lifetime. A caller
can pass a minimum sequence to close it. Browsers and plain curl get no signature
checks at all. They rely on TLS and the published SHA-256.

## Edgebox (`mjolnir-weew.10`)

### D18. Route parity

Current behaviour is from `serve/image-http`.

| Route | Today | After |
|---|---|---|
| `/edgebox/latest.img.xz` | `200`, `application/octet-stream`, attachment named by `image_name` | Same. Adds `ETag` |
| `/edgebox/latest.sha256` | `200`, `text/plain`, named `edgebox.img.xz.sha256` | Same |
| `/edgebox/latest.manifest` | `200`, `text/plain`, named `edgebox.img.xz.manifest` | Same |
| `/edgebox/latest` | JSON with 10 fields | Same fields and meanings. Adds `publication` |
| `/health` | `200`, `ok` | Same |
| `HEAD` on each | Same headers, no body | Same |
| Query string | Ignored | Ignored |
| No release | `404` | `404` |
| `POST` | `405` on the public side | `405` |

The 10 fields are `image_hash`, `sha_hash`, `manifest_hash`, `sha256`, `bytes`,
`image_name`, `git_commit`, `download`, `sha256_url` and `manifest_url`.
`publication` holds namespace, name, sequence, release ID and the three permanent
URLs.

The fixed filenames for the checksum and manifest are compatibility
configuration. The signed release has the real ones.

Intended differences:

- `Cache-Control` on the three files goes from `public, max-age=300` to
  `public, no-cache, no-transform`, so a cache does not serve an old version
  after a rollback.
- `Range` works when `If-Range` matches. Today it is always ignored.
- Withdrawn is `410`, expired is `503`, and there is a concurrency limit.

### D19. Why `latest` does not redirect or accept a bare `Range`

curl 8.7.1 against a local test server on 2026-12-23, resuming a 10-byte partial
file with `curl -L -C -`:

| Server | Result |
|---|---|
| Ignores `Range`, returns `200` (as `image-http` does) | Exit 33, file untouched |
| Redirects to a permanent URL that honours `Range` | Exit 0, **old bytes joined to the new version** |

curl sent `Range` without `If-Range` in both cases. So `latest` answers directly
and ignores `Range` unless a strong `If-Range` matches the current object.
Permanent URLs accept a bare `Range`, because their bytes never change. A plain
`curl -O` of `latest` also keeps working without `-L`.

Three separate requests to `latest` can still straddle a head change. The
checksum then fails visibly. The permanent URLs avoid it.

### D20. CI

The workflow today builds and publishes in one job as root, with a shallow
checkout and no concurrency group. The image name comes from the base release, so
two builds have the same filename. Changes:

1. The build job has no publishing secret. It hands three files to a publish
   job, which runs no build code. If the runner cannot pass a file that large,
   stop and return to review. Do not put the key in the build job.
2. The publish job holds a delegate key limited to `edgebox-image` with
   `upload`, `release` and `head`. It has no `withdraw` right.
3. Upload image, checksum and build record. Commit one release. `build` is the
   workflow run number. `retain_until` is 30 days out, so frequent builds stay
   under the release limit and the byte quota.
4. Download all three from the permanent URLs through the public hostname.
   Verify BLAKE3 with proofs, the SHA-256, and that the build record names the
   same commit and digest.
5. Move the head only if the current release has a lower `build`. An older job
   that finishes late then keeps its release but does not become `latest`. On a
   sequence conflict, resolve again and repeat this check.
6. Renew the same release weekly with a 90-day head capped by authority
   expiry. Alert when fewer than 30 days remain. An expired head returns
   `503` for mutable aliases and requires owner recovery. Never extend it
   based on the last successful build time.

A signed rollback may name a lower `build`. That is an operator command. The next
CI build moves forward again, so pause the workflow if that is not wanted.

### D21. Cutover

| Stage | Action | Leave when |
|---|---|---|
| 0 | Record the live gateway route, unit, pointer and firewall rules. Create bucket, keys, namespace and authority | Isolation tests pass on the host |
| 1 | CI publishes to both. The pointer still drives the public host | Two CI releases match in both |
| 2 | Compare every D18 row through a loopback `Host` test | No unexplained difference |
| 3 | Point the `downloads.vm` route at `127.0.0.1:7224` and reload | Public checks pass |
| 4 | Soak at least 14 days, still publishing to both | Evidence below exists |
| 5 | Stop `image-http`, revoke the token on host and in Forgejo, remove the pointer step | Recovery drill passed first |

The live route for `downloads.vm` is not in either repository. Stage 0 has to
find it. A reload keeps running connections on the old backend, so cutover does
not cut off downloads.

Evidence before stage 5: browser download and resume; curl resume on a permanent
URL; `mj` killed and restarted across a head change; SHA-256 match; a rollback
and a roll forward; one Mjolnir redeploy during a download; and a rebuild of the
publication database from B2 on another path.

### D22. Rollback

| Problem | Action | Data |
|---|---|---|
| Bad image | Sign head N+1 naming an earlier release. During dual publishing also repost the old pointer | None lost |
| Bad gateway, stages 3 and 4 | Point the route back at `127.0.0.1:8094` and reload | None lost. The pointer is current because CI writes both |
| Bad service binary | Install the previous binary. It must refuse a newer database schema | Keep the sequencer intact |
| Lost projection | Rebuild from the intact sequencer | Re-upload lost receipts |
| Lost sequencer | Follow D11 with independent evidence of the latest commit | Stay offline if proof is incomplete |
| Stolen CI key | New authority without the key, withdraw its releases, sign a new head | Permanent record of both |
| After stage 5 | Restore the managed service. Bringing back `image-http` needs the archived unit, a new token and a pointer built from the current release | None lost |

Never roll back by lowering a sequence or restoring an old database.

`deploy.sh` runs the legacy door's installer on every full deploy. The managed
service gets its own deploy flag, keeps state outside the release tree, and
drains for 30 seconds on `SIGTERM`. The current door handles only `ctrl_c`, so
its shutdown code cannot be reused as it is.

## Unverified

- The exact B2 capabilities needed to hide and restore a version, and the
  safe retirement of journal mappings before reclamation. Version-pinned
  backup readback passed on the managed bucket.
- A full-size release and production-scale recovery exercise. The guest
  and managed credentials were verified to have distinct bucket scopes.
- Whether the Forgejo runner can pass a multi-hundred-megabyte artifact.
- Browser resume with `If-Range` against this gateway.
- The live `downloads.vm` route, unit and firewall state.
- Ports 7224 and 7225 are unused in this repository. The host was not checked.
