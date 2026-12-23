# mjolnir-blob-catalog

Durable publication state for **one** managed blob namespace: authority, releases,
heads, withdrawals, pins and upload receipts. It implements D9 to D12 and the
snapshots of D14 in `openspec/changes/add-blob-publications`, on the signed types of
[`mjolnir_blob_publication`](../mjolnir_blob_publication/README.md).

It is a library. It opens no socket, reads no system clock and loads no key. The
production store is [the sequencer](#the-sequencer), one durable SQLite file on one
host. `local::LocalStore` is for tests. AGPL-3.0-or-later, in its own workspace.

```sh
cargo test --locked --manifest-path native/mjolnir_blob_catalog/Cargo.toml
```

## Use

```rust
use std::sync::Arc;
use mjolnir_blob_catalog::{local::LocalStore, Catalog, Config, Limits};
use mjolnir_blob_publication::*;
# fn main() -> Result<(), Box<dyn std::error::Error>> {
# let dir = tempfile::tempdir()?;
# let state = dir.path().join("state");
# std::fs::create_dir(&state)?;
# let owner = SoftwareSigner::from_ed25519_seed([1; 32]);
# let owner_key = PublicKey::from_identikey(&owner.classical_public_key()).unwrap();
# let now = 1_800_000_000;
let catalog = Catalog::open(Config {
    state_dir: state, // exists already, private, one per namespace
    namespace: owner_key.namespace(),
    policy: Policy::default(),
    history_policy: Policy::default(),
    limits: Limits::with_bytes(50 << 30),
    store: Arc::new(LocalStore::open(dir.path().join("bucket"))?),
    clock: Arc::new(move || now),
    on_step: None,
})?;
catalog.reconcile()?; // serves nothing before this succeeds

let authority = Authority::first(&owner_key, now, now + 86_400, vec![]);
catalog.commit(Signed::sign(&authority, &owner)?.envelope())?;
# Ok(())
# }
```

| Call | Use |
|---|---|
| `open` | Take the local writer lock, open SQLite, migrate |
| `reconcile` | Claim the journal, import missing commits, settle an interrupted one |
| `commit(envelope)` | Authority, release, head or withdrawal. `Ok` means durable and visible |
| `authority` | `CurrentAuthority` for the ingest `authorize_upload` check |
| `admit(intent)` | Hold quota and the root until the returned guard drops |
| `record_receipt(intent, evidence, admission)` | Store evidence of a finished upload |
| `receipt(intent_id)` | A live receipt. The caller checks a fresh signed proof first |
| `resolve(name)` | Authority, head and release from one moment. `to_body()` is the D14 body |
| `pinned(name, release_id)` | One live release. `by_root` and `by_filename` find the member |
| `live_root(root)` | Length, if any live release here names it. For root-only reads |
| `root_reference(root)` | What holds an object, and until when. For reclamation |
| `unready` | Why the catalog refuses, or `None` |

Every call blocks, so use a blocking thread. Mutations wait for each other. Reads do
not wait for the store.

### Errors

| Result | Meaning | Suggested status |
|---|---|---|
| `Refused(SequenceConflict)` | Carries the current sequence and ID | `409` |
| `Refused(..)` | Not acceptable. Nothing changed | `4xx` |
| `StoreUnavailable` | Nothing was published | `503` |
| `OutcomeUnknown` | May be published. An identical retry finds out | `503` |
| `Unready(..)` | Starting, uncertain, stale, fenced or quarantined | `503` |
| `ReadError::NotFound` | | `404` |
| `ReadError::Withdrawn`, `Ended` | | `410` |
| `ReadError::NotCurrent` | The head expired or lost its signer | `503` |

Messages contain no IDs, nonces, paths or input. Reads during an uncertain commit
still return the last confirmed state.

## Commit

1. Check the record and reserve it in SQLite, with its pins and quota.
2. Create the envelope at `publication/v1/{ns}/envelopes/{blake3}` and read it back.
3. Check everything again at the current time. Store the exact marker in SQLite.
4. Create `publication/v1/{ns}/commits/{20-digit-index}` and read it back. **This is
   the decision.** Without a marker an envelope means nothing.
5. Apply the marker in one SQLite transaction, then return.

If step 4 has no clear answer, mutations stop until reconciliation. That claims a new
writer epoch, so an earlier write can no longer land, and then looks again:

- Marker present: apply it, even if its signer has expired since.
- Marker absent and the record still valid: send the same bytes again.
- Marker absent and the record no longer valid: drop the reservation. The sequence is
  free.

A crash before step 3 always drops the reservation. The client retries.

```text
marker = dCBOR({"v": 1, "kind": "commit", "ns", "index", "prev"?,
                "envelope", "record", "authority", "accepted"})
```

`prev` is the BLAKE3 of the marker before it, and is absent at index 1. `authority` is
the one in force at acceptance. A new authority names the one it replaces, and the
first names itself.

### Replay

Each imported commit must link to the one before it, match its envelope digest and
record ID, and pass the same signature, right, time, retention and sequence checks **at
its own acceptance time**. Receipts and quotas are not checked, because they are local.
Anything else quarantines the namespace: gaps, foreign keys, changed content, invalid
history, or a journal that is behind the local checkpoint. The catalog never picks a
side. `reconcile` works again after a repair.

## The sequencer

`Sequencer` is the journal's authority: `journal.sqlite` holds the writer epoch and
every envelope and marker. One transaction checks the epoch and inserts the key, and it
is on disk before the call returns. The file is bound to one namespace. **Nothing can
rebuild it.** Keep it apart from the catalog's `state_dir`, on a local disk.

```rust
use std::{path::Path, sync::Arc};
use mjolnir_blob_catalog::{Sequencer, SequencerError, SnapshotManifest};
use mjolnir_blob_publication::NamespaceId;

/// Once, by an operator. Never from a service start.
fn set_up(dir: &Path, ns: NamespaceId) -> Result<(), SequencerError> {
    Sequencer::provision(dir, ns).map(drop)
}

/// At every start. Give the result to `Config::store`, then reconcile.
fn start(dir: &Path, ns: NamespaceId) -> Result<Arc<Sequencer>, SequencerError> {
    Sequencer::open(dir, ns).map(Arc::new)
}

/// While serving. `file` must not exist. Creates wait during the copy.
fn back_up(journal: &Sequencer, file: &Path) -> Result<SnapshotManifest, SequencerError> {
    journal.export_snapshot(file)
}
```

| Call | Use |
|---|---|
| `provision(dir, ns)` | Create an empty journal. Refuses a directory that ever held one |
| `open(dir, ns)` | Open an existing one and check every entry. Never creates |
| `frontier()` | Namespace, journal ID, epoch, entry count and history digest |
| `export_snapshot(file)` | A consistent, checked, flushed copy, and its manifest |
| `restore(dir, ns, file, digest, current)` | Install a snapshot, or refuse. No override |

### Ownership

A sequencer holds `sequencer.lock` until it is dropped, and a catalog keeps its store
alive. So another process cannot open the journal while an old catalog could still
serve. A second catalog on the same handle is `Fenced` and the first goes on. To replace
a catalog, drop it and every copy of the `Arc`, then `open` again. Never delete the lock
file. The lock covers one directory on one host. It cannot see a copy elsewhere.

If a commit to the file fails, its result is unknown. The handle then answers
`Unavailable` to everything. Restart the service: `open` finds out what is on disk.
Calls have no deadline of their own, so a hung disk hangs them.

### Backup and recovery

Export, send the file, and store the manifest's `digest` where someone who can replace
the file cannot change it. Then delete the local copy. Snapshots contain every signed
record, but no keys or receipts.

A snapshot is only as new as its export. A later commit may be a withdrawal, so
`restore` also needs `CurrentFrontier::attested(..)`: where the lost journal **ended**,
from a source other than the snapshot. The manifest's own frontier is not that. Every
create and every writer claim, so also every service start, moves the frontier.

| Situation | Recovery |
|---|---|
| Crash or restart, disk intact | `open`, `reconcile` |
| Catalog database lost | `open`, `reconcile` with a new `state_dir` |
| Planned move | Stop the catalog, export and read `frontier()` from the still open sequencer, stop it for good, `restore` |
| Journal lost, last frontier known independently, matching snapshot | Exclude the old host, `restore` |
| Journal lost, anything less | Stay out of service. Accepting lost commits is an owner's decision, and there is no call for it |

After any restore, hold reclamation for 24 hours.

## Pins

A release is live until the latest of these, or until it is withdrawn:

- `retain_until`
- the expiry of the current head, if that names it
- 30 days after it was superseded, if it is among the last 3 distinct earlier targets

Pins are rows. Liveness is computed from them, and nothing keeps a counter. The first
end of a release is stored, so it **never becomes live again**. A withdrawn release
keeps its place among the last 3, so a withdrawal does not revive an older one.

## Receipts

`record_receipt` requires an open admission and checks that issuer, namespace, name,
root and length match the signed intent, that the proof witness covers the same object,
that the signer still has the `upload` right, that the intent has not expired, and that
the receipt lasts at most 24 hours. A release needs, for each artifact, a live receipt
or a live release under the **same name** with the same root, length and SHA-256.

`ProofReady::confirmed` is a promise by the caller. The catalog cannot read objects.

## Choices to review

The design leaves these open or can be read two ways:

| Item | Here |
|---|---|
| Head whose signer was removed | Not served as current, but its target stays pinned until the head expires. The owner can then sign a new head without another upload |
| Expired head superseded later | Its target does not get a new 30 days |
| Intent expiry | Checked again when the receipt is recorded, as the ingest port asks. An upload that takes longer than its intent, 5 minutes by default, earns nothing |
| Release already past `retain_until` | Refused |
| Restricted releases | Always refused. There is no switch |
| Policy changes | `history_policy` must cover every policy ever used, or replay rejects old commits |
| Fenced catalog | Refuses reads too, because it may have missed a withdrawal |
| Clock | Never goes backward in a catalog. Starting more than the allowed skew behind recorded time is an error |

## Not here yet

- Moving snapshots to B2, their schedule and retention, and any record of the frontier
  outside the host. The caller does this. See [the sequencer](#the-sequencer).
- Failover to another host. It needs a separate strongly consistent authority. Plain B2
  calls give neither create-only keys nor a fence for writes already in flight.
- Ingest and HTTP adapters, nonces, and the audience check.
- Several namespaces. Open one catalog each. Combine `live_root` and `root_reference`
  over all of them. Byte quotas count an object once per namespace.
- Reclamation: marks that stop uploads, the 7-day grace, grants, leases and private
  resources. Do not delete anything from `root_reference` alone. Respect
  `recovery_hold`, which covers receipts lost with a database.
- An old database restored with no newer commits in the journal looks current, so
  receipts lost that way are not detected. Hold reclamation for 24 hours after any
  restore.
- A lost catalog database trusts the journal for complete history. A journal cut short
  to a valid shorter one cannot be detected without a local checkpoint. The same goes
  for a host disk put back from an old image, so treat that as a restore too.
- Journal checks list every commit key at each reconciliation. Not measured beyond
  small journals. Opening a sequencer also reads the whole file.
- A signer cannot cancel a record whose outcome is unknown. Recovery may still commit
  it while it is valid.
- Crash tests kill the process. They do not cut power or test the disk's flush.
