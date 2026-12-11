# mjolnir-fj6y.5 — macOS build offload feasibility

Research date: 2026-12-10 America/Los_Angeles (2026-12-11 UTC). Decision-producing brief; no production implementation.

## Decision

Proceed with Linux frontend build/check capability as a candidate for the reusable private builder. Keep the native Mac build as the release authority. Consider an owner-private compiler cache as a separate measured experiment; defer sccache distributed Apple-target Rust compilation until a toolchain-only proof succeeds. Neither cache nor distributed compilation is a prerequisite for Linux delivery. No speedup has been established.

## Inspected inputs

Read-only desktop HEAD `057fe441e28d979bc496a684398236f8ed7f9c92`; protocol HEAD `7192ae7ba209b8684aecf9fc8af55ae5609b715f`. These revisions identify inspected repositories, not an assertion that every working-tree file was clean.

- `../identikey-desktop/package.json`: `build` invokes `vite build`; `check` invokes SvelteKit sync and svelte-check; no frontend test script is defined. Bun is the configured runner.
- `svelte.config.js`: static adapter, index.html fallback. `src-tauri/tauri.conf.json`: beforeBuildCommand runs `bun run build`, frontendDist is `../build`.
- `src-tauri/Cargo.toml`: sibling protocol auth/wallet path dependencies; macOS always enables auth's enclave feature and AppKit/Foundation dependencies. App library emits staticlib, cdylib and rlib. Release uses opt-level 3, one codegen unit, LTO, abort and stripping.
- `../identikey-protocol/crates/identikey-auth/Cargo.toml`: enclave selects macOS Security/Core Foundation, versus Linux TPM libraries. The workspace's vendor patches belong to that workspace; do not assume the separate desktop manifest inherits them.
- `scripts/macos-dev-app.sh`: native bundle, provisioning profile, codesign with keychain entitlement, verification and launch. `src-tauri/src/identity.rs`: Mac SecureEnclaveSigner. These remain on the Mac, including persistence/relaunch and hardware tests.
- `e2e/run.sh`: Linux app/debug build and headless journeys; signin additionally needs sibling identikey-core. Linux journeys do not validate Mac WebKit, keychain or Secure Enclave behavior.

## What can move

**Frontend:** source analysis and static asset generation are reasonable Linux jobs. Sync package.json, bun.lock, frontend/config/static files; install dependencies on Linux from the lock, never copy Mac node_modules (native package selection). Download only verified `build/` assets with source/lock/config identity. Tauri's [SvelteKit guide](https://v2.tauri.app/start/frontend/sveltekit/) supports this static-asset boundary. A later integration must prevent beforeBuildCommand from regenerating downloaded assets and demonstrate that the Mac bundle consumes that exact artifact. No existing integration was changed.

**Compiler cache:** remote storage serves existing compiler outputs. A miss still compiles on the Mac unless distributed execution is configured separately. Do not expect a Linux-target build to populate Apple-target entries. An owner-private backend, credentials, quota, eviction and trusted output provenance are prerequisites; the unfinished shared-cache work is not assumed available. The [sccache README](https://github.com/mozilla/sccache/blob/main/README.md) documents RUSTC_WRAPPER and remote storage backends.

The [Rust caveats](https://github.com/mozilla/sccache/blob/main/docs/Rust.md) limit useful coverage: incremental compilations are normally uncached and are not distributed; linker-invoking binaries, cdylibs and proc macros are not cached. Plain dependency rlibs are candidates, not the entire app invocation. Compilation of a build-script executable and its subsequent execution are separate; running build scripts is not remotely executed by setting RUSTC_WRAPPER. Macro filesystem/native dependencies need care. Baseline local incremental development separately from CARGO_INCREMENTAL=0 experiments; do not globally disable incremental compilation to inflate hits. Final LTO/link remains a Mac cost.

**Actual distributed Rust:** a miss must demonstrably execute rustc on a Linux worker and return Apple-target outputs. The [distributed quickstart](https://github.com/mozilla/sccache/blob/main/docs/DistributedQuickstart.md) supports Mac clients with less testing, an explicit custom archive and the same rustc version locally/remotely. It requires a Linux scheduler, authenticated worker and bubblewrap; its overlay worker runs as root. A private VM alone does not establish these services. Its dated SDK example is not evidence for this Apple Silicon app. The [distributed design](https://github.com/mozilla/sccache/blob/main/docs/Distributed.md) requires client-to-worker connectivity and trusts workers to produce code; isolate per owner and protect transport/authentication.

The archive must contain a Linux-executable compiler and runtime dependencies, matching the Mac compiler version/metadata expectations, plus aarch64-apple-darwin target libraries. A Mac rustc binary cannot execute on Linux. Host proc macros and build scripts stay Mac-compatible/local. More strongly, the current Mac sccache client disallows dylib inputs, so a crate consuming a Mac proc macro must compile locally too, even if its output is an rlib. This affects derive-heavy dependencies (including serde/zeroize); only macro-free, otherwise eligible rlibs are positive distribution candidates. See the pinned [platform guard](https://github.com/mozilla/sccache/blob/29f0f592d14141de0a11afea48c61ede4fd2f33f/src/compiler/compiler.rs) and [input packaging](https://github.com/mozilla/sccache/blob/29f0f592d14141de0a11afea48c61ede4fd2f33f/src/compiler/rust.rs#L2763-L2768). [Rust's Apple target documentation](https://doc.rust-lang.org/rustc/platform-support/apple-darwin.html) says cross C compilation/linking may need the SDK. SDK need is workload-specific, not proof that every pure Rust rlib needs it. No SDK was copied, and no permission to redistribute one is inferred: applicable accepted agreements require review before any archive containing Apple material is prepared ([Apple agreements](https://developer.apple.com/support/terms/)).

## Bounded experiment and limits

`frontend-probe.py` copied frontend source/config/static files and the existing 89 MiB node_modules into a disposable directory under this research directory; no install, sibling writes, Rust build, signing, service change, or remote execution. Each command had a 60-second timeout. Local environment: Bun 1.3.14; rustc 1.96.0 (ac68faa20), host aarch64-apple-darwin. The local Vite actually resolved to 8.4.1; manifest ranges alone are not exact dependency versions.

`bun run check` passed with zero errors/warnings; `bun run build` passed and produced 20 static files including index.html, totaling 636642 bytes on the final rerun (the first run, inspected by Astra, produced 636647 bytes). Byte-for-byte reproducibility was not established. Raw output is in `frontend-probe-results.json`; rerun with `python3 docs/research/macos-rust-offload/frontend-probe.py`. This establishes the frontend command boundary on this Mac using already installed dependencies. It does **not** establish Linux dependency installation, output parity, artifact consumption by a Mac bundle, application correctness, or performance. No remote host was probed: no configured scheduler/worker/toolchain endpoint was supplied and sccache was absent from PATH. Remote cache hits and distributed Rust execution remain unverified.

## Costs, prerequisites and next decision

No monetary spend or host reconfiguration occurred. Ongoing costs would include VM CPU/RAM, persistent source/toolchain/cache disk, cache retention, source/output traffic, TLS/auth operations and compiler/archive maintenance. There is no priced estimate or measured remote throughput yet. Frontend transfer/setup overhead may exceed saved build time; a warm local Cargo build may beat a remote cache.

Before selecting any default, use an isolated authorized test VM and fixed source/lock/toolchain/profile/target inputs:

1. Frontend: Linux-native frozen dependency install, check/build, artifact digest and Mac consumption test. Measure end-to-end sync, queue, execution, download and Mac remainder against the same native baseline.
2. Cache: owner-private backend plus local sccache; record eligible invocations, hits/misses, bytes and uncached reasons on cold, restored-cache and edited builds. Never clear shared Cargo/cache state for benchmarking.
3. Distributed: legal/toolchain inventory first; minimal pure-Rust Apple rlib with forced miss and worker logs proving remote execution; then a macro-free dependency rlib and the app dependency graph. Use a Mac proc-macro consumer as a negative test for local fallback, not as an expected remote success; check build-script execution separately. Confirm returned output compatibility via local Mac link. Report fallback-to-local separately, and test unavailable worker failure behavior.
4. Repeat representative debug/edit and release builds, with local final link/sign/package and Secure Enclave regression tests. Adopt only after repeatable end-to-end benefit and correct native results; otherwise retain the Linux-only builder.

## Acceptance disposition

Satisfied: current profile inspected; frontend/cache/distribution distinguished; bounded available experiment recorded; unsupported cases and prerequisites/costs explicit; native Mac boundary preserved. This is a feasibility outcome, not a distributed-compilation go verdict. Out of scope: production cache/scheduler installation, SDK or key transfer, signing changes, service changes, guaranteed acceleration, and Linux lane gating. Preparation authority is root mjolnir-fj6y GRANT 2026-12-10; closure belongs to the orchestrator under --no-beads.

Independent Astra review: `review-astra.md`, round 1 send-back. The specific dylib/proc-macro finding is corrected above and in the proposed experiment. Probe failure propagation was also tightened and the probe rerun. No independent acceptance is claimed; brief rigor does not require an architecture acceptance gate.
