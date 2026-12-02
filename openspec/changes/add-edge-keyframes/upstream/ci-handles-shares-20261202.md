# Virtiofs shares for github-runner-vm, 2026-12-02

Read-only. No slot claim, no build, no argv change. Sources: copied nixpkgs `6dzkm9yxd1nli97pd5y0b7yq8yrlxmsg-nixpkgs-nix-store-inode-handles`, launcher output `vp3307wyzqqx79dqrniyc8zxiw1icz1h-run-virtiofsd-qemu-1.0`, log `ci-handles-vm-r2.log` SHA-256 `e326cc80268ce0f887ddaf6f753b5d701c9032197bf40c8c6b4af736b089a930`, virtiofsd tag `v1.14.0` `src/passthrough/mod.rs` and `src/main.rs`. Prior ruff log `715642bb…` was not modified.

## Launches

`qemu-vm.nix` starts one `run-virtiofsd-qemu` and passes every `virtualisation.sharedDirectories` entry as `tag:source:cache:readonly|writeback`. The fourth field is `--readonly` or `--writeback`. Cache is a separate `--cache=`. The installed launcher adds `--inode-file-handles=never` only when `tag == "nix-store"` and that field is `readonly`. Otherwise the CLI default applies. virtiofsd v1.14.0 `Opt` sets that default to `prefer` (`src/main.rs`). The library enum `InodeFileHandlesMode` defaults to `Never`; the CLI does not.

`useNixStoreImage` defaults false. `useHostCerts` defaults false. `writable` is `mkEnableOption`, so false unless set. The r2 log shows three virtiofsd processes per VM and QEMU refusing chardev `id=shared`. That matches the three entries below and not `certs`.

Evaluated for this test (five machines: guest, internet, other, router, startup). Each machine gets its own `TMPDIR` (`vm-state-<name>`, mode `0700`) and its own virtiofsd set. `SHARED_DIR` is one directory, `tmp_dir/shared-xchg`, mode `0700`, created by the test driver (`machine/__init__.py`).

| tag | source | mode | cache | handles after 0005 | host path | guest |
|---|---|---|---|---|---|---|
| `nix-store` | `builtins.storeDir` (`/nix/store`) | readonly (`--readonly`, guest mount `ro`) | `always` | `never` | host Nix store. Guest `/nix/store` is an overlay: lower `/nix/.ro-store`, upper `/nix/.rw-store` when `writableStore` is on (its default follows `mountHostNixStore`). Writes stay in the guest disk. | boot and store reads |
| `xchg` | `"$TMPDIR"/xchg` | writable (`--writeback`) | `auto` (option default) | CLI `prefer` | `mkdir -p` inside the machine state dir. Scratch for the VM lifetime. | `/tmp/xchg` |
| `shared` | `"${SHARED_DIR:-$TMPDIR/xchg}"` | writable (`--writeback`) | `auto` | CLI `prefer` | `shared-xchg`, mode `0700`, nix build user. Not the host source tree and not the store. | `/tmp/shared` |
| `certs` | `"$TMPDIR"/certs` | readonly | `auto` | not launched | only if `useHostCerts` | `/etc/ssl/certs` |

`xchg` is the qemu-vm exchange directory. `shared` is what `copy_from_host` and `copy_from_machine` use (`/tmp/shared`). `nix/runner/test.nix` does not call those. It runs guest commands over the shell. QEMU still opens every chardev before the monitor socket, so a dead `shared` virtiofsd fails the VM even when the test never copies a file.

The r2 log fits the table: two `can't apply the child capabilities` lines (the `prefer` shares) and one daemon that reaches `Waiting for vhost-user socket connection` / `Client connected` (the `never` nix-store share). The refused socket path ends in `/shared`.

## v1.14 identity

`PassthroughFs` (`src/passthrough/mod.rs`) keeps inode fds opened `O_PATH`. The same file says `O_PATH` fds cannot read or write; `open(2)` is the contract. When `inode_file_handles` is `Never`, `InodeData` stores those fds. Otherwise it stores a file handle and opens an fd only when needed, because a process has a maximum fd count. `try_lookup_implementation` always opens `O_PATH` during lookup, then says the handle is unnecessary when an `O_PATH` fd is kept for every inode. `Prefer` falls back to `O_PATH` only when the filesystem cannot do handles. It does not skip `DAC_READ_SEARCH`: `drop_capabilities` in `src/main.rs` inserts that capability whenever the mode is not `Never`, and `capng_apply` runs before any fallback.

An indexed inode's `O_PATH` fd names that inode, so a later rename or unlink of the directory entry does not retarget it. A file handle is the same identity without keeping the fd, and it is what `open_by_handle_at` reopens. That call is why the capability is required. This test does not migrate virtiofsd (CLI migration default is `find-paths`) and does not reopen handles after dropping fds. It needs the daemon to stay up and serve path lookups. It does not require persistent file handles.

Fd budget: `cache=always` on the nix-store share uses a 86400s timeout (`src/main.rs` `CachePolicy::Always`). `auto` on the scratch shares is 1s. `Never` therefore holds an `O_PATH` fd for each nix-store inode the guest still has indexed, for the life of the test. The scratch shares do not. The r2 log's hard nofile is 524288 after the 1000000 request failed. Five VMs indexing the system closure is the large case. Nothing in this test walks the whole store. Overflow is not shown.

## Decision

One local-runner change: pass `--inode-file-handles=never` for every share this launcher starts. Drop the `nix-store`/`readonly` condition. Do not add a tag list. `certs`, if a later config enables it, would hit the same `prefer` capset. No new capability, no seccomp change, no host mount change.

## Accepted source

Parent accepted the proposal above (`90f046d0`). The standalone inner patch and `0005` now insert `"--inode-file-handles=never"` after `f"--{flag}"` for every share this launcher starts. The `tag`/`flag` condition is gone. The hash guard is still `ec687673bed4d229c69f4faafbc2d184897ada61bd6598d23ec8704eacd6c1d3`. The pinned nixpkgs input is unchanged. No capability, seccomp, or mount change. This is local runner environment repair. It is not product acceptance and not an upstream nixpkgs change.

The table above is the r2 evaluated config, where only the readonly nix-store share had `never`. Readonly host store versus private scratch: `nix-store` is `builtins.storeDir`, guest mount read-only, with guest writes in the overlay upper. `xchg` and `shared` are mode `0700` directories for the VM lifetime, not the store and not the host source tree. None of these shares migrate virtiofsd (CLI default `find-paths`) or reopen handles after dropping fds. An `O_PATH` fd names the inode after rename or unlink of the directory entry. A file handle is that identity without holding the fd, which is why `prefer` requests `CAP_DAC_READ_SEARCH`. Fd cost: `cache=always` on nix-store keeps one `O_PATH` fd per indexed store inode for the test (86400s). Scratch shares use `cache=auto` (1s). The r2 hard nofile was 524288. Overflow is not shown.

`ci-handles-20261202.md` keeps the ruff one-line rejection (`715642bb…`). `ci-handles-vm-r2-20261202.md` keeps the per-tag `shared` refusal (`e326cc80…`) and the four-line ruff layout that passed (`a1db897b`). This note does not replace those.

Per-share gates are how `shared` and `xchg` are still on `prefer` after 0005. Another tag repeats that.

`CAP_DAC_READ_SEARCH` on the container would let `prefer` complete `capset` and use handles, which is the fd-saving path in `passthrough/mod.rs`. The reconstructed seccomp profile allows `open_by_handle_at` when that capability is present, for every process in the container. That is wider than this test, which does not need handles. It is still narrower than `--privileged` or `CAP_SYS_ADMIN`. Not the proposal.

## Finite future validation, not run

1. Build only `run-virtiofsd-qemu` from the patched nixpkgs and show the flag is unconditional.
2. One 30s startup under the reconstructed unprivileged container: three argv shapes (nix-store readonly `cache=always`, xchg writeback `cache=auto`, shared writeback `cache=auto`), each process alive and its socket accepting a connection.
3. One `github-runner-vm` check, deadline 1500s, same container config. Stop on the next failure.
