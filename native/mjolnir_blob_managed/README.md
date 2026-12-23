# Managed blob isolation foundation

This standalone AGPL workspace initializes a private managed cache, validates
a separate metadata directory and builds an isolated B2 client. The binary
initializes offline and handles SIGTERM. Both listener addresses are checked
at startup. The binary opens no sockets for reads or ingest.

## Configuration contract

The unit template uses a dedicated, unprivileged service account. Its
configuration supplies the managed bucket and service key ID through
`blob-managed.env`, and the application key through systemd's
`LoadCredential=`. B2 endpoints are derived from the configured B2 region.
The SDK receives explicit credentials. Provision a dedicated, private,
versioned bucket with a bucket-scoped list/read/write service key. Keep the
separate list/delete key in operator custody for the future reclaim command.

The managed process receives a root-controlled reference file containing
the current guest bucket name, key ID, cache path, overlay IP and Btrfs root.
Refresh this file in the same deployment step as guest configuration or
credential changes. The process relies on this operator-supplied reference
and B2's key scope. An offline comparison of IDs can't establish B2 grants
or detect a stale reference. Both services use the existing object and proof
key layouts in their respective buckets.

The path checks assume systemd and the host operator control ancestor
directories and mounts. Provision both managed roots as separate, private
directories owned by the service account before starting the unit. The unit
uses explicit write paths and leaves directory creation and ownership to the
operator. Keep the credential directory
outside both trees. Existing managed entries must be service-owned regular
files or directories, with no symlinks, hardlinked files, or group/other
write access. Runtime path access relies on exclusive ownership and the
systemd sandbox. Use the default paths or carry the custom paths into both
units' sandbox rules.

## Local verification

From this directory, using cached Cargo dependencies:

```sh
cargo fmt --check
cargo test --locked --offline
cargo clippy --locked --offline --all-targets -- -D warnings
```

The tests use fake credentials, temporary directories and in-memory stores.
They check that unsafe paths and credentials fail before the cache is swept.
The legacy HTTP regression runs through the existing guest router with two
logical clients. It compares complete GET, HEAD and sidecar responses for a
managed-only root against an absent root. It also compares legacy PUT and
re-PUT behavior, checks cold and warm managed cache cases, counts managed
origin calls and verifies managed bytes and index fixtures after the guest PUTs.

## Integration and qualification

The templates are for a later Linux fixture. Create the paths referenced by
the guest drop-in before enabling it and keep them present for guest restarts.
Apply both units' sandbox rules before bringing managed data or credentials
onto that host. On the fixture, verify permissions by trying to open the
managed data and credential paths as UID 0 under the **guest unit's actual
sandbox**, and confirm the guest service can still use its own cache and
accept cross-guest uploads and reads. Repeat the guest regression after
removing the managed service. Verify the unit and drop-in with the fixture's
systemd version. Qualify list, read and write refusals in both directions
with separate test bucket keys before any production rollout.

PublicationCatalog implements the authenticated ingest catalog and public
read lookup. Local integration tests mount them on separate loopback ports.
The binary keeps both disabled pending journal fencing, production policy,
key isolation and storage qualification.
Update the offline unit network sandbox only during that integration. Verify
assigned overlay and loopback addresses, host gateway routing, and listener
role restrictions on the fixture. The live legacy unit and native workspace
manifests require any integration edits separately.

### Signed ingest API

Construct one shared `ingest::Ingest` with an audience, explicit object,
scratch and request-time limits, `ManagedStorage::writer()`, and the parent
publication catalog. Use the private managed state directory for anonymous
scratch files. Budget the configured spool limit on its filesystem. The
flight limits are four uploads overall and two per namespace. Anonymous
files disappear on process exit, including after an interrupted upload.

`ingest::PublicationCatalog` implements `ingest::Catalog` over
`mjolnir_blob_catalog`, with one durable catalog per accepted namespace. Open
and reconcile each one on a blocking thread, in a private directory of its own,
before enabling the listener. An unreconciled catalog answers 503. Use one
clock source for ingest and the catalogs. Catalog calls run on blocking threads
and keep the upload's admission until they end, even if the request is
cancelled. At most four record commits per namespace may wait. Recovery looks up
that durable catalog record, so a restart requires a fresh challenge but
preserves committed receipts. The in-process root locks assume a single
writer service for the managed bucket. Coordinate any additional writers
and reclamation through the catalog before running them.

Mount `ingest::router` only on the managed ingest listener, using
`into_make_service_with_connect_info::<SocketAddr>()`. The router uses the
actual peer address for challenge limits. Its request and response contract:

- `POST /ingest/v1/challenges` returns JSON with a base58 32-byte `nonce`
  and epoch-second `expires`.
- `PUT /ingest/v1/objects/{root}` takes raw bytes, `Content-Length`, and
  `Mjolnir-Upload-Intent: b64:…`. Sign the publication crate's
  `UploadIntent` with the exact namespace, name, audience, nonce, root,
  length and expiry. A new or deduplicated upload returns 201 and JSON
  containing `intent_id`.
- For recovery, request `POST /ingest/v1/challenges?receipt={intent-id}`.
  Sign a new `UploadIntent` with the recovery nonce and the original scope,
  root and length, then send it as `Mjolnir-Receipt-Proof: b64:…` to
  `GET /ingest/v1/receipts/{intent-id}`. The challenge is scoped to that
  receipt and cannot authorize a PUT. The signer must still have live
  upload authority for the exact name. The response is the committed receipt
  as JSON with base58 IDs and root, hex SHA-256, and an epoch-second expiry.
- `POST /ingest/v1/records` takes the exact dCBOR envelope of one signed
  authority, release, head or withdrawal as its raw body. A new record returns
  201 and a repeat of the same bytes 200, both with the record ID as JSON `id`. A refusal
  has a JSON `error` code:

  | Status | `error` |
  |---|---|
  | 400 | `invalid-record` |
  | 403 | `unauthorized`, with no detail |
  | 409 | `sequence-conflict`, with `current_seq` and `current_id` |
  | 409 | `not-first`, `wrong-predecessor`, `replacement-signature`, `validity`, `no-receipt`, `evidence-mismatch`, `unknown-release`, `withdrawn`, `not-live`, `restricted` |
  | 413 | `too-large` |
  | 503 | `capacity`, `unavailable`, `outcome-unknown` |

  A slow body gets 408 with no JSON. Sending the same bytes again is always
  safe, and it settles `outcome-unknown`. A commit goes on after its client
  leaves or times out.

The writer uses single PUTs through 64 MiB and sequential multipart uploads
above that size, with a 64 KiB file buffer. Both request create-only semantics
on the final write. Verify that the target enforces this precondition on
both operations. An unsupported precondition must never trigger a fallback
to an unconditional write. Configure incomplete multipart cleanup.
The configured object cap can reach 1 TiB, subject to spool capacity and
the signed intent expiry. This is not resumable upload. For now the entire
spool, durable write and read-back must finish before the five-minute
challenge expires. Restrict admitted sizes to measured throughput. It reads existing data and indexes before deciding to write and
confirms both from B2 before issuing a receipt. Corrupt existing bytes fail
closed and are left for a separately authorized repair. A lost origin write
response is ambiguous on a versioned bucket, so single PUT retries are disabled.
Qualify this writer against a managed B2 fixture before enabling the listener.

## End-to-end fixture

From `native/`, build both binaries and run the signed release checks.
The test uses throwaway keys, a local journal and a memory object store.

```sh
for crate in mjolnir_blob_publish mjolnir_blob_cli; do
  cargo build --release --locked --manifest-path "$crate/Cargo.toml" || exit 1
done
MJOLNIR_BLOB_PUBLISH="$PWD/mjolnir_blob_publish/target/release/mjolnir-blob-publish" \
MJOLNIR_BLOB_CLI="$PWD/mjolnir_blob_cli/target/release/mjolnir-blob" \
  cargo test --locked --manifest-path mjolnir_blob_managed/Cargo.toml \
    --test publication -- --include-ignored
```

The 17 MiB fixture exercises both proof windows, all three release roles
and the publication CLI. The restart case separately checks withdrawal.
The service is not ready to expose until a journal backend satisfies
the fencing contract even for writes already in flight.
