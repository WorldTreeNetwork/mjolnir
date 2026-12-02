# Capset microprobes, reconstructed container, 2026-12-02

Label: reconstructed. Original VM container `8d8e48842f73` was already gone. This run did not start virtiofsd, QEMU, or full CI. No capability was added. No seccomp edit. Slot `2026-12-02T11:21:05Z`–`2026-12-02T11:22:15Z`.

## Sources

virtiofsd tag `v1.14.0`, `src/main.rs` `drop_capabilities` (gitlab raw `v1.14.0`). Default caps are CHOWN, DAC_OVERRIDE, FOWNER, FSETID, SETGID, SETUID, MKNOD, SETFCAP. CLI `--inode-file-handles` defaults to `prefer`. The function inserts `DAC_READ_SEARCH` whenever the mode is not `Never`. The nix-store argv omitted the flag, so the default is why the earlier trace requested that bit. `capng::clear(BOTH)` then `updatev` permitted|effective then `apply(BOTH)`. The error string is `can't apply the child capabilities`. Nix source tree `31kcnc16jnwz1i75djdlmhck0jbf5w8s-source` is not materialized; citation is the tag, not that store path.

libcap-ng tag `v0.9.6`, `src/cap-ng.c` (github `stevegrubb/libcap-ng` tag `v0.9.6`). `capng_clear(BOTH)` zeros the staged capability words and the bounding words. `capng_apply(BOTH)` issues `PR_CAPBSET_DROP` for every capability whose staged bounding bit is clear, which after `clear(BOTH)` is every cap through `last_cap`, and only then calls `capset` (`rc = -5` on failure). The bounding drop needs effective `CAP_SETPCAP`. Nix drv `31b8m13vqjhrb2k67yq7bzxvydjixl2k-libcap-ng-0.9.6.drv` names store path `0gvjnrg40gdc93knd4vnbx5jqsk2gcl2-source` and has no fetch URL in the drv text; citation is the tag.

Kernel: host `Linux 7.3.6-arch1-2`. `torvalds/linux` tag `v7.3.6` raw `security/commoncap.c` returned 404. Cited file is `gregkh/linux` tag `v7.3.6` `security/commoncap.c`, SHA-256 `93ed1f5a01c0439e8552bdd70429ce074a40240d9b9696bfb9bbc698760de810`. `cap_capset` returns `EPERM` when the new inheritable set is outside `old inheritable | bounding`, when the new permitted set is not a subset of the old permitted set, or when the new effective set is not a subset of the new permitted set. The bounding set does not reject a drop of already-permitted bits. This file is the stable tag, not a diff against Arch patches on `7.3.6-arch1-2`.

## Config signature

Container `ed945d6d9f63ecc0eb4b2823015a68b5ebb905c3955128433b1b2570d8976986`, name `moq-cap-probe`, removed after the run. Image `ubuntu:24.04` `sha256:562111b88caa79c71391c0c4d3c2114a7d5c35915c20561fd893cb1e07929e6b`. Inspected HostConfig: `Privileged=false`, `CapAdd=null`, `CapDrop=null`, `NanoCpus=2000000000`, `Memory=8589934592`, `MemorySwap=8589934592`, device `/dev/kvm`, `Dns=["1.1.1.1"]`, bind `/tmp/moq-nix-store:/nix`. Seccomp file `/tmp/moq-seccomp-docker29.9.2-iouring.json` SHA-256 `b14b3e4eaeff6c9f538b32a047a6b1e1548ae5eb24962b83474ab5b6aae76d86`. Extra bind `/tmp/cap-probe:/cap-probe:ro` is the probe binary only. Outer deadline 45s, declared before start. Window `2026-12-02T11:21:46Z`–`2026-12-02T11:21:46Z`. `docker wait` status 0.

Probe source `ci-cap-probe.c`. Static binary SHA-256 `972ea1c157b8bc0c90e1b3136c5545f62fbe9e2508bfb1c578f1dfd49ff7154c`.

## Results

Parent pid 1 before, between, and after both children: `CapPrm`/`CapEff`/`CapBnd` `00000000a80425fb`, inheritable and ambient 0, `NoNewPrivs=0`, `Seccomp=2`. The parent bounding set did not change. Each child started with that same bounding set, so the second child did not inherit the first child's drops.

Both children: `PR_CAPBSET_DROP` for caps 0 through 40 returned 0. After the drops, permitted and effective were still `a80425fb` and `CapBnd` was 0. `Seccomp` stayed 2. No `SIGSYS`.

Requested mask `0x880000df`. Intersection with initial permitted `0xa80425fb` is `0x880000db` (bit 2, `CAP_DAC_READ_SEARCH`, is the only requested bit missing).

| child | mask | capset | errno | permitted after |
|---|---|---|---|---|
| subset pid 7 | `880000db` | 0 | 0 | `880000db` |
| subset plus DAC_READ_SEARCH pid 8 | `880000df` | -1 | 1 (`EPERM`) | still `a80425fb` |

The subset capset succeeds under this unchanged seccomp filter after the same bounding-set clear. The `EPERM` on the earlier virtiofsd `capset` matches attempted permitted-set growth by `CAP_DAC_READ_SEARCH`, not the bounding-set drops and not a seccomp denial.

## Proposal, not applied

Smallest next environment change: for the nix-store virtiofsd only, pass `--inode-file-handles=never`. virtiofsd v1.14.0 then does not insert `DAC_READ_SEARCH`. The resulting mask is the subset this probe applied successfully. Exposure: no new capability, no seccomp change, no `--privileged`. The nix-store share would not use file handles. Residual risk is a virtiofsd behavior change (path lookup instead of handles), not a privilege change. `--modcaps=-DAC_READ_SEARCH` alone is the wrong switch: the same function exits if that cap is removed while the mode is not `Never`.

Wider alternative, only if file handles are required: `--cap-add CAP_DAC_READ_SEARCH` on this CI container. Exposure: every process in the container gains the bit in permitted and bounding. This seccomp profile allows `open_by_handle_at` when that capability is present, so the grant is container-wide, not virtiofsd-only. Still narrower than `--privileged` or `CAP_SYS_ADMIN`. Not applied.
