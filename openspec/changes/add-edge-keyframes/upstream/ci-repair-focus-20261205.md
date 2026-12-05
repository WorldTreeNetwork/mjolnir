# Focused CI repair, 2026-12-05

Slot claimed `held 2026-12-05T22:57:34Z ci-repair` and released `2026-12-05T23:21:16Z`. No full `just ci --all`. r1 log `f91fba64…` and r2 log `b6c3bc08…` were still the copies already hashed locally. Recipe time remains 3058s, exit 1. The waiter status timestamp `2026-12-04T02:18:42Z` is the deadline delay, not the recipe clock.

## Waiter

`deadline_keep_waiting` stops unless `State.Running` is `true`. An exited container still exists, so a bare `docker inspect` success is not "running". `ci-deadline-guard-test.sh` passed that case.

## flake.nix format

Pinned devshell `nixfmt` is 1.5.0. It rewrapped the 0005 one-liner. `NIXFMT_CHECK 0` on the restaged tree (index `1a22b1d8014021115ca350223147db3f91e4b53b`). No lock bump.

## Worklet

Uninstrumented `bun test js/common/worklet.test.ts` failed on the r2 tree (`127.0.0.1:45957`) and on base `d49d055e` (`127.0.0.1:35837`). While the server was up, `address()` was `{"address":"::1","family":"IPv6","port":35341}` and `resolvedUrls.local` was `http://localhost:35341/app/`. `ss` showed `LISTEN [::1]:35341`. This container resolves `localhost` to `127.0.0.1`, so the fetch misses the socket.

Pinning the test server to `host: "127.0.0.1"` (`0006-worklet-bind-ipv4.patch`) made that file pass: both tests `(pass)`, `WORKLET_GREEN 0`. The r2 tree copy was restored. Not a full JS run. Needs source review before it is part of a full CI tree.

## laced_opus_frames

Targeted `cargo nextest run -p moq-mux -- container::mkv::import_test::laced_opus_frames` passed, 1 of 1, 0.016s, on the r2 tree (`LACED_R2 0`). The full-suite failure is not reproduced by the single test. The wider `import_test` module run was killed by this session's 900s deadline (`BIND_STATUS 137`) before a summary. No assertion was weakened.

## github-runner unshare

The derivation build phase is `unshare --map-root-user fakeroot systemd-repart`. The same flags in this container: `unshare(CLONE_NEWUSER) = -1 EPERM` and `unshare: unshare failed: Operation not permitted`. Seccomp and privileges were not changed. No parent decision to allow user namespaces.

## Still open

U1 and U2 stay open. Bead `mjolnir-rurh.12.1.1` stays open. Next failures if a full run is granted after review: the worklet pin is unreviewed, `laced_opus_frames` can still fail only inside the full nextest run, and `check flake` still needs `CLONE_NEWUSER` which this container does not have.
