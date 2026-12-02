# Nix-store inode handles, 2026-12-02

Parent choice from `de91e932`: `--inode-file-handles=never` on the read-only nix-store virtiofsd share only. No `CAP_DAC_READ_SEARCH`, `CAP_SYS_ADMIN`, `--privileged`, modcaps, or seccomp change. Slot `2026-12-02T11:28:06Z`–`2026-12-02T11:30:27Z`. `/tmp/moq-nix-store` kept. Previous log `/tmp/moq-nix-store/ci-vm-overlay.log` (`cddd5c86…`) kept. The unpatched nixpkgs `linux-6.18.64-modules` base derivation was not executed.

## Semantics (virtiofsd tag v1.14.0 `src/main.rs`)

`--inode-file-handles` defaults to `prefer`. The clap text defines `never` as always using `O_PATH` file descriptors, `prefer` as trying file handles and falling back to `O_PATH` where the filesystem has no handles, and `mandatory` as handles only. File handles reduce the number of descriptors virtiofsd keeps open. `drop_capabilities` inserts `DAC_READ_SEARCH` only when the mode is not `Never`.

Resource implication for this read-only nix-store share: virtiofsd keeps an `O_PATH` descriptor per referenced inode instead of a file handle. The nix store is immutable, so the handle advantage (stable identity across rename, fewer open descriptors) is the cost of `never`. No new capability. Writable shares and every tag other than `nix-store` keep the upstream argv, including default `prefer`.

## Artifact

`0005-nix-store-inode-handles.patch` applies on the tree that already has 0003. SHA-256 `6dcc923664f3a68fb639eda1a6e4190dc10928733a064a6e6396122066332a91`. It does not edit `flake.lock`. `nix/nixpkgs-inode-handles.nix` SHA-256 `36146ae87b21538fb2e56cc877eccd340de5472e3c57daa977b32517891caa8f` copies the pinned nixpkgs, requires launcher `__init__.py` SHA-256 `ec687673bed4d229c69f4faafbc2d184897ada61bd6598d23ec8704eacd6c1d3`, and runs `patch --fuzz=0`. Any other hash exits 1. The inner patch `nix/virtiofsd-nix-store-handles.patch` SHA-256 `27bc5cfd7a7b9c19ae2e2eb007b3da7d4d5bf7422f966ff7af5b3c3955c9562d` adds one argument only when `tag == "nix-store"` and `flag == "readonly"`. Socket path, shared dir, readonly, cache, sandbox, seccomp, uid/gid translation stay as upstream.

The launcher is `hostPkgs.callPackage ./run-virtiofsd-qemu` inside nixpkgs `qemu-vm.nix`, so a pkgs overlay of the package name would not reach it. The flake imports the patched nixpkgs tree. That copy is the resource cost of the artifact (pinned source is 342M).

## Startup

Reconstructed container, same image `sha256:562111b88caa79c71391c0c4d3c2114a7d5c35915c20561fd893cb1e07929e6b`, `Privileged=false`, `CapAdd=null`, `NanoCpus=2000000000`, memory `8589934592`, `/dev/kvm`, DNS `1.1.1.1`, seccomp SHA-256 `b14b3e4eaeff6c9f538b32a047a6b1e1548ae5eb24962b83474ab5b6aae76d86`, `/tmp/moq-nix-store` at `/nix`. Binary SHA-256 remains `b46a452f284353694b16406e5238c80e6ba95f33a8f1a5cb14ad10914b7de4e7`.

First container `ad97be398e89202bc382d536aa60279aaf350abfe12ba4d1ed854fc5496f37e0`, `2026-12-02T11:29:05Z`–`11:29:09Z`, `docker wait` 0. Argv is the nix-store share plus `--inode-file-handles=never`. Process stayed alive. virtiofsd logged `Waiting for vhost-user socket connection...`. The image has no python3, so that run did not connect.

Second container, same flags, `11:29:25Z`–`11:29:26Z`, nix store python `bya4ansy58az5133kryqp2cvrxbnz8qy-python3-3.14.10`. `CONNECT_OK` and `ALIVE_AFTER_CONNECT`. virtiofsd logged `Client connected, servicing requests`, then `Client disconnected, shutting down` when the probe closed the socket. The shell then saw the process gone and exited 1. That exit is the one-client shutdown, after a usable connection. The open-file limit line is the same warning as the earlier failure. There is no capability error. Owned processes and both containers were removed.

## Targeted VM check

Startup had connected, so one `github-runner-vm` build ran. Container `241b1b6d9d311e3a0d91b7031b14015ed8efe4b035f3f8b2e1c733a55674f3e3`, name `moq-handles-vm`, same unprivileged HostConfig, binds `/tmp/moq-vm-handles` and the inner script. Input `7bdae500f1eb97c392d0e56d9cc895c59fc0b6c5` plus 0003 and 0005. Nix 2.31.2. Deadline 1500s. Window `2026-12-02T11:29:49Z`–`2026-12-02T11:30:10Z`, status 1. Log `/tmp/moq-nix-store/ci-handles-vm.log` SHA-256 `715642bb40c3ee070738566a67adadcc76379d6fd35191abd197fa3a80f085c8`.

The hash guard passed. `patch --fuzz=0` applied (`Hunk #1 succeeded at 23`). The build stopped in `run-virtiofsd-qemu` checkPhase: ruff 0.17.4 `ruff format --check` reported 2 files would be reformatted (the source and `build/lib` copy of the same line). It wants the star-args split across lines. Derivation `c52zyxjffgj0mvbihq82hbffbqv50k1j-run-virtiofsd-qemu-1.0.drv` failed. `zs2n08f5apih0g34939cqxv6qlyprdx3-vm-test-run-github-runner-vm.drv` was not executed. No QEMU guest, no privilege change, no second VM attempt.

Stopped here. The formatted ruff layout is not in the committed patch. A later run can replace the one inserted line with the four-line form ruff printed, still gated on `tag == "nix-store" and flag == "readonly"`, then repeat only this check.
