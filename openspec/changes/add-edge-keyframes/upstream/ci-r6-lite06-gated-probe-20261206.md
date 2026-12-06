# r6 lite-06 gated publisher probe (2026-12-06)

Rust lane only. No product change. No full CI. Parent clock patch 0009 was not edited. Preserved r6 binary stayed `a70d2bc8d912d83d86446a685a53dbca4037ca14518302f99e426157046293c5`.

Probe tree `/tmp/moq-nix-store/r6-probe-src` is a hardlink copy of `rs/`, `nix/`, and the root manifests from `allshare-full-r6-src`, with only `rs/moq-net/src/lite/publisher.rs` and `test_transport.rs` replaced. `CARGO_TARGET_DIR=/nix/probe-target`. Image `ubuntu:24.04@sha256:562111b88caa79c71391c0c4d3c2114a7d5c35915c20561fd893cb1e07929e6b`, seccomp `4b871d98dae1297d008141b2fd07e777e29122bd9e3fc022be587dbf5e89df93`, `--cpus=2 --memory=8g --memory-swap=8g --blkio-weight=100 --dns 1.1.1.1 --device /dev/kvm`. Original source hashes stayed `a1f90bc56741f4e6380941b5cf905a2f0fc2584646d3491f1f837c49dfec688a` and `5d06f67209926c71c2e65e3cf53f832d414c56b4e7ddbb1dd724a880509430d7`.

`lite/mod.rs` compiles `publisher` and `test_transport` only with `feature = "async"`. The first `cargo test -p moq-net --lib lite06_gated` (no feature) finished in 1m 30s, ran 0 tests, and filtered 1763. Log `/tmp/moq-nix-store/ci-r6-lite06-gated.log`. The follow-up is `nix develop --accept-flake-config --command cargo test -p moq-net --lib --features async lite06_gated -- --test-threads=1`. Log `/tmp/moq-nix-store/ci-r6-lite06-gated-async.log`. Four tests, 0.01s, exit 101. Patch `0010-lite06-gated-publisher-probe.patch`.

## What the four tests recorded

`lite06_gated_before_header_keeps_the_older_group`: while group 0's header was held, the run stayed pending, the headers were `[1]` and not `0`, and drops were empty. After `release_group_hold`, keys stayed `[1]` and bodies were only group 1: `(1, [128, 0, 187, 128, 1, 120])`. Group 0 was never written.

`lite06_gated_after_header_keeps_the_older_group`: while bytes after group 0's header were held, the run stayed pending, headers contained 0 and 1, group 0's body length was 0, and drops were empty. After release, bodies were `(0, [])` and `(1, [128, 0, 187, 128, 1, 120])`. Group 0's body did not follow the header. The hold returns `Pending` without a waker, so a missing body after release is not by itself a product drop.

`lite06_gated_media_past_30s_excludes_the_older_group` and `lite06_gated_wall_past_30s_excludes_the_older_group`: `park` hit 64 ready `poll_step` results and stopped before any header, drop, or end was recorded. Media timestamps 31s apart, and 31s of simulated wall age, produced no exclusion record.

## Not established

The integration failure is not traced. These runs do not show a `SUBSCRIBE_DROP` of the older group, a settled end, or an expired grace. The relay-to-subscriber hop was not compiled. `publish.rs` was not instrumented. No sleep, no length change, no `drain_timeout` change.
