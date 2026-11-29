# Upstream CI log (local preparation)

Base: `moq-dev/moq` `d49d055e53bebfd6a374ea6696f5e015d287c405` (`test(interop): the open-GOP fixture's leading pictures ride at their group's newest time (#9858)`).

Prior scratch export, kept as evidence and superseded as the patch file: `99adf8e9637792d7d875064aa86483970e7363bc`. Its patch SHA-256 was `5d8fba2d136f8ee43b9bbd2607daf9c052e05f2c463472c1bfae44d1736cd83b`. Review `b41954d2` sent that port back.

Review `33b501e` / `review-084baf70.md` sent `7da85d0` back for one missed wake. That export stays as evidence: tree `4b626b09f5865003b7b701e8498f011b83359300`, patch SHA-256 `ebdce79ff9d83e9b5d16e989783004a7e15563e5f1b43e0923d44882d6e4796c`, linear `63050d9`.

Review `020ba24c` / `review-c8357890.md` accepted the runtime in `e80370a9` and sent back the regression only. That export stays as evidence: tree `c21714309e2a38c247909cd2c28e683b910474ea`, patch SHA-256 `60c2eaa1392e92b0dc286e90d7800ef889b24c658fb43acfd1512625ed0b63c6`, linear `405062da`, Mjolnir `c8357890`. Its pause was before the answered-set check, so the same test also passed the old late-construction watcher.

Current export: tree `2033974d06b1e6f91beb650c1b6fe8284ea31e93`. Linear scratch `63466e51011caf7ec66b133be700e072b4579454` on `405062da`. The patch is one commit on the named base, `8365537e9a97ba6e7ed92d24d047e83980cc242c` (same tree, parent `d49d055e`). Patch SHA-256 `8475ccfab38f9e728e33c8e7ab19f24a23d8146ac8bba829204abb4416ee0fc3`. A private index apply reproduced that tree; reverse restored base tree `cb40f4dcfb637a59b6ac724769f4425d29949e82`.

The answer wait still constructs `notified()` before it reads the answered set. The regression now pauses only after that check returns false and before `select`, then writes the answering group and broadcasts. Same test on a scratch late-construction watcher: `join_notes` stayed 1 (`left: 1 right: 2`) in `/tmp/missedwake-red.txt`. Restored watcher: that test passed, then the lib suite was 136 passed, 0 failed.

Host for the crate tests: this Mac, rustc 1.96.0, `CARGO_TARGET_DIR=/tmp/moq-target`. Date: 2026-11-28.

## Prescribed gate

`just ci` is `CI_STRICT=1 NEXTEST_PROFILE=ci sh/dispatch.sh ci "$BASE"`. On Framework (`dorje@100.121.90.25`, hostname Framework5070, tree `/tmp/moq-ci-7da85d0` at `63050d9`, tree `4b626b09`, `CARGO_TARGET_DIR=/tmp/moq-ci-target`) the prescribed command exited 1 before any compile:

```
error: run inside the Nix dev shell ('nix develop' or direnv) so tools match CI
       or set ALLOW_HOST_TOOLCHAIN=1 to use the host toolchain anyway
error: recipe `ci` failed on line 121 with exit code 1
```

Log: `/tmp/just-ci-7da85d0-exact.log` on that machine. No Nix install was started. The earlier exact run on `/tmp/moq-ci-99adf8e` had already failed the same way and left no compile running.

The script's host path, `ALLOW_HOST_TOOLCHAIN=1` with the same `CI_STRICT=1 NEXTEST_PROFILE=ci sh/dispatch.sh ci`, also exited 1. rustup tried to fetch toolchain `1.98.1` (`rust-toolchain.toml`) and DNS for `static.rust-lang.org` failed. Installed toolchains there are stable, 1.93.0, 1.95.0, 1.96.0, 1.99.1, and esp. No crate was compiled. Log: `/tmp/just-ci-7da85d0-host.log`.

```
changed: base origin/main
info: syncing channel updates for 1.98.1-x86_64-unknown-linux-gnu
error: could not download file from 'https://static.rust-lang.org/dist/channel-rust-1.98.1.toml.sha256'
dns error: failed to lookup address information: Temporary failure in name resolution
jq: error (at <stdin>:0): Cannot iterate over null (null)
error: found no rs/ crates under the CARLA bridge
```

U1 stays open. This is not a landing-worker pass and not a `ci-select` waiver.

## Isolated Nix run of `8365537e` (2026-11-28)

Container `d97b68f1bc25317a4c9947129d6eb7f2d601e07c127f229a9b8809f25c2e4fac`, name `moq-ci-8365537e`. `docker wait` returned exit 1. Status `exited 1`. Whole run 687 wall seconds. Log `/tmp/moq-nix-store/ci-r3.log` (22627 lines). Earlier logs `ci-first-8365537e.log` and `ci.log` were kept. Flags: `--cpus=2 --memory=8g --memory-swap=8g --blkio-weight=100 --dns 1.1.1.1 --device /dev/kvm`, seccomp file `upstream/seccomp-docker29.9.2-iouring.json` (moby profiles seccomp v0.2.4 SHA-256 `785b2429264afba4d594320337cb17f144f3c7d51585f9805eef72e28f4f9334`, plus one `SCMP_ACT_ALLOW` group for `io_uring_setup`, `io_uring_enter`, `io_uring_register`). Same CA-fixed Nix env. No `--privileged`. Recipe line: `error: recipe ci failed on line 121 with exit code 1`.

Failed stages:

- `ci: check cargo_nix` in 9s. `nix/Cargo.nix is stale for Cargo.lock and the manifests; run just rs cargo-nix`.
- `ci: test rs` in 47s. nextest fail-fast. First failure `moq-cli::bin/moq publish::tests::ts_passthrough_crosses_a_relay_through_a_flagged_jump` at `rs/moq-cli/src/publish.rs:2094`: `moq-lite-06: both copies crossed`. Summary at that point: 1792 passed, 1 failed, 171 skipped, 12350 not run. The io_uring test did not run, so this log does not show whether the added syscalls are enough.
- `ci: check flake` in 189s. NixOS VM test build died on `linux-6.18.64-modules`: `cp: '.../modules.cer' and 'modules.cer' are the same file`, builder exit 1, then the github-runner and internet/other/router/startup VM drvs could not build. This is not the earlier missing `/dev/kvm` message.
- `ci: test js` in 132s. Same worklet test: `(fail) the dev server serves hosted worklets where builds emit them` [391.25ms], `connect ECONNREFUSED 127.0.0.1:38291` at `afterConnect (node:net:2001:39)`. The sibling test in that file passed. Not run on base `d49d055e` in this image, so it is not classified as preexisting.

`ci: check cpp` passed (43s). `ci: check rs` passed (93s). U1 stays open.

## Narrow controls (2026-11-29)

Container `moq-ci-narrow` exited 0 on its own. It is not running. `moq-ci-8365537e` is also exited. `docker ps --filter name=moq-ci` prints no running container. No owned CI is active. Framework load at release was `1.70, 4.64, 7.15`. Shared Brave was not changed. Log `/tmp/moq-nix-store/ci-narrow.log`. Same image, Nix store, CA env, `--cpus=2`, `--device /dev/kvm`, and the same seccomp file as the third full run.

Versions from that shell: rustc `1.98.1 (48a229cea 2026-09-01)`, cargo `1.98.1 (797e8a9bc 2026-08-05)`, bun `1.4.4 (38afee6c8)`, Nix `2.31.2`. Port tree `63466e51` / `2033974d` (same tree as export `8365537e`). Base `d49d055e` / `cb40f4dc`. `git` is not on the devshell PATH, so the script's `EXIT:` lines are all `127` and are not the test status. The nextest summary lines are the status.

| check | port | base | class |
| --- | --- | --- | --- |
| `bun --no-env-file test js/common/worklet.test.ts` | fail, `ECONNREFUSED 127.0.0.1:40543`, sibling test passed, 44.53 ms | invalid: `Cannot find package 'vite'` (base copy had no `node_modules`) | reproduced on the port tree; not classified preexisting |
| `moq-cli` `publish::tests::ts_passthrough_crosses_a_relay_through_a_flagged_jump`, nextest profile `ci`, one test | PASS 0.521s | PASS 0.630s | not reproduced in isolation on either tree |
| `moq-relay` `uring::tests::a_group_stopped_before_serving_joins` | PASS 0.062s | PASS 0.063s | seccomp allow is sufficient; full CI never reached this test |
| `nix/Cargo.nix` | not regenerated this pass | n/a | port-caused: only manifest change is `rs/moq-webrtc/Cargo.toml` adding `features = ["async"]` on `moq-net`. `Cargo.lock` and `flake.lock` are unchanged. `sh/rs/cargo-nix.sh --check` regenerates from manifests, so this feature makes the committed plan stale. Regeneration not run while 8PC wants the host |
| flake `modules.cer` | not re-run | not run | same `flake.lock` as base. Failure text is nixpkgs `linux-6.18.64-modules` `cp` of `modules.cer` onto itself. Not proven preexisting until that drv is built from the base tree |

Whole `just ci --all` remains exit 1. Isolated passes do not erase that full-run failure. No fourth full run has been started.

## Prepared, not executed (Framework exclusive for 8PC)

`nix/Cargo.nix` was not regenerated. The export commit stays `8365537e`, tree `2033974d`, patch SHA-256 `8475ccfab38f9e728e33c8e7ab19f24a23d8146ac8bba829204abb4416ee0fc3`. This Mac has no Nix and about 2.4 GiB free, so a new store was not created. `regen-cargo-nix.sh` refuses unless `RUN_REGEN=1`, then runs `nix develop --accept-flake-config --command just rs cargo-nix` in the scratch. That is the prescribed generator. It does not change runtime code and does not push.

`ci-status-test.sh` passed locally: a failing command records `BAD_STATUS=1`, a missing command records `MISSING_STATUS=127`, and the report continues. io_uring stays accepted.

## Regen and r4 (2026-11-29)

`just rs cargo-nix` in the scratch added one line to `nix/Cargo.nix`: `moq-net` `features = [ "async" ]`. Scratch commit `7bdae500f1eb97c392d0e56d9cc895c59fc0b6c5`, tree `7e3712eca9000316576381f2141dfbd217f8007e`, parent `63466e51`. Patch SHA-256 `1241e66c3eed3f4b8ff14e2d3ac7c512c725471a65ae76799aeabbc217905268`. The previous export `8365537e` / tree `2033974d` / patch `8475ccfa…` is kept. Not pushed upstream.

JS control on that tree and a real `d49d055e` checkout (not a worktree). Same `bun.lock` SHA-256 `89dd8ff5177a200e2165f16ee45814c0d03e2bdfeb2648e65f8255b5d4f82061`. Both `bun install --frozen-lockfile` status 0. Vite resolved inside each copy (`…/node_modules/vite/dist/node/index.js`). Both runs of `js/common/worklet.test.ts` failed `connect ECONNREFUSED 127.0.0.1` (`afterConnect`). Port and base. That failure is preexisting. Status file `/tmp/moq-nix-store/ci-narrow-status.txt`.

Full `just ci --all` container `moq-ci-8365537e` on tree `7e3712ec`, preflight git `2.56.0` from the devshell, rustc `1.98.1`, bun `1.4.4`. `docker wait` exit 1. Whole run 3899s. Log `/tmp/moq-nix-store/ci-r4.log`. `check cargo_nix` passed in 14s. Failures: `test js` (the same worklet connect), `test rs` `moq-mux container::mkv::import_test::laced_opus_frames` panic `one frame per packet` at `import_test.rs:1186` after 4447 passed (fail-fast; that file is not in the port diff), `check flake` again `modules.cer` copied onto itself in nixpkgs `linux-6.18.64-modules`. U1 stays open. No owned container is running. The Framework slot is released.

## Classification held during the 8PC window

JS control, second run, real base checkout `/tmp/moq-base-d49-clone` at `d49d055e` / `cb40f4dc`. Port `/tmp/moq-ci-8365537e` at `7bdae500` / `7e3712ec`. bun `1.4.4 (38afee6c8)`. Same lock `89dd8ff5177a200e2165f16ee45814c0d03e2bdfeb2648e65f8255b5d4f82061`. Install status 0 both. Vite `/nix/work/port/node_modules/vite/dist/node/index.js` and `/nix/work/base/node_modules/vite/dist/node/index.js`.

Port `js/common/worklet.test.ts`: pass on the lazy-blob test, fail `the dev server serves hosted worklets where builds emit them` in 54.84 ms, `ECONNREFUSED 127.0.0.1:33723`, `afterConnect (node:net:2001:39)`, `WORKLET_PORT_STATUS=1`. Base: same test names, fail in 53.48 ms, `ECONNREFUSED 127.0.0.1:36963`, `WORKLET_BASE_STATUS=1`. Preexisting.

`0002-regen-cargo-nix.patch` applied on `63466e51` (tree `2033974d`) and reversed. The only change is `nix/Cargo.nix` `features = [ "async" ]` on `moq-net`. Tree returned to `2033974d`. Runtime files unchanged. `check cargo_nix` on `7bdae500` passed. Not an upstream push.

## Targeted controls after the 8PC window (2026-11-29)

rustc `1.98.1 (48a229cea 2026-09-01)`. Port `7bdae500` / `7e3712ec`. Base `d49d055e` / `cb40f4dc`. `flake.lock` SHA-256 `e70a738891cf3e5c3ddd4a44cee5abba8552ec14391aab8dc5dd826b14e012a9` on both.

`laced_opus_frames`, nextest profile `ci`, one test, separate target dirs. Port PASS 0.019s (`OPUS_PORT_STATUS=0`). Base PASS 0.014s (`OPUS_BASE_STATUS=0`). Log `/tmp/moq-nix-store/ci-targets.log`. The full-run panic `one frame per packet` did not reproduce in isolation on either tree. It is not a port-only failure. The r4 fail-fast result is not erased.

`nix build --no-link --dry-run .#checks.x86_64-linux.github-runner-vm` status 0 on both. Both print the same `linux-6.18.64-modules` derivation `qy7jbf61jm4758zldy1297zn3lsvv7hf` and the same test drv `6xq9dkmy5mgh5gfzc0i2lw1y0d8d8gws-vm-test-run-github-runner-vm`. The `modules.cer` copy failure is that shared nixpkgs derivation. The kernel was not rebuilt and not patched.

No further full `just ci`. It would still fail the preexisting worklet test and this same flake derivation. U1 stays open. No owned container left running.

`just ci-select` on the earlier scratch tree:

```
sh/dispatch.sh ci "$BASE" --query
changed: base origin/main
needed=true
rust=true
```

U1 stays open until that prescribed run exists.

## Host-strict run on `8365537e` (2026-11-28)

Private toolchain, not the default and not a system install. Component `install.sh --prefix=/tmp/rust-1.98.1-root --disable-ldconfig` for rustc, cargo, rust-std, rustfmt, and clippy. `rustup toolchain link 1.98.1-x86_64-unknown-linux-gnu` rejected that official-looking name (`invalid custom toolchain name`). A symlink `~/.rustup/toolchains/1.98.1-x86_64-unknown-linux-gnu` → `/tmp/rust-1.98.1-root` makes `rustup toolchain list` show it. `rustup default` stayed `stable-x86_64-unknown-linux-gnu`. Calling `rustc` through rustup in the tree still tried to download `channel-rust-1.98.1.toml.sha256` and DNS failed, so the run put `/tmp/rust-1.98.1-root/bin` first on `PATH`.

```
HEAD=63466e51011caf7ec66b133be700e072b4579454
TREE=2033974d06b1e6f91beb650c1b6fe8284ea31e93
rustc 1.98.1 (48a229cea 2026-09-01)
cargo 1.98.1 (797e8a9bc 2026-08-05)
which rustc=/tmp/rust-1.98.1-root/bin/rustc
```

Command, in `/tmp/moq-ci-8365537e`, `CARGO_TARGET_DIR=/tmp/moq-ci-target`:

```
ALLOW_HOST_TOOLCHAIN=1 just ci
```

That is `CI_STRICT=1 NEXTEST_PROFILE=ci sh/dispatch.sh ci`. Exit 1 before any crate compile. Log on that machine: `/tmp/just-ci-8365537e.log`.

```
changed: base origin/main
error: CI_STRICT is set but these tools are missing: actionlint dpkg-deb nfpm nix nixfmt release-plz rpm shellcheck shfmt taplo uv zig zizmor
       run inside 'nix develop', or unset CI_STRICT to skip what isn't installed
error: recipe `ci` failed on line 121 with exit code 1
```

Fresh `git format-patch -1 8365537e` SHA-256 is still `8475ccfab38f9e728e33c8e7ab19f24a23d8146ac8bba829204abb4416ee0fc3`. The `kf-selftest` logging helper is on the pinned vendor in Mjolnir `98bb5d70`, not in this export. Feature off, rustdoc has `Keyframes` and no `Gate` or `log_gate`. Feature on, those items are public. Pinned `cargo test --offline --lib` was 125 passed with the feature off and 125 passed with `--features kf-selftest`. `log_gate` is the same `tracing::info!` fields `flush_gate` used to emit inline: `mid`, `causes`, `sent`, message `ingest keyframe gate`.

Quality capture was not started. Framework already had several `npm exec chrome` / `chrome-devtools` processes, and the roster lane wants three browsers. No second benchmark was added on top of this CI attempt.

## Isolated Nix (2026-11-28), `just ci` not repeated

Upstream CI (`.github/workflows/check.yml`) installs Nix with `cachix/install-nix-action` (`accept-flake-config`, `max-jobs = auto`) and then runs `nix develop --command just ci --all`. There is no upstream Dockerfile for that job. `README` is `nix develop -c just`. The host `just ci` path still requires the `CI_STRICT` tool list, including `nix`. `CI_STRICT` was not unset.

Official binary, staged on the Mac and copied to Framework: Nix 2.31.2 `x86_64-linux` tarball SHA-256 `d1f67c86eed016214864ba08bfb9529c307aea7e8fafb74853f96fcc3bfd8a60`, matching `releases.nixos.org`. Local image `ubuntu:24.04` (no registry pull; `docker pull` cannot resolve `registry-1.docker.io`). Podman is not installed. No host `/nix`, no Nix daemon, no Docker or DNS change.

Inside a disposable container, as root, after `mkdir -m 0755 /nix` (the script calls `sudo`, which that image lacks) and `/etc/nix/nix.conf` containing `build-users-group =` plus `extra-experimental-features = nix-command flakes`:

```
./install --no-daemon --yes --no-channel-add
```

Exit 0. `nix (Nix) 2.31.2` from `/nix/store/i91hkfq9raq9qznwjrd59mlf1zb7nlpq-nix-2.31.2/bin/nix`. The profile script does not put that binary on `PATH` until it is sourced; call `/root/.nix-profile/bin/nix`.

`nix develop` on the bind-mounted tree stopped before any fetch: `repository path '/moq' is not owned by current user`. A root-owned copy inside the container (`cp -r`, no host `chown`) got past that. Without `--accept-flake-config` it ignored flake substituters, then failed to resolve `https://cache.nixos.org/nix-cache-info` and `timeout` exited 124.

## DNS diagnosis (2026-11-28)

Host `/etc/resolv.conf` is Tailscale: `nameserver 100.100.100.100` and `fd7a:115c:a1e0::53`. `getent hosts` for `cache.nixos.org`, `github.com`, `raw.githubusercontent.com`, and `static.rust-lang.org` each exited 124. Python `getaddrinfo` on the host did the same. The default container `resolv.conf` copies that nameserver and also times out.

The host can open the cache once a name is supplied. `curl --resolve cache.nixos.org:443:151.101.41.91 https://cache.nixos.org/nix-cache-info` returned 200 (`content-type: text/x-nix-cache-info`, Fastly HIT). ICMP to `1.1.1.1`, `8.8.8.8`, `192.168.0.1`, and `100.100.100.100` all got a reply. The Mac, using `100.100.100.100` and `192.168.0.1`, resolves and fetches all four names (cache HTTPS 200).

`docker run --dns 1.1.1.1` is container-only. Its `resolv.conf` is `nameserver 1.1.1.1`. `getent` then returned Fastly addresses for `cache.nixos.org`, `20.169.109.160` for `github.com`, and GitHub raw addresses. No host resolv.conf, firewall, or Docker daemon change.

The first `--dns 1.1.1.1` develop copied store paths until a 70 s budget exited 124, and `--rm` discarded that store.

The replacement is `upstream/nix-ci-container.sh`. It keeps `/nix` on `/tmp/moq-nix-store`, limits the container to 2 CPUs, 8 GiB, and blkio weight 100, and runs detached (`docker run -d`) so a dropped SSH session does not kill it. `HOME=/nix/home` and `USER=root` are required: `nix.sh` does nothing when `USER` is empty, and the profile is not `/root/.nix-profile`. Two starts exited before develop for that reason. The store was kept. The third start, container `f7b8871204b7`, was still `Up` at 22:12:30Z with `nix (Nix) 2.31.2` unpacking the locked inputs and copying from `cache.nixos.org`. Log: `/tmp/moq-nix-store/ci.log`. Command inside the shell: `nix develop --accept-flake-config --command just ci --all`. `CI_STRICT` is set by the `just ci` recipe. Rust for a host-path run stays `/tmp/rust-1.98.1-root/bin`.

## First devshell `just ci --all` (container `f7b8871204b7`)

`docker wait` returned 101. `docker inspect` was `exited 101`. The full log is kept at `/tmp/moq-nix-store/ci-first-8365537e.log` (20182 lines). It is not deleted by the rerun.

Host and container clocks both read `2026-11-28T22:23:47Z`. `SSL_CERT_FILE`, `GIT_SSL_CAINFO`, and `NIX_SSL_CERT_FILE` were unset. `/etc/ssl/certs/ca-certificates.crt` was absent. The Nix store already held official `nss-cacert` bundles, and the image never pointed Git or Cargo at them.

`ci: check cpp` failed in 3s. CMake `moq-ffi.cmake` ran Cargo, which could not fetch `https://github.com/kixelated/uniffi-rs?rev=35209f3` into `/nix/home/.cargo/git/db/uniffi-rs-4fd2ab83783d2143`. Cargo reported `the SSL certificate is invalid` (`class=Ssl (16)`). Verification was not turned off. The summary then lists `check rs_cross`, `py`, `dart`, `c`, `rs`, `cpp`, `obs_compile`, `cargo_nix`, `flake`, `kt`, `carla`, `bench`, `carla_bridge`, `go`, `tooling`, and `ts_paths` as failed, plus `test js`. Several earlier checks passed (`shell`, `nix`, `justfile`, `js` check in 552s).

The rerun installs Ubuntu `ca-certificates` in the container only, exports those three variables plus `CARGO_HTTP_CAINFO` to `/etc/ssl/certs/ca-certificates.crt`, sets Nix `ssl-cert-file` to that file, and sets Cargo `git-fetch-with-cli` so Git uses `GIT_SSL_CAINFO`. No `sslVerify` disable and no extra trust anchor.

## Second devshell `just ci --all` (container `5d3e090acc59`)

`docker wait` returned 1. Inspect was `exited 1`. Log: `/tmp/moq-nix-store/ci.log`. The first log is still `/tmp/moq-nix-store/ci-first-8365537e.log`. The container is not running.

`ci: check cpp` passed in 334s. `ci: check rs` passed in 2219s. The uniffi SSL failure did not recur.

The recipe still exited 1. Four named failures:

- `ci: test rs` failed in 1298s. `moq-relay uring::tests::a_group_stopped_before_serving_joins` panicked at `rs/moq-relay/src/uring.rs:1124`: `io_uring setup failed` / `Operation not permitted (os error 1)`. The test names Docker's default seccomp as the block. 11785 other tests in that run had passed before nextest stopped. This is not a keyframe-port assertion.
- `ci: test js` failed in 73s. `bun test` on `js/common/*.test.ts` returned exit 1 (`test-changed` line 74).
- `ci: check flake` failed in 0s: `flake's NixOS VM tests need KVM, but /dev/kvm is missing`.
- `ci: check cargo_nix` failed. The summary names it with the three above. No separate assertion text was on the summary lines.

`ci: check go` passed in 308s. The container was removed only after it had exited. No second job was left running. U1 stays open: this is not a green `just ci --all`.

## What was run

`cargo test -p moq-webrtc --lib -- --test-threads=8`

```
Prior port `99adf8e`: 131 passed, 0 failed, 0.87s.

Tree `4b626b09` (`7da85d0`): 135 passed, 0 failed, 1.05s. Crate clippy `--no-deps -D warnings` exit 0.

Tree `c2171430` (`e80370a`), same commands, rustc 1.96.0, `/tmp/moq-target`: 136 passed, 0 failed, finished in 1.03s. That run's gap test paused before the predicate. Review `020ba24c` accepted the runtime and rejected that schedule.
```

Tree `2033974d` (`8365537e` / linear `63466e5`), rustc 1.96.0, `/tmp/moq-target`:

```
test result: ok. 136 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.84s
```

The same test against late `notified()` construction failed: `the join after the missed wake is notified`, left 1, right 2. Crate clippy `--all-targets --no-deps -- -D warnings` exit 0 on the restored tree. The test is `an_answer_in_the_arm_gap_still_releases_the_next_join`.

The four added tests are `session::tests::refresh_watch`: one notification while refresh stays ready and a second after the answering group plus a new join; the watcher ends when the session drops and the producer remains; a queued join shares one held send with a simultaneous period; a disabled policy installs no gate and notes no join.

`cargo clippy -p moq-webrtc --all-targets --no-deps -- -D warnings`

```
Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.40s
```

Exit 0. `--no-deps` is required: clippy 1.96 reports `nonminimal_bool` in upstream `moq-net` (`origin.rs`, `route/relay.rs`) when that crate is compiled with features on. Those warnings are not in this patch.

## Compatibility

The patch is ingest-only and targets current `moq-net` `Refresh` / `Demand::refresh`, not the pin's `Demand::wanted` watch. It does not apply to pin `4a6f522483168ace392718d68b58a402533c897d`. The carried vendor patch stays the pin build. Drop the vendor when a future pin contains period, loss, and eligible join and the same ingest tests pass (bead `mjolnir-rurh.17`). Viewer refresh is not a drop condition.
