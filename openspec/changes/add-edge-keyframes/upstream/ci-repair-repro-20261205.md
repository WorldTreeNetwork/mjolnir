# Focused repro, 2026-12-05

Slot claimed and released the same minute. Marker `/tmp/mj132-slot-held` is absent. Receipt `/tmp/mj132-slot-released-repair` is `released 2026-12-05T23:31:49Z 0`. Container `moq-ci-repro-20261205` ran and was removed. No `just ci`. The assertion at `import_test.rs:1186` was not changed.

## 900s record

Corrected in `ci-repair-focus-20261205.md`. The original probe script and `ci-repair-bind.log` (`7fb1a559…`) stay. A separate Bun listen printed `{"address":"::1","family":"IPv6","port":37593}` and `BIND_CLOSE_FINALLY 1985`, then `BUN_CLOSE_STATUS 0`. That listener is not the original hung probe.

## Nextest reuse was not available

`cargo-nextest` 0.9.149 at `/nix/store/5r564j0gm714kpys6g5rk2hd0wvdl9ya-cargo-nextest-0.9.149/bin/cargo-nextest`, SHA-256 `a25ab719a83962fc4196c97866404a3cc808aa5c8745202f479843d1ab285e23`. Help lists `--archive-file` and `--binaries-metadata`. No archive and no binaries-metadata JSON from run `0b43b3d2-53f2-4cb4-81b1-a3be54c7bfad` were retained. Producing either one calls cargo. That path was not used. The runs below are direct libtest. They are not profile `ci`.

Profile `ci` in the tree sets `slow-timeout` 60s, `retries = 0`, and `failure-output = immediate-final`. It does not set `test-threads`. `sh/local.sh` defaults `NEXTEST_TEST_THREADS` to 4 when unset. `sh/rs/nextest.sh` adds `--no-fail-fast` only when `NEXTEST_NO_FAIL_FAST` is set, then raises the soft memlock to the hard limit and execs `local.sh`. The full r2 command also set `KIO_DENY_HOST_TIMERS=1`, `CARGO_BUILD_WARNINGS=deny`, and the clippy-driver wrapper. None of those were set for the libtest controls.

## Binaries

Cwd `/nix/allshare-full-r2-src`. Lock `e70a738891cf3e5c3ddd4a44cee5abba8552ec14391aab8dc5dd826b14e012a9`. `import_test.rs` SHA-256 `d73aaed3ca1e895262d3462ccc94e6e54f7c52c25d0c60635f495e9438c8a1bb`.

| binary | sha256 | bytes | mtime |
|---|---|---|---|
| `moq_mux-dd2303be898df43e` (full-CI era) | `10880f6cd9d863578a30ffc8e96aa28cc9b2d0d6de9808da57d0a9823f30b93b` | 258153608 | 2026-12-04 00:58:53Z |
| `moq_mux-632b51e8f95998fe` (later isolated build) | `a896b3180284954794ba45b170fcd0d9c12df47eeef5829de96416286a06ebb8` | 253668208 | 2026-12-05 23:03:36Z |

`file` and `readelf` were not in the image. Dep-info for the old binary starts at `clippy.toml` plus `rs/moq-mux/src/lib.rs`. The new dep-info starts at `lib.rs` and does not list `clippy.toml`. That is a real build difference. Features were not otherwise recorded; no `rustc -v` cmdline was retained beside the binaries.

## Results, labelled direct libtest

Old exact, 30s, `--test-threads=1`: `ok`, 1 passed, 2282 filtered, 0.01s. Status 0.

New exact, same argv: `ok`, 0.01s. Status 0.

Old did not reproduce, so one serial control on that same binary, filter `container::mkv::import_test`, `--test-threads=1`, 120s: `ok`, 61 passed, 2222 filtered, 0.30s. Status 0.

The full-suite panic is unresolved. No second full run.

## Namespace metadata for this container

Kernel `7.3.6-arch1-2`. `Privileged` false. `CapAdd` and `CapDrop` null. `Seccomp` mode 2, one filter. `NoNewPrivs` 0. `CapEff` `00000000a80425fb` (no `CAP_SYS_ADMIN`). uid/gid map `0 0 4294967295`. Inside the mount, `kernel.unprivileged_userns_clone = 1`, `user.max_user_namespaces = 124803`, AppArmor sysctl absent. `/sys/kernel/security/lsm` did not read inside the container. Docker inspect of this container embeds the same seccomp document: `unshare` is `SCMP_ACT_ALLOW` only with `CAP_SYS_ADMIN`, default errno 1. Inspect file SHA-256 `4cc711cc4950267a83dc72dbdedbfa0f8eed254d78b7360d6b27678c3a120d01`.

`timeout 10 strace -f -e trace=unshare unshare --map-root-user true` recorded `unshare(CLONE_NEWUSER) = -1 EPERM`. Privileges were not changed. strace 6.8 was installed in the container for that one command.

Missing receipts: inspect of the removed focus container and of full-CI container `010add9c…`. `journalctl -k` for `2026-12-05 22:50Z` through `23:22Z` printed no entries. This probe shows the loaded filter plus a thread without `CAP_SYS_ADMIN` is sufficient for this EPERM. It does not by itself prove the removed full-CI process had no second restriction.

## Boundary for a parent decision

Do not edit the profile in this lane. The concrete choice is one of:

1. A seccomp rule that allows syscall `unshare` only when argument 0 equals `CLONE_NEWUSER` (`0x10000000`), on this shared Framework kernel, with the existing CPU, memory, and mount limits kept.
2. Run the `github-runner` `systemd-repart` build in an isolated VM whose guest kernel holds that user-namespace exposure, after checking that VM's mounts and devices.

Neither is authorization to drop the filter or to grant `CAP_SYS_ADMIN`. Downstream fakeroot and repart can still fail after `unshare` succeeds.

Log SHA-256 `24dec081c48741487f15ee54b991d4cf54f0ef854d28959eafafa798ab51361e`.
