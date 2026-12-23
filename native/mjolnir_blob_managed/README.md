# Managed blob isolation foundation

This standalone AGPL workspace initializes a private managed cache, validates
a separate metadata directory and builds an isolated B2 client. The binary
initializes offline and handles SIGTERM. Both listener addresses are checked
at startup. With no arguments the binary opens no sockets for reads or ingest.

## Configuration contract

The unit template uses a dedicated, unprivileged service account. Its
configuration supplies the managed bucket and service key ID through
`/etc/mjolnir-blob-managed/service.env`, and the application key through systemd's
`LoadCredential=`. B2 endpoints are derived from the configured B2 region.
The SDK receives explicit credentials. Provision a dedicated, private,
versioned bucket with a bucket-scoped list/read/write service key. Keep the
separate list/delete key in operator custody for the future reclaim command.

Keep the configuration directory root-owned (0700), and the service
credential and environment files root-owned (0600). Install the reference
as `legacy-reference.env` in that directory. The offline unit copies the
credential into a private service-owned runtime directory on tmpfs with
mode 0400 because systemd may present a root-owned ACL file with mode 0440.
Keep the parent of cache and state root-owned with group traverse for
the managed user. Never place either tree under a service-writable parent.
For restore operations, separately supply the two trusted JSON records
in the credential directory visible to the recovery command.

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

## Single-host publication commands

The supplied systemd unit remains offline. The commands below are for an
isolated managed deployment after the preceding checks. Never point these
commands at the guest bucket. The live guest fixture returned HTTP 501 on
conditional PUT. Qualify the managed writer separately before enabling CI.

Set `MANAGED_NAMESPACE` to the trusted base58 fingerprint of the dedicated
offline Edgebox owner. Under the private state directory, prepare private
directories named `sequencer`, `projection` and `spool` with mode 0700.
Run the binary as the managed user with umask 0077. Keep the sequencer on
durable local storage that supports SQLite locks, sync and atomic rename.

- **provision** creates the sequencer for a new namespace once. Never use it
  for recovery. The first record must be an owner-signed authority. Only
  the scoped CI delegate should reach the signing job.
- **serve** opens the existing journal exclusively and reconciles before
  binding both listeners. Use loopback addresses on ports 7224 for public
  reads and 7225 for signed ingest. The runtime rejects overlay binds.
  Supply positive decimal `MANAGED_NAMESPACE_BYTES`, `MANAGED_OBJECT_BYTES`
  and `MANAGED_SPOOL_BYTES`, the HTTPS `MANAGED_PUBLIC_ORIGIN` and the exact
  signed `MANAGED_INGEST_AUDIENCE`. The request limit is 300 seconds.
  Route only public reads through the public gateway. Overwrite forwarded
  addresses there. SIGTERM stops admission and allows 30 seconds to drain.
- **backup** requires a stopped host. Export a consistent SQLite snapshot,
  upload to a random key below `managed/backups/journal/v1/`, then read back
  the exact stored version and verify length and digest. Capture the JSON
  receipt on stdout in trusted storage outside the managed host. A missing
  version or lost acknowledgement fails the command and may leave an orphan.
  The single PUT limit is 5,000,000,000 bytes. The library also provides
  `Archive::create` for an online snapshot. No backup timer is installed.
- **frontier** reads the intact stopped sequencer and emits its position.
  For a planned migration, keep the host stopped after backup and collect
  this independent evidence before decommissioning it. Each new writer
  changes the epoch. An earlier export cannot prove the journal did not
  advance. Never derive this evidence from the backup receipt.
- **stage-restore** requires the former primary to be excluded, the operator
  assertion `MANAGED_FORMER_PRIMARY_EXCLUDED=1`, an empty private
  `recovery-stage` directory under state, and separate systemd credentials
  `backup-receipt` and `current-frontier` containing the trusted JSON records.
  The command checks their agreement before download and verifies the staged
  file and journal chain. It cannot promote the staged database or start a
  listener. The operator must independently establish currentness. If that
  is impossible after loss, stay offline.

Replay the restored journal with a fresh isolated projection and verify
authority, withdrawals, heads, pins and release contents before switching
service paths. Keep the old directories for investigation. Hold reclamation
for at least 24 hours after any restore and require new proof for lost
receipts. Never restore a VM snapshot in place and assume the journal is
current. See [sequencer recovery](../mjolnir_blob_catalog/README.md#the-sequencer).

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
The host and backup suites exercise the durable sequencer separately.
Live B2 backup and restore qualification remains outstanding.
