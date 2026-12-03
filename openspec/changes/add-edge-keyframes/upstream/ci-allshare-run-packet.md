# All-share finite run packet (not started)

Source accept `4cdde56e` of `029996b8`. Local preparation only. No container, no Nix build, no browser, no slot claim. C2 keeps the Framework heavy slot until the parent says it is released. This file is the reviewable packet for that later handoff.

## Artifact identity (checked locally, not rebuilt)

Same git blob on `029996b8`, `4cdde56e`, `forgejo/main` (`4cdde56e`), and `origin/main` (`4113d470`):

| file | git blob | SHA-256 |
|---|---|---|
| `0005-nix-store-inode-handles.patch` | `2958cdc1a12dbe4b4394069699ec7c8e4442154c` | `c4b9cd2c4c6bb4dda13959341a69487614d7c80ebbebdb7deb48587e91b1a2a2` |
| `nix/virtiofsd-nix-store-handles.patch` | `dc620f111556e6fb3c0b1d459555d8b7d7df1d94` | `8d7aa64a61b872d20ce35fd5c2f8fb28e4449efa62ba4890f384cdc3db3d675b` |
| `nix/nixpkgs-inode-handles.nix` | `946a67f2757c926e652d33d68c27206632363de3` | `97d7d1714d135a1f6f0c22dcc26b4723af083ba70bd4436d561863f022360ed7` |

Launcher hash guard remains `ec687673bed4d229c69f4faafbc2d184897ada61bd6598d23ec8704eacd6c1d3`. The inner patch inserts one unconditional `"--inode-file-handles=never"` and has no `tag` or `readonly` gate. `flake.lock` pin stays `e70a738891cf3e5c3ddd4a44cee5abba8552ec14391aab8dc5dd826b14e012a9`. No capability, seccomp, or mount change.

Do not reuse `ci-handles-vm-inner.sh`. It appends to `/tmp/moq-nix-store/ci-handles-vm.log`. Keep that log (`715642bb40c3ee070738566a67adadcc76379d6fd35191abd197fa3a80f085c8`, ruff rejection) and `ci-handles-vm-r2.log` (`e326cc80268ce0f887ddaf6f753b5d701c9032197bf40c8c6b4af736b089a930`, per-tag `shared` refusal). Keep `/tmp/moq-nix-store` and the prior overlay log. New logs only:

- `/tmp/moq-nix-store/ci-allshare-launcher.log`
- `/tmp/moq-nix-store/ci-allshare-startup.log`
- `/tmp/moq-nix-store/ci-allshare-vm.log`
- full CI, only after a VM pass: `/tmp/moq-nix-store/ci-allshare-full.log` (do not append `ci-r4.log`)

## Container, unchanged from the reconstructed runs

Image `ubuntu:24.04` `sha256:562111b88caa79c71391c0c4d3c2114a7d5c35915c20561fd893cb1e07929e6b`. `--cpus=2`, memory and memory-swap `8589934592`, blkio weight 100, `--dns 1.1.1.1`, `--device /dev/kvm`, `--security-opt seccomp=/tmp/moq-seccomp-docker29.9.2-iouring.json` SHA-256 `b14b3e4eaeff6c9f538b32a047a6b1e1548ae5eb24962b83474ab5b6aae76d86`, `-v /tmp/moq-nix-store:/nix`. `Privileged=false`, `CapAdd` empty, `CapDrop` empty. Nix 2.31.2 already in the store profile. Disposable tree: moq `7bdae500f1eb97c392d0e56d9cc895c59fc0b6c5` plus 0003 then this 0005, both `patch --fuzz=0`. Bind that tree read-only. Do not edit the pin. Stop on the first failure. No privilege retry.

`ci-allshare-run.sh` exits 2 until the parent sets `RUN_ALLSHARE=1` and `moq-allshare-vm` is absent. With that flag it stages 0003 and 0005 onto a clean `7bdae500` tree and starts the owned container. `ci-allshare-inner.sh` builds one launcher derivation, checks the three installed argv shapes, holds a client on each socket for the 30s startup, and only then runs the 1500s `github-runner-vm` build. Exit 0 means that Nix check exited 0.

## 1. Built launcher, three argv shapes

The inner script lists `nix path-info --recursive --derivation` for the check and keeps a path only when it is exactly one `run-virtiofsd-qemu-1.0.drv`. Zero or several is a stop. It builds that derivation and does not build the VM test yet.

Record the output path. `ruff format --check` must already be green in that build (the one-line star-args form is the historical rejection, not this patch). On the installed `__init__.py`, require one `--inode-file-handles=never` and no `tag ==` gate. Print the three lists the function builds. They differ only in tag, flag, cache, and paths:

| tag | flag | cache |
|---|---|---|
| `nix-store` | `readonly` | `always` |
| `xchg` | `writeback` | `auto` |
| `shared` | `writeback` | `auto` |

Each list keeps `--sandbox=none`, `--seccomp=none`, socket path, shared dir, uid/gid host mapping, and no-announce-submounts. Record the virtiofsd binary hash the output substitutes. The previously observed binary was `b46a452f284353694b16406e5238c80e6ba95f33a8f1a5cb14ad10914b7de4e7`. A different hash stops the packet.

## 2. One 30s startup, usable sockets

Same container. Three virtiofsd processes, one per argv shape, sockets under a new mode `0700` directory. Host deadline 30s, then stop the container. Pass only if each process is alive while a client holds its socket (`CONNECT` and still alive). A leftover socket path is not a pass. The daemon may exit after the only client disconnects; that exit is not a startup failure. Log `ci-allshare-startup.log`. Any capability error stops the packet before the VM.

## 3. One VM check, 1500s

Only if step 2 passed. New container name `moq-allshare-vm`. Host-enforced 1500s deadline. Fresh log `ci-allshare-vm.log`. Command:

```bash
nix build --accept-flake-config --no-link -L .#checks.x86_64-linux.github-runner-vm
```

Stop on the next failure. Do not substitute full CI for a VM failure. Do not delete the two historical handle logs.

## Strict full CI, only if the VM exits 0

Not authorized by preparing this packet. Parent reads `ci-allshare-vm.log` and releases full CI separately. Prerequisites before that command:

- Steps 1–3 passed on this same disposable tree (0003 + this 0005). `flake.lock` still `e70a7388…`.
- Same unprivileged container limits, seccomp file, and `/nix` store. Fresh log `ci-allshare-full.log`.
- `ci-full-preflight.sh` is the first devshell command. It prints git, `HEAD^{tree}`, rustc, and bun, requires git on `PATH`, then `exec just ci --all`.
- The recipe sets `CI_STRICT=1`. Do not unset it. Do not set `ALLOW_HOST_TOOLCHAIN`. Do not skip `check flake`, the worklet, or nextest.
- Invocation: `nix develop --accept-flake-config --command bash /opt/ci-full-preflight.sh`.
- U1 stays open unless that command exits 0. The unpatched base `linux-6.18.64-modules` derivation was still unexecuted at packet write. No upstream publication.
