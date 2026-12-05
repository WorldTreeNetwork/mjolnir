# Disposable unshare profile, 2026-12-05

Parent chose option 1 for `3675038a`: one exact-argument allow, disposable CI profile only. The original profile is unchanged, SHA-256 `b14b3e4eaeff6c9f538b32a047a6b1e1548ae5eb24962b83474ab5b6aae76d86`. The derived file is `seccomp-docker29.9.2-iouring-unshare-newuser.json`, SHA-256 `4b871d98dae1297d008141b2fd07e777e29122bd9e3fc022be587dbf5e89df93`. It appends one rule: syscall `unshare`, `SCMP_ACT_ALLOW`, argument 0 `SCMP_CMP_EQ` `268435456` (`CLONE_NEWUSER`). No capability, no clone, clone3, mount, or setns change. `seccomp-unshare-newuser-predicate.py` prints `PREDICATE_OK`. Flag combinations other than that exact value stay on the default EPERM in the predicate. They were not launched.

This profile is not wired into the full-CI launcher or any product path. Containers that used it kept 2 CPUs, 8G memory, `/dev/kvm`, the nix-store mount, privileged false, CapAdd and CapDrop empty. User-namespace creation is the exposure that rule adds, on the shared Framework kernel.

## Rust, before any rebuild

Direct libtest, not nextest. Binary `moq_mux-dd2303be898df43e`, SHA-256 `10880f6cd9d863578a30ffc8e96aa28cc9b2d0d6de9808da57d0a9823f30b93b`. Cwd `/nix/allshare-full-r2-src`. Env `KIO_DENY_HOST_TIMERS=1` and `RUST_BACKTRACE=1`. Soft memlock was raised to the hard limit (`unlimited`), which is what `sh/rs/nextest.sh` does outside GitHub-hosted runners. `NEXTEST_TEST_THREADS=4` was exported and not read by libtest. Libtest used `--test-threads=1`. Clippy was not involved at runtime.

Exact, 30s: pass, 0.02s. Module `import_test`, 120s: 61 passed, 0.37s. The assertion was not changed. Log `/tmp/moq-nix-store/ci-unshare-newuser.log`, SHA-256 `fe113ba83a358d38829c636c27d1c21e9b1de8e784290d6026b71a2e7f15715c`.

`read_frame` returns `None` when the consumer's reader is already ended or the track finishes with no frame (`container/consumer.rs`). The panic text `one frame per packet` is that `expect` on `None`, so the full-suite failure was EOF rather than a bad payload. This test builds one in-memory WebM per lacing and grouped pair, decodes it in 11-byte chunks, finishes the import, then subscribes. With this binary, that subscribe still sees one frame per packet under the runtime env above, including when the other `import_test` functions run first in the same process. The remaining difference from run `0b43b3d2` is nextest itself: profile `ci`, many binaries at once, and the wrapper. That was not replayed here. No further repeats.

## unshare, then the image

Same container as the Rust run, inspect retained. Kernel `7.3.6-arch1-2`. CapEff `00000000a80425fb` (no `CAP_SYS_ADMIN`). Seccomp mode 2, one filter. uid map `0 0 4294967295`. `unshare --map-root-user true` exited 0 within 10s. The loaded profile hash inside the container matched `4b871d98…`.

`patch --fuzz=0` of 0006 failed because `server:` is on line 79 in this tree, not line 76. The image derivation does not input that TypeScript file. The recorded failure is still `/nix/store/gbcawvgg3plnmnqsbwnkjhvwa28bagr8-github-runner.drv`, whose build phase is `unshare --map-root-user fakeroot systemd-repart`.

The first realise stopped in the Nix client: `build-users-group` `nixbld` does not exist. The builder did not start. The next container wrote the same empty `build-users-group` the earlier CI containers use and realised that drv. `systemd-repart` completed. Output `/nix/store/q5yr80jcs44675sw00bm78162c5ynqfx-github-runner`. `IMAGE_BUILD_STATUS 0` at `2026-12-05T23:42:01Z`. Log SHA-256 `0e52309784aa3470ffee3725f15d7f8760e1608425f1170ce2304eca2eeb4523`. No privilege was added after that. The VM test and `just ci` were not run.

Slot released `2026-12-05T23:42:09Z` status 0. Full CI still waits on review of this profile and of the unresolved `laced_opus_frames` nextest failure.
