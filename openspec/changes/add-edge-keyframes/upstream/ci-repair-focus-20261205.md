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

Targeted `cargo nextest run -p moq-mux -- container::mkv::import_test::laced_opus_frames` passed, 1 of 1, 0.016s, on the r2 tree (`LACED_R2 0`), nextest profile `default`, after a one-minute compile. That is not the full-suite binary or the `ci` profile. The full r2 failure remains `FAIL [0.097s]` at `import_test.rs:1186:64` (`one frame per packet`), run `0b43b3d2-53f2-4cb4-81b1-a3be54c7bfad`, profile `ci`.

The 900s `BIND_STATUS 137` (`2026-12-05T23:19:40Z`, container `5be9b08e…`) is not a nextest module timeout. `/tmp/ci-repair-bind.sh` awaits `server.listen()` and never closes it. `ci-repair-bind.log` (`7fb1a559b134f859af5f7457f9df894c0957bd055c8c5ecc677fef069e9016af`) ends at `LISTEN [::1]:35341` after apt. `ci-repair-import-module.log` was never created. The original probe and that log stay as the failed record. No assertion was weakened.

## github-runner unshare

The derivation build phase is `unshare --map-root-user fakeroot systemd-repart`. The same flags in this container: `unshare(CLONE_NEWUSER) = -1 EPERM` and `unshare: unshare failed: Operation not permitted`. Seccomp and privileges were not changed. No parent decision to allow user namespaces.

## Still open

U1 and U2 stay open. Bead `mjolnir-rurh.12.1.1` stays open. Source review `review-8d11f8b9.md` accepts the 0006 test pin, the nixfmt change, and ordinary waiter completion. Full CI is still not accepted. The follow-up repro is `ci-repair-repro-20261205.md`. Future staging in `ci-allshare-full-host.sh` and `ci-allshare-run.sh` applies formatted 0005 and accepted 0006. Those scripts were not run.
