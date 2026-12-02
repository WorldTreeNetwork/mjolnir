# Bounded CI validation 2026-12-02

Diagnostic evidence for mjolnir-rurh.12.1.1. Not an approved fix, not full `just ci --all`, and not a claim that the retained nixpkgs base derivation was executed.

Slot claimed `2026-12-02T10:53:26Z` at `/tmp/mj132-slot-held` after `/tmp/mjC2-slot-taken` was absent and no `moq-ci` container was running. Released `2026-12-02T11:03:52Z` to `/tmp/mj132-slot-released`. The exited container was removed. `/tmp/moq-nix-store` was kept.

## Gates before the VM build

Standalone `nix/aggregate-modules-cer.nix` is byte-identical to the new-file body of `0003-narrow-modules-cer-overlay.patch` (1054 bytes).

Pinned nixpkgs `9996594bd38077de6a018ec17453ba3d99182787` (`/nix/store/yybxs0zhrxq9qi496m0p1pk4iaalva1q-source`), Nix 2.31.2, `nix eval --raw`. Positive evaluated postBuild: the bare aggregator contains the four-space/six-space `cp --remove-destination` fragment, the overlaid postBuild contains `mktemp ./modules.cer.moq-XXXXXX`, and `remove-destination` is absent. Negative cases zero, indent, command, and duplicate each make `tryEval` return `false`.

Certificate fixtures (regular, symlink, hardlink), host bash on Framework: copied bytes equal input plus external `.ko.cer` append, and the input certificate's sha256, mode 444, and inode stay unchanged. The output is a regular file.

Checker deltas, not overlay deltas:

- `ci-cer-fixtures.sh` compares the output file to an expected file. A command substitution had stripped the trailing newline and failed a correct copy.
- `ci-eval-overlay.sh` reads `nix eval --raw` text. `nix-instantiate --eval` prints Nix escapes, so the first fragment check was a false negative. `builtins.toFile` did not materialize under the default eval store.

## VM experiment

Declared deadline 1500 seconds from container start. Host killer pid recorded. The container exited on its own both times; the deadline kill did not fire.

First start `2026-12-02T10:59:15Z` exited at 10s, status 1. Nix flakes omit untracked files, and `git apply` left `nix/aggregate-modules-cer.nix` untracked, so evaluation reported that path missing. Mechanical delta: `git add` that file in disposable `/tmp/moq-vm-overlay` only.

Second start `2026-12-02T11:01:47Z`, exit `2026-12-02T11:02:46Z`, status 1. Inputs: disposable copy of port `7bdae500f1eb97c392d0e56d9cc895c59fc0b6c5` tree `7e3712eca9000316576381f2141dfbd217f8007e` plus patch 0003, staged overlay file. Command: `nix build --accept-flake-config --no-link -L .#checks.x86_64-linux.github-runner-vm`. Log: `/tmp/moq-nix-store/ci-vm-overlay.log` on Framework.

The overlaid aggregator built. Derivation `/nix/store/3dhjjvmfkbxwl27l1pwl1yh7r4xc2338-linux-6.18.64-modules.drv` produced `/nix/store/3f49s950hnn1x824mnh5hwf5jxcln3gs-linux-6.18.64-modules`. The log has no `modules.cer` same-file `cp` error. The shrunk modules derivation then copied modules out of that output. The retained base derivation was not run. The previous failing derivation `qy7jbf61jm4758zldy1297zn3lsvv7hf-linux-6.18.64-modules` was not this build.

The check then failed in the NixOS VM harness, before a guest boot:

```
/nix/store/0z0ap5zbgxn7122gvckvhnz68j6p6gmk-vm-test-run-github-runner-vm.drv
virtiofsd: can't apply the child capabilities: failed to sync capabilities with the kernel
qemu-system-x86_64: Failed to connect to '.../nix-store': Connection refused
builder failed with exit code 1
```

`ci-r4.log` stopped at the same-file `cp` and has no virtiofsd line, so this harness failure was not reached there. This run did not retry with extra container privileges.

## Worklet

Bun on `PATH` for these commands was `/home/dorje/.local/share/vite-plus/package_manager/bun/1.4.4/bun/bin/bun`, version `1.4.4` (`38afee6c8`). The Nix store bun `0gk371kgjyv7s0az07hxjrl8g9k0pf3m-bun-1.4.4` does not start on the host: its dynamic linker is under `/nix/store`, and the host has no `/nix`. No `server.host` override.

`worklet-prepare.py` on base `d49d055e` / `cb40f4dc` and port `7bdae500` / `7e3712ec`, lock hashes unchanged, `bun install --frozen-lockfile --ignore-scripts`, status 0. Install log sha256 base `3200059a232b4c6d9b3eb4757f4568c75afe4551aeb2052c8e1d344fba93c727`, port `aceffd627054f7d912de416c76531c3c28910e714dbc59c6ef90d670d608d3d4`. Resolved Vite 8.3.8, direct rolldown 1.3.2, Vite-internal rolldown 1.2.19.

`0004` hunk 2 was header `@@ -87,9 +88,29 @@` while the body is 11 old lines and 31 new lines, so `patch --fuzz=0` failed hunk 2. Delta: header only, now `@@ -87,11 +88,31 @@`. No change to the instrument statements.

After that, four runs in `/tmp/ci-eval/worklet-logs-20261202T1110Z` all status 0 within the 60s limit. Controls pass on base and port. Instrumented listen address is `::1`, `resolvedUrls.local` is `http://localhost:<port>/app/`, the first fetch returns 404, and DNS logged after that fetch is `::1` and `127.0.0.1`. `ECONNREFUSED` did not reproduce. An instrumented pass is not a repair.

## Not done

No unchanged full CI. No nixpkgs bump, no `flake.lock` change, no waiver, no upstream publication, no product pin, no deploy. Bead stays open. Combined Rust context stays unchecked.
