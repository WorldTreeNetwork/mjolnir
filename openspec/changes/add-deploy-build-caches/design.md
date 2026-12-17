# add-deploy-build-caches — design

Amended 2026-11-03 for the 2026-09-30 send-back (R1–R8). The shape is
unchanged: private CoW work trees, immutable published generations,
owner/app scope, and publication only after a successful owner deploy.
Last successful publication wins. There is no transaction across caches.

## Two kinds of storage

| | Layers (`@snapshots/deploy-*`) | Caches (`@caches/…`) |
|---|---|---|
| Holds | outputs a later step or the service needs | tool state that can be evicted |
| Key | parent + command + inputs + cache configuration | owner, app, name, and a compatibility id |
| Mutable | never | one writable clone per build |
| Correctness | the output is the layer | empty cache produces the same release |
| In the service VM | yes | no |

A cache is never part of a layer key's contents. Cache configuration
(which presets, `cache = false`, custom names and guest paths) is part
of the step key. Cache bytes are not.

## What the layer must contain

`CARGO_TARGET_DIR=/cache/cargo-target` would hide the binary from
`./target/release/myapp` and from the layer snapshot. Before the layer
snapshot, the builder copies that preset's publish set back into the
guest paths a cache-less build already writes:

- `cargo-target`: `/cache/cargo-target/release/` → `/app/target/release/`
- `mise`: the toolchain install → the layer path later steps and the
  service already use

Download caches (`cargo-registry`, package-manager stores, apt archives)
have an empty publish set. They are not mounted on the service VM.
A layer hit does not consult caches. Evicting a cache does not remove
files from an existing layer.

`add-deploy-artifacts` remains the way to copy a declared binary to a
lean path. This change does not wait for it, because the publish set
keeps today's start commands valid.

## Why clone-and-commit, not a persistent volume

- **Concurrency.** Two builds of one app each get their own clone.
- **Poisoning.** Only a successful owner deploy publishes. A crash, OOM,
  or failed step leaves the published generation untouched.
- **Rollback.** `HEAD` names `current` and `prev`.
- **Cost.** btrfs snapshots are O(1) and share extents.

## Layout and publication

```
@caches/<owner>/<app>/<name>/gen/<id>          ro snapshot
@caches/<owner>/<app>/<name>/incoming/<build>  ro snapshot, not yet published
@caches/<owner>/<app>/<name>/work-<build>      rw clone for one build
@caches/<owner>/<app>/<name>/HEAD              file: current, prev, compatibility, last use
@caches/<owner>/<app>/<name>/hints/<sha>       file: generation id (affinity only)
```

`HEAD` is the publication point. The builder writes `HEAD.next` and
`rename`s it over `HEAD`. That rename is the only atomic step. There is
no window where the name `current` is absent. `incoming/<build>` is
never a fixed `current.new`. A crash leaves the previous `HEAD` in
place and an unreferenced `incoming/` or `work-*` entry.

Checkout, eviction, and commit take one host lock per cache. Readers
pin the generation id they read from `HEAD` and do not follow a later
rename. Garbage collection deletes only generations that `HEAD` and
`hints/` do not name and that no live build record names.

Winner order is publication order, not "steps finished" order. If the
release snapshot succeeded and the cache commit fails, the deploy
succeeds, progress says `cache <name>: commit failed, release kept`,
and `HEAD` stays on the previous generation.

Hints are files pointing at a generation. They are not a second
publication point. At most four hints are kept, least-recently-used,
never a generation that `HEAD` names.

## Ownership and teardown

Before creating `work-<build>`, the builder fsyncs a record at
`/var/lib/mjolnir/cache-builds/<build-id>.json`: build id, owner, app,
cache name, work path, VM id once known, state
`checkout | running | publish | discard | done`.

Order: record, create the clone, boot, run steps, guest sync, stop the
VM, wait until the hypervisor and virtiofsd for that VM are gone, then
publish or discard, then mark the record `done`.

Unknown liveness keeps the work tree. A record in `running` or
`publish` whose VM or virtiofsd still exists is not reaped.
Reconciliation may revive a CI VM; the cache record stays with it.
Reaping is allowed only when the supervisor has no live build for that
id and no process holds the mount. Repeating discard or publish on a
`done` record is a no-op. A failed stop does not publish and does not
reap.

A pre-boot spawn failure discards the clone if one exists and does not
publish. Caller death leaves the record. The next boot reaps it only
under the rule above.

## Trust

Owner and app path segments come from the authenticated deploy, never
from the manifest. A segment that is not a single safe path component
is refused.

Publication requires a server-set provenance of `deploy` on that
authenticated owner. `purpose == "ci"` (the `CILease` marker) gets a
writable clone and never publishes. Missing or any other provenance
does not publish. A manifest flag cannot grant publication.

CI may read download caches only (`cargo-registry`, the package-manager
store, apt archives). It does not receive `cargo-home` credentials,
private source checkouts, or a custom `[[cache.path]]`. Those are
owner-deploy only. A credential file planted in a credential-bearing
cache is not visible to a CI build. The contract does not claim that
arbitrary tool output is free of secrets.

Cache names match `[a-z0-9][a-z0-9-]{0,31}`. Guest paths are absolute
and lexical, with no `..`. Preset binds are `/cache/<name>` or the
preset's documented path. Overlap with `/run/mjolnir`, a duplicate
name, or two mounts on one guest path is refused before boot. Custom
env names match `[A-Z_][A-Z0-9_]*` and are not `PATH`, `HOME`,
`LD_PRELOAD`, or `LD_LIBRARY_PATH`. Preset env names are a fixed table.

## Compatibility

A hint is affinity only. Checkout of a compiled cache uses a generation
whose compatibility id matches, else an empty subvolume. It does not
fall back to an incompatible `current`.

The compatibility id for `cargo-target` and any custom cache with
`compiled = true` (the default) is the base recipe identity plus the
toolchain file contents (`rust-toolchain.toml` when present). A base
alias rebuild changes that id. An in-flight build may publish only
under the id it checked out, so it does not become `current` for the
new base.

Download caches are not compatibility-keyed. A custom cache with
`compiled = false` is the owner's assertion that the tool detects
staleness. The only promise is the empty-cache rule.

## Presets

| Detected | Cache | Env | Publish set | CI may read |
|---|---|---|---|---|
| `Cargo.lock` | `cargo-registry` | registry/git dirs under `CARGO_HOME`, not `credentials.toml` | empty | yes |
| `Cargo.lock` | `cargo-target` | `CARGO_TARGET_DIR` | `release/` → `/app/target/release/` | no |
| bun/npm/pnpm lockfile | `<pm>-store` | that tool's store dir | empty | yes |
| mise | `mise` | `MISE_DATA_DIR` | toolchain → the layer path | no |
| `apt-get` step | `apt` | `/var/cache/apt/archives` | empty | yes |

`cache = ["cargo"]` selects both cargo presets. `cache = false`
selects none. `[[cache.path]]` adds one owner-only cache.

## Quota

Host `deploy_cache_quota_bytes` defaults to 20 GiB per owner. The limit
is the owner qgroup's referenced bytes and covers every generation,
hint, incoming snapshot, and work clone. btrfs quota must be enabled
and consistent. If it is not, this deploy runs with caches off and
progress says `caches: quota unavailable`. It does not write without a
limit.

Admission runs under the cache lock. It evicts least-recently-used
generations that no live build record names (hints, then `prev`, then
`current` of another idle cache). A live work clone is never deleted.
If the quota still cannot fit the new clone, that cache is skipped:
progress says `cache <name>: skipped (quota)`, the step runs without
it, and nothing is published for it. The deploy is not failed for that
reason.

`EDQUOT` or `ENOSPC` during the step fails the build, discards the
clone, and does not publish. Other owners' caches stay. `mj cache rm`
of a cache with a live clone sets a deletion mark. The live build
discards instead of publishing and does not recreate `HEAD`. A cache
whose `HEAD` last-use is older than 30 days, with no live record, is
removed.

## Performance gate

This change ships virtiofs only, through the existing `extra_mounts`
path. The disk-image backend is not built here. It becomes a later
change only if the measurement below says virtiofs is too slow, and
that change has to specify flush, unmount, crash recovery, sizing, and
quota again.

The measurement stays blocked on `mjolnir-mne7`. See the unverified
hypothesis. No number in this file is a result.

## Unverified hypotheses

- **virtiofs-target-cost.** Claim: the median in-guest compile time for
  the workload below is at most 1.25 times the guest-local median.
  Confidence: low. Not measured. Verification, after `mjolnir-mne7` is
  closed: identikey, one source edit that misses the compile step, a
  `cargo-target` seed from one cold success on the same base and
  toolchain, build VM at the host defaults (4 vCPU, 4096 MB), five
  repetitions, medians compared. Checkout and commit wall time are
  reported separately and are not part of the 1.25 ratio. The baseline
  is a sparse ext4 image on a reflinked file attached as virtio-blk,
  used only for the measurement. Synthesis: a miss means a follow-up
  change for that backend. This change does not start the measurement.

## Base image rebuilds

A base rebuild already requires deleting `deploy-*` layers. Compiled
caches additionally miss because their compatibility id changed.
Download caches may survive. No cache flush is required for correctness.
