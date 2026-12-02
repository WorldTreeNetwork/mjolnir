# Independent bounded CI evidence review — c2a3b214

Verdict: **ACCEPT the narrow modules.cer packaging repair at the tested pin. DO NOT ACCEPT full CI or a worklet repair.** No blocking defect found in the narrow overlay. The VM harness still fails before guest boot, the retained base derivation remains unrun, and the historical worklet failure remains unexplained.

Reviewed `c2a3b2143b4560aade741a65d32c3d3a0ac9fe52`, source acceptance `b62e45231c1c9fa2c7076b052e60f7c6b971a4d2`, root/OpenSpec instructions, bd prime, `.12.1.1`, repair plan/resume, scripts and retained Framework evidence. Framework inspection was read-only over SSH to `dorje@100.121.90.25`; the configured `framework` LAN alias timed out. No build, container start/restart, privilege retry, test rerun, product edit, issue closure, publication or subagent was performed. C2 files, scheduling and slot ownership are preserved.

## Packaging acceptance

- Independently reconstructed the new-file body of patch 0003: byte-identical to the standalone overlay, 1054 bytes, SHA-256 `3acaf4279fcc80a25a1254b6f0b6b146c1c64fadfd46b8916d70bb8edffef17e`. The retained evaluation input, disposable VM checkout and `/tmp/moq-nix-store/src` overlay have that same hash. The VM checkout diff contains only the flake import and new overlay. Pinned aggregator source hash is `46d333e85e76ce9d654e2e70f547f827c26fa75f37e0d0fd1df8c0aa2092bc0f`.
- `ci-eval-overlay.sh` evaluates actual postBuild text with `nix eval --raw`. The retained `eval.out` records the positive original-fragment/mktemp/removal checks and four successful refusals: zero, indentation drift, command drift and duplicate. These are evaluated `tryEval` failures, not Python string-only controls. The warning about absent nixbld does not replace a failing evaluation; every negative reports status 0 and stdout false.
- The fixture shell matches the overlay replacement and preserves the external-certificate append. `fixtures.out` records all checks true for regular, symlink and hardlink cases: exact bytes including trailing newline and append order, unchanged external input hash/mode/inode, regular non-symlink output. The hardlink case's unchanged source bytes plus appended output also demonstrate separation. Qualification: the regular case creates a separate destination containing the same bytes; its external-input invariant is trivial, whereas symlink/hardlink cases actually alias the protected input. Replacing the destination inode is intentional. This does not invalidate the same-file regular-copy regression check.
- `ci-vm-overlay.log:982` records an actual build of `3dhjjvmfkbxwl27l1pwl1yh7r4xc2338-linux-6.18.64-modules.drv`. The retained derivation contains mktemp and no old remove-destination command. Its output `3f49s950hnn1x824mnh5hwf5jxcln3gs-linux-6.18.64-modules` exists; line 990 onward records the shrunk derivation consuming modules from it. This is stronger than merely observing no cp error. The earlier `ci-r4.log:27536` retains the same-file failure; the new log has none.
- The initial missing-overlay failure was flake source inclusion, repaired by staging the new file in the disposable checkout. It is not a successful VM test. The second build exits 1 at the distinct VM-test derivation after packaging succeeds.

This accepts patch 0003's bounded packaging correction at nixpkgs `9996594bd38077de6a018ec17453ba3d99182787`, without a lock bump. It does not establish a completed failing base build, a successful runner VM, or broad kernel/runtime correctness. **The base derivation was not executed.**

## Worklet acceptance boundary

The two retained `.worklet-frozen-install.json` receipts match the exact base/port commit/tree and lock hashes, Bun 1.4.4, frozen install with scripts disabled, and status 0. Independently recomputed install-log digests match the report (`3200059a…` base, `aceffd62…` port). `inputs.json` contains all four disposable resolutions: Vite 8.3.8, direct rolldown 1.3.2, and Vite-internal rolldown 1.2.19 at distinct canonical entries. The inspected runner imports each executable entry before recording it and before any test. This is executable-graph evidence, subject to the already stated local-receipt/dependency-stability boundary.

`results.json` and all four individual logs agree: base control, base instrumented, port control and port instrumented each exit 0 with two passing tests, no failures and 16 assertions, under the 60-second limit. Precisely two runs are uninstrumented controls. Both instrumented runs show IPv6 `::1`, localhost URL, first fetch 404, then DNS results containing IPv6 and IPv4. DNS is gathered after fetch, so it does not establish which address the historical failing fetch selected.

The entire 0004 delta is exactly `@@ -87,9 +88,29 @@` to `@@ -87,11 +88,31 @@`; no payload changed. The corrected counts match its body and the retained instrumented logs show successful application. This is a patch-format repair, not a worklet behavior fix. The report's no-reproduction/no-fix claim is truthful. Keep the old ECONNREFUSED evidence; do not demand a speculative bind-address patch or weaken an assertion to explain a failure that did not reproduce. These host Bun runs also do not reproduce the complete earlier Nix/container environment.

## VM failure and smallest next gate

The failed check is `0z0ap5zbgxn7122gvckvhnz68j6p6gmk-vm-test-run-github-runner-vm.drv`, ending at 11:02:46Z with status 1. virtiofsd reports inability to apply child capabilities before QEMU reports connection refused on a **Unix-domain nix-store socket**. The file-descriptor limit message is a warning with a fallback, not the observed fatal event. There is no evidence here for a host firewall change.

Read retained store source `g5y0ki4yfnnxz0l2j4ws0b76683pn0fd-run-virtiofsd-qemu/run_virtiofsd_qemu/__init__.py:19–42`: it launches virtiofsd with `--sandbox=none --seccomp=none`, UID/GID translation `host:65534:0:1`, and waits for socket-path existence, not a successful connection/readiness handshake. A socket pathname can therefore exist while its daemon exits; the QEMU refusal is consistent with the earlier daemon failure, not independent proof of a networking defect.

The retained binary derivation identifies virtiofsd 1.14.0 and libcap-ng 0.9.6. Its full Rust source is not materialized at the recorded store source path. The retained container launch scripts provide `/dev/kvm`, CPU/memory limits and the custom Docker seccomp profile, with no cap-add or privileged flag. That profile, SHA-256 `b14b3e4eaeff6c9f538b32a047a6b1e1548ae5eb24962b83474ab5b6aae76d86`, explicitly allows capget, capset and prctl without argument restrictions. Virtiofsd's own seccomp filter is disabled; Docker's outer filter is a separate layer.

**Remaining evidence gap:** the removed VM experiment container's exact outer argv/HostConfig and process capability/namespace state were not retained in the inspected artifacts. The full-CI launch scripts are context, not proof of that removed container's exact settings. The fatal message does not name a syscall, errno or missing capability. A missing capability in the relevant user namespace is a leading hypothesis; neither a particular capability nor an outer seccomp denial is proven. Do not prescribe `--privileged`, seccomp-unconfined, or a host firewall change.

The next finite gate is a **single virtiofsd startup diagnostic**, not another VM build:

1. First recover the exact experiment launch configuration from its original command record, and match the pinned virtiofsd/libcap-ng source to the retained derivations. If that command record cannot be recovered, explicitly label the next environment reconstructed; retain its image digest, argv, HostConfig and seccomp hash before cleanup.
2. After C2 releases the slot and the parent authorizes execution, use the same container/Nix builder namespace and unchanged privileges for one at-most-30-second launch of the same virtiofsd command against a disposable share/socket. No QEMU, dependency rebuild, full CI or privilege retry. Retain UID/GID mappings, user/mount namespace IDs, CapInh/Prm/Eff/Bnd/Amb, NoNewPrivs and Seccomp at the actual launch context. Capture capget/capset/prctl, namespace and socket syscalls with return values and daemon stderr/exit; use available tracing only, and stop/report if tracing itself is blocked.
3. Compare the requested capability masks with the permitted/bounding sets and namespace ownership. A failed capset requesting unavailable capabilities supports a capability-specific proposal; an actual denied syscall plus matching filter/audit evidence supports a seccomp-specific proposal. If capabilities succeed, follow socket bind/listen/exit and the wrapper's existence-only readiness check. Retain the first failing operation and stop; propose only the demonstrated minimum change for separate review.

That gate distinguishes a capability failure from filter denial or later startup/readiness failure. It is proposed, not executed or authorization to alter the harness. A successful probe would still leave the targeted VM check, combined Rust context, and final unchanged strict `nix develop --accept-flake-config --command just ci --all` owed. `.12.1.1`, U1 and U2 remain open.

## Retained evidence digests and review checks

Framework paths and SHA-256 at review time:

- `/tmp/ci-eval/eval.out`: `6fc873f953ea998e271c5174280781d60dc1cc1809ba658c5fa02f995519ed54`
- `/tmp/ci-eval/fixtures.out`: `81eb8acf2b560177f54aac33559e93886757e83ed359438090173252e65402d2`
- `/tmp/moq-nix-store/ci-vm-overlay.log`: `cddd5c8610d2db8940f027a3e62432ab6152574ecf76e2fafb1e4deabe2b5189`
- `/tmp/ci-eval/worklet-logs-20261202T1110Z/inputs.json`: `4f016a74492d45b11e39a6ec53583e087538d8b7fd36f02f2c18a66928541d72`
- `/tmp/ci-eval/worklet-logs-20261202T1110Z/results.json`: `9702f1142bdff2db11ca676319f8cafcdaf6bcc71f35db7bfde712ddfe22fd47`

Review verification: exact overlay/patch comparison, exact header-only comparison, read-only source/log/receipt checks, shell syntax and scoped whitespace checks. No new runtime reproduction is claimed. Only this review and an additive bead comment are written; review synchronization goes to both Mjolnir remotes and Dolt, without upstream publication or closure.
