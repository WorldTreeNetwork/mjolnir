# add-deploy-build-caches

> **ACTIVE BUILD**

**Preparation (2026-11-03 / activate):** outcome revised. Upstream `add-deploy-step-inputs` and `add-deploy-build-sizing` are archived `2026-10-15`. Living `openspec/specs/deploy-build/spec.md` has the sizing requirement and the content-addressed step-input requirement. `Mjolnir.Deploy.Builder` returns a full layer hit without booting (`builder.ex` `build/3`). `Mjolnir.Deploy.Orchestrator` already passes one `extra_mounts` share tagged `src`. There is no `Deploy.BuildCache` and no `@caches/` tree. `CILease` treats `purpose == "ci"` as the CI marker and treats any other metadata as not CI. Authority is the named activation in this session, this node only. The benchmark stays behind open `mjolnir-mne7`.

**Preparation (2026-11-03 / change):** outcome revised. The 2026-09-30 send-back (R1–R7) is answered in `design.md` and `specs/deploy-build/spec.md`. Publication is one `HEAD` rename. Compiled outputs are copied back into the layer before snapshot. CI gets a writable clone and does not publish. Compiled caches do not fall back across a base rebuild. R8 is specified and unmeasured. Fresh advise is owed. Banner stays ACTIVE BUILD.

Third of four build-caching changes. Depends on `add-deploy-step-inputs`
(layer keys that stop invalidating everything) and benefits from
`add-deploy-build-sizing`.

## Why

Layers are immutable and content-addressed, so they cannot hold what
makes compilers fast: a tool's own mutable cache (`target/`,
`~/.cargo/registry`, the bun/npm store, mise installs). Any key that
includes the source misses on every change, so a Rust app recompiles all
of its crates on every deploy (identikey: 446 crates, ~45 min when the
build succeeds). A plain persistent volume would be fast but unsafe:
two builds writing one `target/` corrupt it, a failed build leaves
partial state behind, and nothing rolls back.

## What

- **Named caches**, beside layers and never inside them. The published
  generation is the id in `HEAD`, not a directory named `current`.
- **Checkout → mount → commit.** Each build, including CI, gets an O(1)
  writable clone (`work-<build>`). Owner provenance `deploy` publishes
  by renaming `HEAD.next` over `HEAD`. Any other provenance discards
  the clone.
- **Layer publish set.** `cargo-target` and `mise` copy their outputs
  back into the layer before the snapshot, so today's start command
  still finds `./target/release/myapp` and a layer hit needs no cache.
- **Correctness rule:** a build SHALL produce the same result with every
  cache empty. Caches only speed builds up.
- **Presets from the detector:** Rust → `cargo-registry` + `cargo-target`;
  bun/npm/pnpm → package store; mise → installs; apt → archives.
  Credential files are not a CI-readable cache.
- **Manifest:** `cache = ["cargo", "bun"]`, `cache = false`, or
  `[[cache.path]]`. Cache configuration is part of the layer key.
  Cache bytes are not.
- **Compatibility.** A compiled cache checks out a matching base and
  toolchain generation, else empty. A hint is affinity only.
- **Trust:** paths come from the authenticated owner and app. Only
  server provenance `deploy` publishes. CI reads download caches only.
- **Operations:** `mj cache ls|rm <app> [name]` (size, last used);
  per-owner quota with least-recently-used eviction; caches unused for
  30 days are removed.

## Impact

- Capabilities: ADDED and MODIFIED requirements in `deploy-build`
- Modules: new `Deploy.BuildCache`; `Deploy.Builder` (checkout before
  boot, commit or discard at teardown); `Deploy.Orchestrator` (mounts,
  preludes, presets); `Deploy.Manifest` (`cache`); `BTRFS` (subvolume
  snapshot/rename helpers); API + `mj cache`
- ADRs: `design.md` here (storage, concurrency, trust). Amend
  `base-images` only if an image rebuild must flush caches (it need not;
  see design).

## User journey & surfaces

The operator runs `mj deploy` as today.

- Working: progress prints `cache cargo-target: restored (HEAD, 2.1
  GB)` before the first missed step and `committed` after success; a
  Rust source edit rebuilds only the workspace crates.
- Empty: the first deploy of an app prints `cache cargo-target: empty`
  and builds cold; it commits on success.
- Failed: a failed build prints `cache cargo-target: discarded (build
  failed)`; `HEAD` is untouched.
- Off: `cache = false` in `mjolnir.toml`; progress prints `caches: off`.
- `mj cache ls identikey` lists each cache's size and last use;
  `mj cache rm identikey cargo-target` forces the next build cold.

## Out of scope

- Artifact extraction and lean release images: `add-deploy-artifacts`.
- Sharing compiled objects across apps (an owner-wide sccache store):
  later; not tracked yet.
- Serving caches to builds on other hosts: single-host only.
- Build VM wedges (`mjolnir-mne7`). The virtiofs measurement stays behind that bead.
