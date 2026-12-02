# github-runner-vm after corrected 0005, 2026-12-02

One check. No full CI. No privilege change. Slot `2026-12-02T11:34:48Z`–`2026-12-02T11:36:15Z`. Prior ruff log `/tmp/moq-nix-store/ci-handles-vm.log` still SHA-256 `715642bb40c3ee070738566a67adadcc76379d6fd35191abd197fa3a80f085c8`. This run wrote `/tmp/moq-nix-store/ci-handles-vm-r2.log` SHA-256 `e326cc80268ce0f887ddaf6f753b5d701c9032197bf40c8c6b4af736b089a930`. Nix store kept.

## Input

Clean checkout of `7bdae500f1eb97c392d0e56d9cc895c59fc0b6c5` at `/tmp/moq-vm-r2`, not the earlier `/tmp/moq-vm-handles` tree. `0003-narrow-modules-cer-overlay.patch` then corrected `0005-nix-store-inode-handles.patch` (`cf34161c`, ruff layout from `a1db897b`), both `--fuzz=0`. Staged tree `95f7538a2772f34b28b81f6c5defe01264b1a20e`. `flake.lock` SHA-256 `e70a738891cf3e5c3ddd4a44cee5abba8552ec14391aab8dc5dd826b14e012a9`.

Verified after apply:

| file | SHA-256 |
|---|---|
| `nix/aggregate-modules-cer.nix` | `3acaf4279fcc80a25a1254b6f0b6b146c1c64fadfd46b8916d70bb8edffef17e` |
| `nix/nixpkgs-inode-handles.nix` | `36146ae87b21538fb2e56cc877eccd340de5472e3c57daa977b32517891caa8f` |
| `nix/virtiofsd-nix-store-handles.patch` | `f37114aae91d408f3504054bbf51da4c8225b4ba622d7d4a89ecb9639996d967` |

The inner patch still adds `--inode-file-handles=never` only when `tag == "nix-store"` and `flag == "readonly"`. Sandbox, seccomp, cache, and the other arguments are unchanged. Flake imports `"${nixpkgsHandles}"`.

## Container

`8be38a7ce8c119a65e7437571bb02b58bfb5bd186b4162bf2af8ff06bcc69941`, name `moq-handles-vm-r2`, removed after the run. Image `sha256:562111b88caa79c71391c0c4d3c2114a7d5c35915c20561fd893cb1e07929e6b`. `Privileged=false`, `CapAdd=null`, `NanoCpus=2000000000`, memory and swap `8589934592`, `/dev/kvm`, DNS `1.1.1.1`, same seccomp file SHA-256 `b14b3e4eaeff6c9f538b32a047a6b1e1548ae5eb24962b83474ab5b6aae76d86`. Deadline 1500s. Window `2026-12-02T11:35:08Z`–`2026-12-02T11:35:29Z`, status 1. Nix 2.31.2.

## Derivations

| drv | result |
|---|---|
| `4qpd304arngnlv3znhf740khnxkrd5yd-nixpkgs-nix-store-inode-handles.drv` | built, output `6dzkm9yxd1nli97pd5y0b7yq8yrlxmsg-nixpkgs-nix-store-inode-handles`. Hash guard passed. Hunk applied at line 23. |
| `88wh8a86gz581bgwnygx2w2qfy6pbcvm-run-virtiofsd-qemu-1.0.drv` | built, output `vp3307wyzqqx79dqrniyc8zxiw1icz1h-run-virtiofsd-qemu-1.0`. ruff 0.17.4: `2 files already formatted`. ty and ruff check passed. Installed `__init__.py` has the four-line `never` insert gated on nix-store plus readonly, then the original `--sandbox=none`, `--seccomp=none`, and `--cache={cache}`. |
| `s6zj740742gyxxg6m9lyvrddxh0j90md-vm-test-run-github-runner-vm.drv` | executed, failed. Output `782cx7ilr3m8ynaaivkjsgnpsn2xsdkz-vm-test-run-github-runner-vm` was not produced. |

## Stop

Each VM starts more than one virtiofsd. One process logs `can't apply the child capabilities`. Another logs `Waiting for vhost-user socket connection...` and `Client connected`. QEMU then exits before the monitor socket. The refused path is the chardev `id=shared`, for example `vm-state-internet/.../shared`, not the nix-store socket. `shared` is a writable share, so the gate does not add `--inode-file-handles=never` and that daemon still requests `CAP_DAC_READ_SEARCH`. Same pattern on guest, router, other, and startup. Stopped. No second run and no argv change for other tags.
