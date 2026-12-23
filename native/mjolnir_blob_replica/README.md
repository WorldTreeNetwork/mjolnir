# mjolnir-blob-replica

AGPL-3.0-or-later host library. It keeps pinned copies of opaque blobs in
several SSD directories, checks them and repairs them. Own workspace, no
listener or decryption keys. Outbound HTTP is opt-in. This is the local part of `mjolnir-weew.16` under
[ADR 0023](../../docs/decisions/0023-verified-blob-downloads.md).

**This is not a durability promise.** Every node here is a directory opened by
one process. B2 stays the canonical copy, and nothing in this crate reads,
writes or deletes it. The [Pi pilot](#not-shown-here) is still open.

## Parts

| Type | Role |
|---|---|
| `PolicyStore` | Pins, members, failure domains, tombstones. One SQLite file. Every change raises the epoch |
| `Authority` | The trait nodes and fleets read policy through. A remote policy service would implement it |
| `Node` | One directory: objects, proof indexes, quota, receipts, lease |
| `Source` | An approved supplier outside the fleet, such as Blob Door |
| `Fleet` | Places, counts and repairs copies across attached nodes |

```rust
policy.approve(node_id, Kind::Node, "house-a")?;
policy.approve(door_id, Kind::Source, "canonical")?;
policy.pin(Pin { root, len }, 2)?;            // intent only
let out = fleet.reconcile(&root)?;            // fill or repair
if !out.coverage.satisfied() { /* out.failures says why */ }
fleet.node(node_id).unwrap().scrub(100, 10 << 30)?;
```

For all pins, page through `Authority::live_after` and reconcile each root.
Nothing runs on a timer.

A node stores `blob/b3/{base58}` (the recrypt layout) and its index at
`proof/b3/{base58}`. Bytes are fetched as `bao-g16-v1` ranges and verified by
`mjolnir-blob-transfer` before they are written. `mjolnir-blob-sink` handles new
copies. The crate never decrypts and does not check that input is ciphertext.
The uploader is responsible for that.

## Rules

- **Domains.** The operator assigns one when approving a node, and it cannot
  change. Copies in one domain count once. The label is trusted, so
  `Coverage::devices` also shows how many filesystems are really behind it.
- **Receipts.** Written only after the whole object was read back, matched the
  root, got a new index and was synced. A receipt is a local database row. It
  is not signed, and it describes the last check, not this moment.
- **Admission.** Policy limits object size, live pins and total pinned bytes. A
  node limits charged bytes and keeps `min_free_bytes` free. Both are checked
  before any byte is fetched. A copy is never evicted to make room.
- **Epoch.** A node counts only when it obeys the current epoch. Operations
  check the epoch again before each window and before each receipt.
- **Revocation.** Permanent for a member id. A revoked node still applies
  deletions, then stops serving and counting. Its other bytes stay on its disk.
- **Deletion.** A permanent tombstone. The same root cannot be pinned again.
  Nodes unlink at their next renewal and record it in `erased`. A node refuses
  a root it erased even if a later authority asks for it.
- **Scrub.** Reads copies in order of oldest check. A failure withdraws the
  receipt. A read that hits damage does the same.
- **Repair.** Overwrites only windows that fail their proof. It needs no second
  copy's worth of space, and an interruption keeps what was fixed. Copies
  damaged in different windows can repair each other.

### Offline

| Without the authority | |
|---|---|
| Stored bytes | Kept |
| Scrub | Works |
| Serving | Stops within 5 seconds of the last renewal, and at once after a restart |
| Fill, repair, status, deletion | Stop until it is back |

An offline node cannot learn of a revocation or deletion. Until its lease ends
it may still serve. Until it reconnects it still holds deleted bytes.

`Node::proof_body` checks the node's right to serve, not the reader's. A gateway
must authorize the reader first.

## Resources

- One operation and one window at a time. Memory is a few buffers of
  `window_bytes` (default 1 MiB, at most 16 MiB) plus fixed SQLite caches.
- A copy is charged `len + 64 bytes per 16 KiB + 32 bytes per 16 KiB + 4 KiB`,
  about 0.6% over the object. Filesystem metadata and `node.db` are extra. Keep
  `min_free_bytes` well above zero.
- A new copy is written once and read twice more, to publish and to seal. A
  repair reads the object up to three times.
- `wire_bytes` limits one `reconcile`, including failed bodies. It covers all
  copies made in that call. A later call resumes.
- At most 64 members and 16 copies. Tombstones and `erased` rows are never
  pruned.
- Calls block. A `Source` must put a deadline on every call and read.

Measured 2026-12-23 with synthetic data, release builds, two simulated nodes on
one disk. Laptop numbers. They do not predict a Pi.

| Host | Object | Window | Two copies | Scrub one | Peak memory |
|---|---:|---:|---:|---:|---:|
| macOS, APFS | 128 MiB | 1 MiB | 3.8 s | 0.1 s | 7 MB RSS |
| macOS, APFS | 1 GiB | 1 MiB | 30.1 s | 0.7 s | 10 to 11 MB RSS |
| macOS, APFS | 1 GiB | 16 MiB | 13.2 s | 1.1 s | 715 to 805 MB RSS |
| Linux arm64 container | 512 MiB | 1 MiB | 10.1 s | 0.4 s | ran in a 64 MiB limit |
| Linux arm64 container | 512 MiB | 16 MiB | 8.4 s | 0.5 s | ran in a 64 MiB limit |

The 805 MB comes from macOS keeping freed large blocks. With
`MallocLargeCache=0` the same run peaks at 40 MB. The 64 MiB limit was a cgroup
limit with no swap, which also counts page cache, and nothing was killed.
Scrub times probably include cached reads.

```sh
cargo run --release --example measure -- NEW_DIR 1073741824 1048576
```

## Tests

```sh
cargo test --locked --manifest-path native/mjolnir_blob_replica/Cargo.toml
```

Default tests use temporary directories and in-process sources. They cover node
loss, domain counting, process kills at nine steps, eight kinds of local
damage, bad and revoked sources, revoked and offline nodes, quota, deletion and
resume.

One ignored test fills a real filesystem during a copy. Give it a small empty
one, about 20 to 40 MB:

```sh
MJ_REPLICA_SMALL_FS=/mnt/small cargo test --test replicas -- --ignored
```

It needs sparse files, so HFS+ does not work.

## Not shown here

The parent bead needs evidence that this crate cannot give:

- Real Edgebox Pis in separate places. No Pi, network, or remote policy service
  was used. `Evidence` has only the value `SimulatedDirectories`.
- Pi memory, SSD wear and speed, and network cost.
- Power loss. A killed process keeps its page cache. The write order is meant to
  survive a power cut, but this crate has not tested one.
- Bad sectors, lying disk caches and a real reboot.

Known gaps:

- An SSD may keep unlinked ciphertext. Deletion is not secure erasure.
- Scrub may read from memory instead of the disk. Linux gets a hint to drop
  cached pages. macOS gets none.
- A process with the same OS account can forge a receipt. Scrub still finds
  altered bytes.
- A policy file restored from an old backup is refused only while its epoch is
  behind the node's. After that, a lost revocation goes unnoticed. Lost
  deletions stay erased on nodes that applied them.
- Extra copies are not removed when a lost node returns or `copies` is lowered.
- Cross-host transport and Iroh replica repair remain unqualified.

## Optional HTTP source

Enable `--features http` to use `GatewaySource { member, gateway }`. Map an
approved source member to one fixed `mjolnir_blob_http::HttpSource` in trusted
configuration. Use `HttpSource::new` with HTTPS and a finite timeout. Reserve
`loopback_fixture` for local tests. No credentials are sent. Only use this
adapter for objects approved for anonymous retrieval. The origin learns the
root and requested intervals. The placement policy remains responsible for
eligibility and deletion. A publication withdrawal is not a replica tombstone.

The fleet reserves the proof bound before opening the request, counts
consumed proof bytes even on decode failure, and verifies the proof against
the pin before committing the window. The optional socket test seeds two
windows from a loopback HTTP fixture, damages the tail and checks that the
gateway supplies only that window for repair.

```sh
cargo test --locked --features http --test http
```
