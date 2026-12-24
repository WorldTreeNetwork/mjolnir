# Edgebox publication readiness

Resume from this file and `bd show mjolnir-weew` in Mjolnir. The owner
approved small writes to the isolated managed bucket. Leave the guest
bucket alone. Keep the current public image live. The offline owner
identity is pending. Never generate production keys on the server or a
connected build runner. No public cutover or private access in this phase.

## Work in order

1. **Storage (.8)**. Exercise listing and versioned writes with the scoped
   managed key. A missing GET returned 403 and conditional PUT returned 501.
   Require exact verified versions for both bytes and index. Prove behavior
   under interrupted writes, conflicting versions, missing keys and retries.
   Preserve the existing guest path. Qualify small fixtures in isolation.
2. **Identity (.9 and .10)**. Supply offline commands for separate owner and
   delegate generation, signed initial authority, rotation, removal and
   emergency recovery. Test with throwaway keys. Keep private inputs out
   of arguments and output. Bind CI to edgebox-image and only upload,
   release and head. Renew weekly for 90 days. Expired aliases return 503.
3. **Dependency review (.11 and .12)**. Recheck the locked graphs, fix
   compatible vulnerabilities and record remaining upstream constraints.
   Keep private routes disabled pending profile and transport adoption.
4. **Operations (.8 to .10)**. Consolidate startup, authority, backup,
   recovery and rollback instructions. Run focused tests and signed
   release integration. Stage only verified builds with no public bind.
   Record evidence and remaining gates in Beads and push completed changes.
5. **Later hardware work (.13 to .17)**. Test real Edgebox connections,
   SSD pressure, power loss, repair across independent nodes and the
   economics of erasure coding. Keep B2 canonical until those drills pass.

## Starting point

Mjolnir 594c9e85, managed binary 5d0aeba9, Edgebox 1cd0393. The managed
unit runs offline. The existing public route uses the compatibility service.
See the [managed runbook](../../native/mjolnir_blob_managed/README.md),
[verified download guide](../guide/verified-blob-downloads.md) and
[prior qualification](../../openspec/changes/add-blob-publications/evidence/2026-12-23-local.md).

## Checkpoint after software qualification

Release `69e0af60` is staged at `/opt/mjolnir-blob-managed/69e0af60`. The
x86_64 Linux binary SHA-256 is
`bc1848adab5a2d719578d15aabc4b33ae9283be29c3a41d113472c904899a707`.
The service ran two isolated smoke cycles before switching the offline
unit. Its network namespace had no listening TCP sockets after restart.
The prior binary `5d0aeba9` is for offline rollback only. It cannot read the
new storage mappings. Never start old code against a provisioned journal.
The compatibility image was unchanged and returned HTTP 200.

The compatibility host still serves the existing image. The managed unit is
deliberately offline, with no production keys for signing, no provisioned
namespace and no public listener. Its scoped B2 storage credential is
separate from signing. Treat the following as release gates.

| Area | Verified | Required before promotion |
|---|---|---|
| Storage | Fresh names, exact-version reads, small live multipart and journal restore | Run a full-size signed image through the managed service, measure end-to-end time against the five-minute upload intent and verify cleanup of abandoned multipart uploads |
| Authority | Throwaway owner and CI rotation, revocation, restart, inventory and head recovery tests | Offline ceremony, independent public pin, isolated job and tested key recovery |
| Dependencies | Locked license checks and compatible h2 and rustix patches | Resolve or formally disposition applicable [advisory findings](../../openspec/changes/add-blob-use-profile/dependency-review.md) on actual release graphs |
| Service | Separated loopback roles, credential isolation, durable journal, rollback rehearsal on local fixtures | Qualify the production proxy, signing runner, fail-closed backup policy and cutover drill |
| Private sharing | Qualification tests only | Adopt the profile and authenticated session binding separately |

### Repeat local verification

From the Mjolnir root as a non-root user with free loopback ports 7224 and
7225 and dependencies cached, run the following. The second command uses
throwaway credentials and no remote service.

```sh
./scripts/check-blob-downloads.sh
python3 scripts/check-blob-ceremony.py
```

### Live storage evidence

The operator-approved small fixture used the real scoped managed key in a
short-lived isolated test process. The production unit stayed offline. The
Rust adapter completed these checks on the x86_64 Linux host.

- 32,775 data bytes and 128 outboard bytes were stored under one fresh
  attempt prefix. Exact-version GETs verified the data and index. Raw,
  proof-data and index ranges matched. A reopened disposable journal
  reused the pair with one mapping.
- A separate 32,775-byte multipart object returned a usable version on
  completion. This exercised one final part. Multiple parts were tested
  locally, not in the bucket.
- A synthetic journal snapshot was archived, read back by exact version
  and restored in a fresh directory with the independently captured
  position. Neither a production backup nor a recovery schedule was created.

The fixture objects remain private. The temporary journals were discarded.
No guest-bucket writes were needed. Live tests are opt-in in
[versions.rs](../../native/mjolnir_blob_managed/tests/versions.rs).
Each repetition creates new objects. Never give the public service a
delete key. No reclaim operation is enabled.

### Steps for the operator

1. Follow [offline owner operations](../../native/mjolnir_blob_publish/OFFLINE.md).
   Publish only the verified owner fingerprint and public records. Retain
   the exact committed authority chain. The example key lifetimes are
   illustrative. The owner remains offline at all times.
2. Use the [managed startup procedure](../../native/mjolnir_blob_managed/README.md#single-host-publication-commands)
   to provision a fresh namespace once. Never provision on restart or
   restore. The staged systemd unit has a private network and Unix sockets
   only. Use a reviewed network-enabled configuration with trusted TLS
   termination and a private path to ingest for the isolated pilot.
3. Post the signed authority locally. Run a protected publishing job
   with no build code. Verify permanent URLs and signed retrieval before
   switching the alias. Keep the independent compatibility endpoint on
   port 8094 until rollback and soak are complete. The current workflow
   probe in Edgebox tests artifact handoff only.
4. Schedule weekly renewals when the signing job is trusted. Alert below
   30 days. Mutable aliases expire to 503 after 90 days at most. Preserve
   every resolve response for recovery. Test a rollback using an older
   retained image signed under a newer head.
5. Establish independent storage for verified backup receipts. Stop the
   writer for CLI backup and frontier collection. A receipt alone cannot
   prove the latest position after disk loss. Fence the old machine first,
   stage restoration only with independent evidence, reconcile and hold
   reclamation for at least 24 hours. Stay offline if uncertain.
6. Follow [D21 and D22](../../openspec/changes/add-blob-publications/design.md#d21-cutover)
   for dual publishing, cutover and rollback. Never make a mutable range
   resume cross versions. Keep the guest implementation unchanged.
