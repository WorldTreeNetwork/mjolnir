## MODIFIED Requirements

### Requirement: Build steps are content-addressed layers
<!-- base: c82f5cb0e285a86b1ccef75c78024198ca77e412 openspec/specs/deploy-build/spec.md -->

The deploy builder SHALL run each build step in order on one ephemeral
build VM and snapshot the result to `deploy-<key>`, where `key` is
SHA-256 over the parent layer key, the step command, the step's input
hash, and the step's cache configuration. The cache configuration is
the sorted preset names, whether `cache = false`, and each custom
cache's name and guest path. It SHALL NOT include cache bytes or
generation ids. The first step's parent is the base image. When every
layer key already exists, the builder SHALL boot no VM, SHALL NOT
check out a cache, and SHALL reuse the existing release snapshot. When
some exist, it SHALL resume from the deepest cached layer and run only
the remaining steps.

#### Scenario: Full hit boots nothing

- GIVEN every layer key for the app's steps exists under `@snapshots/`
- WHEN the operator deploys
- THEN no build VM boots
- AND no cache is checked out
- AND the service starts from the existing release snapshot

#### Scenario: Resume from the deepest hit

- GIVEN layers 1 and 2 exist and layer 3's key does not
- WHEN the operator deploys
- THEN the build VM boots from layer 2
- AND only steps 3 and later run

#### Scenario: Cache configuration is part of the key

- GIVEN a layer exists for a step whose cache configuration is `cache = false`
- WHEN the manifest selects the cargo presets and the operator deploys
- THEN that step misses
- AND progress names the cause `cache`
- AND the miss does not depend on the bytes in any cache

### Requirement: Deploy progress explains each layer
<!-- base: c82f5cb0e285a86b1ccef75c78024198ca77e412 openspec/specs/deploy-build/spec.md -->

`mj deploy` progress SHALL list every layer as `hit` or `miss`. A miss
SHALL name its first cause: `command`, `inputs`, `parent`, or `cache`.

#### Scenario: Parent miss is reported as such

- GIVEN step 1 misses because its inputs changed
- WHEN step 2's own command and inputs are unchanged
- THEN step 2 is reported as `miss (parent)`

#### Scenario: Only the cache configuration changed

- GIVEN a step's command, inputs, and parent key are unchanged
- WHEN its cache configuration changed
- THEN the step is reported as `miss (cache)`

## ADDED Requirements

### Requirement: Build caches never decide a build's output

A deploy build SHALL produce an equivalent release whether its caches
are empty or warm: the same files, built from the same source, passing
the same smoke check. Byte identity is not required. Caches SHALL live
under `@caches/<owner>/<app>/<name>/` and SHALL NOT be part of any
`deploy-*` layer or of the service VM. Before a layer snapshot, the
builder SHALL copy that step's preset publish set from the cache into
the guest paths a cache-less build writes. `cargo-target` copies
`release/` to `/app/target/release/`. `mise` copies the toolchain into
the layer path later steps and the service use. Download caches have
an empty publish set. A full layer hit SHALL NOT check out or commit a
cache.

#### Scenario: A source edit exercises the cache and the compiler

- GIVEN a successful deploy of a Rust app
- WHEN one file in the compile step's inputs changes and the operator deploys
- THEN that step is a miss and the compiler command runs
- AND progress reports the cache restored from the published generation
- AND the service smoke check observes the edited source

#### Scenario: Empty cache matches a warm release

- GIVEN the source edit in the previous scenario has been deployed with a warm cache
- WHEN the caches are removed and the same source is deployed
- THEN the compile step runs
- AND the release has the same file list
- AND the service passes the same smoke check

#### Scenario: Full hit does no cache work

- GIVEN every layer key exists
- WHEN the operator deploys the same source
- THEN no build VM boots
- AND progress does not say restored or committed

#### Scenario: Evicted cache does not strip a layer hit

- GIVEN a mise install layer exists and contains the toolchain
- WHEN the mise cache is evicted and a later step's layer misses
- THEN the install step is a hit and does not run
- AND the later step sees the toolchain in the layer
- AND the service VM has no cache mount

#### Scenario: Existing start command stays valid

- GIVEN a manifest whose start command is `./target/release/myapp`
- WHEN a build uses `CARGO_TARGET_DIR=/cache/cargo-target` and succeeds
- THEN `/app/target/release/myapp` is in the release snapshot
- AND the service VM boots with no cache mounted

### Requirement: Each build publishes through one atomic HEAD rename

Before the build VM boots, the builder SHALL clone a compatible
generation, else an empty subvolume, into `work-<build>`, and mount
that clone at the preset path. The clone is writable for every build,
including CI. Two builds SHALL NOT share a writable directory. On
success of an owner deploy, the builder SHALL snapshot the clone to
`incoming/<build>` and publish by renaming `HEAD.next` over `HEAD`,
recording the new generation as `current` and the previous one as
`prev`. That rename is the publication point. A failed step, an abort,
a read-only provenance, or a commit error SHALL delete the clone and
the incoming snapshot and SHALL leave `HEAD` unchanged. If the release
snapshot already succeeded, a commit error SHALL NOT fail the deploy.
The generation that finishes this rename last is `current`.

#### Scenario: Failed build does not poison the cache

- GIVEN `HEAD` names a generation for `cargo-target`
- WHEN a build fails at its last step
- THEN `HEAD` is unchanged
- AND that build's `work-*` clone and `incoming/` snapshot are gone

#### Scenario: Crash between snapshot and rename keeps the old HEAD

- GIVEN `incoming/<build>` exists and `HEAD` still names the previous generation
- WHEN the host restarts before the rename
- THEN checkout still reads the previous generation
- AND the incoming snapshot is not `current`

#### Scenario: Commit failure keeps the release

- GIVEN the release snapshot was written
- WHEN renaming `HEAD` fails
- THEN the deploy succeeds
- AND progress says `cache cargo-target: commit failed, release kept`
- AND `HEAD` is unchanged

#### Scenario: Concurrent builds

- GIVEN two deploys of one app start together
- WHEN both succeed and both are allowed to publish
- THEN each mounts its own clone
- AND `HEAD` names whichever rename finished last

### Requirement: Work trees have a durable owner

The builder SHALL fsync a build record naming the work tree before it
creates the clone. It SHALL stop the VM and its virtiofsd before
publish or discard. A record whose VM or virtiofsd is still alive, or
whose liveness is unknown, SHALL NOT be reaped. A spawn failure before
boot SHALL discard the clone if one exists and SHALL NOT publish.
Repeating discard or publish on a finished record SHALL be a no-op.

#### Scenario: Caller dies during the build

- GIVEN a record in `running` and a work clone
- WHEN the caller is gone and the VM and virtiofsd are gone
- THEN recovery discards the clone
- AND `HEAD` is unchanged

#### Scenario: Live VM is not an orphan

- GIVEN a record in `running` whose VM still exists
- WHEN the host restarts and reconciliation revives that VM
- THEN the work clone is kept
- AND it is not published by the reboot sweep

### Requirement: Publication follows server provenance

Cache paths SHALL be derived from the authenticated owner and app, never
from the manifest. The builder SHALL publish only when that deploy's
server-set provenance is `deploy`. A CI build (`purpose` `ci`), a
missing provenance, or any other value SHALL use a writable clone and
SHALL NOT publish. CI SHALL receive download caches only. It SHALL NOT
receive credential files, private source caches, or a custom
`[[cache.path]]`. `mj cache ls` and `mj cache rm` SHALL authorize the
same owner and app. A cache name, guest path, or env name that breaks
the design's rules SHALL be refused before a VM boots.

#### Scenario: Another owner cannot reach a cache

- GIVEN owner A has a `cargo-target` cache for app `api`
- WHEN owner B deploys an app also named `api`
- THEN B's build receives B's cache or an empty one, never A's
- AND B's `mj cache ls` does not list A's cache

#### Scenario: CI writes and does not publish

- GIVEN a warm `cargo-registry` cache
- WHEN a Forgejo build with `purpose` `ci` succeeds
- THEN it mounted a writable clone
- AND `HEAD` is unchanged

#### Scenario: CI cannot read a credential sentinel

- GIVEN an owner deploy has committed a sentinel file inside the credential-bearing cargo home cache
- WHEN a CI build of that app runs
- THEN the CI guest does not see that file

#### Scenario: Forged provenance does not publish

- GIVEN a request whose manifest says it is an owner deploy
- WHEN the server provenance is missing
- THEN a successful build leaves `HEAD` unchanged

### Requirement: Compiled caches are pinned to a base generation

A compiled cache SHALL check out a generation only when its
compatibility id matches the deploy's base recipe identity and
toolchain file contents. Otherwise it SHALL check out empty. A hint
SHALL NOT override that rule. An in-flight build SHALL publish only
under the compatibility id it checked out. Download caches SHALL
survive a base rebuild. A custom cache defaults to `compiled = true`.

#### Scenario: Rebuilt base rejects the old target cache

- GIVEN a published `cargo-target` for the current base and toolchain
- AND the source, lockfile, and toolchain file are unchanged
- WHEN the base alias is rebuilt with a different system library and the operator deploys
- THEN checkout is empty
- AND the old generation does not become `current` for the new base

### Requirement: Caches are chosen by detection, configured only to override

The builder SHALL attach the detector presets in the design table and
export each preset's environment variable. A manifest SHALL select
presets (`cache = [...]`), disable all (`cache = false`), or add a
path (`[[cache.path]]`). A path overlapping `/run/mjolnir`, a duplicate
mount, or an illegal env name SHALL be refused before boot.

#### Scenario: Rust app with no cache config

- GIVEN an app with `Cargo.lock` and no `cache` key
- WHEN it deploys as an owner deploy
- THEN `/cache/cargo-target` is mounted and `CARGO_TARGET_DIR` points at it
- AND the release snapshot contains `/app/target/release/`

#### Scenario: Caches off

- GIVEN `cache = false`
- WHEN the app deploys
- THEN no cache is mounted
- AND progress says caches are off

### Requirement: Operators can inspect and evict caches

`mj cache ls <app>` SHALL list each cache with its qgroup referenced
size and last use. `mj cache rm <app> [name]` SHALL delete idle
generations. A removal of a cache with a live clone SHALL mark it and
SHALL cause that build to discard instead of publishing. The host SHALL
enforce `deploy_cache_quota_bytes` (default 20 GiB) per owner on the
owner qgroup's referenced bytes. Admission SHALL NOT delete a live work
clone. A cache that cannot be admitted SHALL be skipped for that
deploy. `EDQUOT` or `ENOSPC` SHALL fail the step and SHALL NOT publish.
Caches whose `HEAD` last use is older than 30 days, with no live
record, SHALL be removed. If qgroups are unavailable, the deploy SHALL
run with caches off.

#### Scenario: Quota pressure keeps both live clones

- GIVEN two builds of one owner hold work clones
- WHEN admission cannot free enough referenced bytes without deleting those clones
- THEN both clones remain
- AND the cache that cannot be admitted is skipped

#### Scenario: Remove during commit does not republish

- GIVEN a build is in `publish` for `cargo-target`
- WHEN the operator runs `mj cache rm` on that cache
- THEN the build discards
- AND the next build does not see a recreated `HEAD` from that build

#### Scenario: Forced cold build

- GIVEN a warm idle `cargo-target` cache
- WHEN the operator runs `mj cache rm identikey cargo-target` and deploys
- THEN the build restores an empty cache and, on success, publishes a new one
