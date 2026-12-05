# Fresh review — 8d11f8b9

Verdict: **ACCEPT SOURCE for the test-only IPv4 pin, Nix formatting, and normal waiter completion; SEND BACK the combined-Rust evidence claim and full-CI readiness.** U1, U2 and `mjolnir-rurh.12.1.1` remain open. No privilege exception is approved.

Reviewed commit `8d11f8b9946b317cf99731c52e077c36415fd804`, root/OpenSpec AGENTS, bd prime, the bead, focused record, patches 0005/0006, waiter sources, retained Framework logs and actual base/port source over read-only SSH. No build, container launch, test execution, source repair, host/security change, subagent, upstream publication or closure was performed.

## P1 — the module run was not reached

`ci-repair-focus-20261205.md` says the wider import module ran until the 900-second deadline. The retained evidence contradicts that execution claim. `/tmp/ci-repair-bind.sh` starts a Bun probe, calls `await server.listen()`, prints address/URLs/ss, and never closes the server. Only after that process exits does the shell print `BIND_PROBE`, resolve localhost, print `=== import_test module ===`, and redirect nextest output to `ci-repair-import-module.log`.

The actual `ci-repair-bind.log` ends at `LISTEN [::1]:35341`, with none of those later markers. The module log does not exist on Framework. `/tmp/moq-ci-repair-bind.status` records `BIND_STATUS 137` at `2026-12-05T23:19:40Z`. This is evidence of the bind container being killed, not a nextest module timeout. The unclosed listener explains the observed stop point; do not infer a Rust hang from it. Correct the focused record in a subsequent repair, preserve the failed probe, and close the diagnostic server in a finally block before attempting the module run. This review does not edit either artifact.

## Worklet: source accepted, focused red/green corroborated

The retained base is `d49d055e53bebfd6a374ea6696f5e015d287c405`; port is `7bdae500f1eb97c392d0e56d9cc895c59fc0b6c5` with the r2 Nix repairs. Both restored test files hash to `e1409eae23bff63967319492fb19b7e3e4d4a1eef8a30ff83f603cd58695be1d`; both bun.lock files hash to `89dd8ff5177a200e2165f16ee45814c0d03e2bdfeb2648e65f8255b5d4f82061`. Retained red logs report Bun 1.4.4 and ECONNREFUSED at IPv4 ports 35837 (base) and 45957 (port). The common focused driver uses the port devshell for both, selecting base with `--cwd /base`. These logs do not independently inventory the two installed dependency graphs; prior matched-install evidence remains the support for that part of parity.

The separate live-listener probe reports address `::1`, family IPv6, port 35341, URL `http://localhost:35341/app/`, corroborated by ss. The focused log's getent returns IPv4 localhost; actual fetch errors independently establish that these failing requests selected IPv4. This is a separate probe, not a capture of the exact red-test sockets, and does not prove every resolver always selects IPv4.

0006 changes only `server.host` in `js/common/worklet.test.ts` to `127.0.0.1`, retaining ephemeral port, ws=false, `/app/`, real plugin, all assertions and cleanup. It preserves lazy blob/hosted asset/no-child checks, percent-encoded path, initial 404, transformed worklet, malformed URL 500, JavaScript content type and processor content. There is no product networking, DNS, public listener or plugin change. The retained green script performs that exact substitution; its log reports 2 pass, 0 fail, 16 expectations, `WORKLET_GREEN 0`, and `GREEN_END`. The current port test has no diff, corroborating restoration. This is adequate focused support for accepting the test fixture repair, not all-JS or full-CI acceptance.

The full-host script still applies only 0003 and 0005. Before any future full run, explicitly incorporate accepted 0006 into a fresh staged tree and record its hash/index identity; merely rerunning this script would omit the worklet repair. Preserve the old failed tree/logs.

## Nix formatting and waiter

The 0005 delta only expands the import attribute set; its meaning and pins are unchanged. The retained driver runs `nix develop --accept-flake-config --command nixfmt --version` and `nix develop --accept-flake-config --command nixfmt --check flake.nix nix/aggregate-modules-cer.nix nix/nixpkgs-inode-handles.nix` from `/fmt`. `ci-repair-focus-2.log` reports nixfmt 1.5.0 and `NIXFMT_CHECK 0`. The focused record identifies index `1a22b1d8014021115ca350223147db3f91e4b53b`. Independently read current format/base/r2 flake.lock hashes: all `e70a738891cf3e5c3ddd4a44cee5abba8552ec14391aab8dc5dd826b14e012a9`. No lock file is changed in the reviewed commit. No formatter was rerun here.

`deadline_keep_waiting` returns wait only for the literal true. A successful inspect returning false now leaves the loop, then docker wait retrieves the completed container's exit code, removal/status/release follow. Empty inspect output stops the polling loop and cannot become a success code (`unknown` fallback). This accepts ordinary Running=false completion. It does not establish bounded recovery from a hung Docker daemon: subsequent docker wait is still unbounded on inspection/daemon failures. The previous inline comparison already checked true, so this refactor alone does not prove the historical two-hour delay's root cause. Added tests exercise the helper, not the complete waiter lifecycle. Shell syntax and read-only patch applicability checks passed here; no runtime waiter test was rerun.

## Namespace denial: policy predicts it, exact effective attribution remains incomplete

Retained strace records `unshare(CLONE_NEWUSER) = -1 EPERM`; the probe is `unshare --map-root-user true`, matching the namespace flags preceding fakeroot/systemd-repart, not the entire derivation. The focused log records uid_map `0 0 4294967295` and CapEff `00000000a80425fb` (no SYS_ADMIN).

The repository profile and current Framework `/tmp/moq-seccomp-docker29.9.2-iouring.json` both hash to `b14b3e4eaeff6c9f538b32a047a6b1e1548ae5eb24962b83474ab5b6aae76d86`. Its default is SCMP_ACT_ERRNO, errno 1; its only unshare allow is conditional on CAP_SYS_ADMIN. Thus this profile with the documented capabilities necessarily denies unshare. The full-CI launcher names this profile and adds no SYS_ADMIN. However the focused container has been removed; the reviewed retained logs do not preserve its effective OCI filter/HostConfig and capability selection. A file currently on disk plus EPERM does not prove which filter was loaded then, nor that relaxing it would suffice.

Read-only current host evidence: user.max_user_namespaces=124803, kernel.unprivileged_userns_clone=1, LSM list `capability,landlock,lockdown,yama,bpf`; the AppArmor restriction sysctl was absent. These readings argue against the common global userns-disable/AppArmor explanations on this host now. They are not historical process-policy proof, namespace quota availability, or an audit of BPF/stacked seccomp restrictions. No correlated security audit event was retained in the material inspected.

Finite next diagnostic, with privileges unchanged: first recover existing launch receipt/OCI config, image/profile hashes, kernel/runtime versions, exact cap bounding/effective sets, uid/gid maps, Seccomp/NoNewPrivs and process LSM label. Inspect only the failure time window of existing audit/kernel logs. Record the relevant sysctls read-only and compare the effective filter's unshare rule for this architecture/capability set. If process evidence is gone, report that gap; a future separately scheduled probe may repeat exactly one `timeout 10s strace -f -e trace=unshare unshare --map-root-user true` in an approved unchanged sandbox while retaining that metadata. No privileged, SYS_ADMIN, unconfined, host sysctl or security-policy retry. Do not launch that probe as part of this review.

Only after effective seccomp denial and the build's genuine need are established should the parent assess an exact rule allowing syscall `unshare`, argument 0 equal to `CLONE_NEWUSER` (0x10000000), not arbitrary flag combinations, clone or clone3. Such a rule still exposes user-namespace creation, mapping and namespace-capable kernel paths to build code on the shared Framework kernel; namespace-local capabilities are additional attack surface even without initial-user-namespace SYS_ADMIN. Resource caps and mount restrictions remain necessary, and downstream fakeroot/repart calls may still fail. Compare an existing isolated VM, whose guest kernel contains that added userns exposure away from the shared host kernel, while checking its mounts/devices and equivalent build environment. That is a containment choice, not automatic authorization for a seccomp edit or proof a VM will pass. No allowance is applied or approved here.

## Rust: exact context first, then a bounded reproduction

The single pass is real: nextest run `4af86aae-b19f-4117-8cd8-c84b0b14bbb9`, **default** profile, one test across two binaries, 2285 skipped, 0.016s. Full r2 run `0b43b3d2-53f2-4cb4-81b1-a3be54c7bfad` used **ci** profile, 14143 tests across 82 binaries. Its logged invocation includes `KIO_DENY_HOST_TIMERS=1`, `CARGO_BUILD_WARNINGS=deny`, the pinned clippy-driver wrapper, `sh/rs/nextest.sh`, and `cargo nextest run --locked --tests`. The focused command bypasses that wrapper, uses `-p moq-mux`, and recompiles before passing. No binary hash equality is demonstrated. `sh/local.sh` defaults NEXTEST_TEST_THREADS to 4 outside GitHub Actions; that source default is not a recorded effective parallelism value.

Require nextest executable path/version/hash and test binary path/hash, Cargo features/target/profile/config, lock/source identity, cwd, relevant environment, effective test threads/groups, wrapper/ulimit/resource settings and fixture state for the failing run and proposed repro. Do not assume a fresh targeted binary matches the full-suite binary. The inspected laced test constructs its Matroska bytes in memory across Xiph/Ebml/FixedSize and grouped/ungrouped cases; there is no external fixture file in this test to blame. Audit shared runtime/global state and any suite-level setup separately.

Minimal next reproduction after that inventory: use the retained matching binary through nextest's supported reuse mechanism (verify installed CLI options), original ci profile/wrapper/environment, select the import_test module once at the recorded concurrency, with an external 120-second execution bound and retained output. Do not silently compile a substitute or spend the budget building. If it completes without reproducing, record non-reproduction and make one serial control on the same artifacts; keep the full-suite failure unresolved. No retries-as-acceptance, assertion weakening, ignored tests or isolation waiver. Further expansion must follow a concrete hypothesis. Final prescribed full CI remains owed.

## Evidence locations and retention

Raw logs read from Framework `/tmp/moq-nix-store/`, copied for inspection to local `/tmp/mj-review-8d11/`. SHA-256:

- `ci-repair-focus-2.log`: `70806cf2e0e49ec084cadae31ad0d2c700404ce870eff14094b36340d155ef98`
- `ci-repair-bind.log`: `7fb1a559b134f859af5f7457f9df894c0957bd055c8c5ecc677fef069e9016af`
- `ci-repair-unshare.strace`: `f23d2a2941daedf58e516b156c2fd86560c3ced4da7a92c69e0cb2f216cb030d`
- `ci-repair-worklet-base.log`: `05d690c0157bf1969af3d03f006ba9ddd0c99c7bfddd135fcaf3856197ba3620`
- `ci-repair-worklet-r2.log`: `66ac2a0f1e380c5e7815f906ced1cbb138330eff81eecde111cd2ef2096b45bf`
- `ci-repair-worklet-green.log`: `20cb9f9126d5bd536ecd3308ececfcd2fd8ca0a354cfb4ce1f53dfda997dcb18`
- `ci-repair-laced-r2.log`: `5f5027565b902c1c69777537fd8030ed2b2972b69946fa106c27610b180403e3`

Temporary evidence is not durable publication. This review and its bead comment preserve the findings without changing earlier evidence. Follow-up remains on the existing open bead; only the review is committed and synchronized to both Mjolnir remotes and Dolt.
