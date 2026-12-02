# Virtiofsd startup trace 2026-12-02

One diagnostic launch. Not a VM rebuild, not a privilege change, and not a cause claim beyond the trace below. Full CI and the historical worklet failure stay open.

## Recovered configuration

Container `moq-ci-vm-overlay` id `8d8e48842f732ca338aa3a97c3e3d3850402c468e930bd9a03d7d1f698118a49` was removed after the 11:02:46Z failure. `/var/lib/docker/containers/8d8e4884…` is gone, so this relaunch is **reconstructed**, not a recovered HostConfig.

The reconstruction uses the recorded launch: image `ubuntu:24.04` `sha256:562111b88caa79c71391c0c4d3c2114a7d5c35915c20561fd893cb1e07929e6b`, `--cpus=2` (`NanoCpus=2000000000`), `--memory=8g` (`8589934592`), `--memory-swap=8g`, `--device /dev/kvm`, seccomp file `/tmp/moq-seccomp-docker29.9.2-iouring.json` SHA-256 `b14b3e4eaeff6c9f538b32a047a6b1e1548ae5eb24962b83474ab5b6aae76d86`, Nix store mounted at `/nix`. Inspected before cleanup: `privileged=false`, `CapAdd=null`, `CapDrop=null`. No seccomp edit.

Sibling `moq-ci-8365537e` was only read. It has the same image, privileged false, null CapAdd, kvm, 8g, and 2 cpus. That is context, not this container's saved HostConfig.

Pinned launcher source `g5y0ki4yfnnxz0l2j4ws0b76683pn0fd-run-virtiofsd-qemu/run_virtiofsd_qemu/__init__.py` SHA-256 `ec687673bed4d229c69f4faafbc2d184897ada61bd6598d23ec8704eacd6c1d3`. Built copy `ldl1b6g25f3z9cismi2n860kzijampbg-run-virtiofsd-qemu-1.0` SHA-256 `f498160225f14c7586917f129c7562abf1e5dd5087bd724fe05a9029544c6e65` substitutes binary `/nix/store/vm4ziscmwpi3bj0pb4irs1qyir3jggzd-virtiofsd-1.14.0/bin/virtiofsd` SHA-256 `b46a452f284353694b16406e5238c80e6ba95f33a8f1a5cb14ad10914b7de4e7`, BuildID `034405b744f1f1436f2af2a270f159dae7bac6b6`. `libcap-ng.so.0.0.0` from `wlwfib24sapw01gny10balapq1pakz10-libcap-ng-0.9.6` SHA-256 `fbf2ea742d52c36f2cbba606334d9d85a48693d1e56bd95bdee6bd520728e1c5`.

`qemu-vm.nix` builds the nix-store share as tag `nix-store`, `cache = always`, writable off, so the fourth field is `readonly`. The traced argv is that share only. No QEMU.

## Launch context

Declared `2026-12-02T11:14:04Z`: virtiofsd 30s, container 180s. Container left at 4s. Slot released `2026-12-02T11:14:41Z`.

PID 1 in the reconstructed container, before virtiofsd:

- Uid/Gid `0 0 0 0`
- uid_map and gid_map `0 0 4294967295` (no id shift)
- user namespace `user:[4026531837]`
- `CapInh=0`, `CapAmb=0`, `CapPrm=CapEff=CapBnd=00000000a80425fb`
- `NoNewPrivs=0`, `Seccomp=2` (filter mode)

`a80425fb` is the default Docker permitted set: CHOWN, DAC_OVERRIDE, FOWNER, FSETID, KILL, SETGID, SETUID, SETPCAP, NET_BIND_SERVICE, NET_RAW, SYS_CHROOT, MKNOD, AUDIT_WRITE, SETFCAP. It does not include DAC_READ_SEARCH or SYS_ADMIN.

This is container-root in that namespace. It is not a recovered Nix builder pid from the removed build.

## Trace

`strace` 6.8 from the image packages. Trace SHA-256 `fe3b9e28d7bdb2c008cd409bbb0a43364f9907a5f24a85d3d237228b2df2040a`. Run log `virtiofsd-trace-run.txt` SHA-256 `5a17cdc9acdce053cb71e19d962f80d7ba00eaf39f62648505997476d2ca4b71`. `*.log` is gitignored, so the retained text is this `.txt` copy.

Virtiofsd printed the same two lines as the VM log: the open-file limit warning, then `can't apply the child capabilities: failed to sync capabilities with the kernel`. Wait status 1. The socket pathname `/tmp/vfsock/nix-store` existed after exit. That matches the wrapper, which proceeds when the path exists.

Syscall order for pid 180:

1. `socket`, `bind`, and `listen` on `/tmp/vfsock/nix-store` returned 0.
2. `capget` returned permitted/effective equal to `a80425fb`, inheritable 0.
3. `prctl(PR_CAPBSET_DROP, …)` returned 0 for every capability from CHOWN through CHECKPOINT_RESTORE, clearing the bounding set.
4. `capset` then requested effective and permitted `CHOWN|DAC_OVERRIDE|DAC_READ_SEARCH|FOWNER|FSETID|SETGID|SETUID|MKNOD|SETFCAP`, inheritable 0. It returned `-1 EPERM`. The process exited 1.

No traced call returned `ENOSYS` or died with `SIGSYS`. The failing operation in this trace is `capset` `EPERM`, after the bounding-set drops and on a mask that adds `CAP_DAC_READ_SEARCH` to the earlier permitted set. Both facts are in the trace. This single `capset` does not separate those two kernel checks, so it does not by itself justify adding one capability or changing seccomp. No such change was made.

## Not done

No second launch, no `--privileged`, no capability or seccomp edit, no host firewall, DNS, or Tailscale change, no QEMU, no full CI. `.12.1.1` stays open.
