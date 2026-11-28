# Upstream CI log (local preparation)

Base: `moq-dev/moq` `d49d055e53bebfd6a374ea6696f5e015d287c405` (`test(interop): the open-GOP fixture's leading pictures ride at their group's newest time (#9858)`).

Prior scratch export, kept as evidence and superseded as the patch file: `99adf8e9637792d7d875064aa86483970e7363bc`. Its patch SHA-256 was `5d8fba2d136f8ee43b9bbd2607daf9c052e05f2c463472c1bfae44d1736cd83b`. Review `b41954d2` sent that port back.

Corrected tree `4b626b09f5865003b7b701e8498f011b83359300`. Linear scratch commits, not pushed: `99adf8e` then `63050d9eb7c2400568caabb4cb5da39cdf432e33`. The exported patch is one commit on the named base, `7da85d0c2bf0520713a920d9f849df67f80d435c` (same tree, parent `d49d055e`). Patch SHA-256 `ebdce79ff9d83e9b5d16e989783004a7e15563e5f1b43e0923d44882d6e4796c`. A private index `read-tree` of the base, `git apply --cached`, and `git apply --cached --reverse` reproduced that tree and then the base tree `cb40f4dcfb637a59b6ac724769f4425d29949e82`.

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

`just ci-select` on the earlier scratch tree:

```
sh/dispatch.sh ci "$BASE" --query
changed: base origin/main
needed=true
rust=true
```

U1 stays open until that prescribed run exists.

## What was run

`cargo test -p moq-webrtc --lib -- --test-threads=8`

```
Prior port `99adf8e`: 131 passed, 0 failed, 0.87s.

Corrected tree, same command:

```
test result: ok. 135 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.05s
```

The four added tests are `session::tests::refresh_watch`: one notification while refresh stays ready and a second after the answering group plus a new join; the watcher ends when the session drops and the producer remains; a queued join shares one held send with a simultaneous period; a disabled policy installs no gate and notes no join.
```

`cargo clippy -p moq-webrtc --all-targets --no-deps -- -D warnings`

```
Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.40s
```

Exit 0. `--no-deps` is required: clippy 1.96 reports `nonminimal_bool` in upstream `moq-net` (`origin.rs`, `route/relay.rs`) when that crate is compiled with features on. Those warnings are not in this patch.

## Compatibility

The patch is ingest-only and targets current `moq-net` `Refresh` / `Demand::refresh`, not the pin's `Demand::wanted` watch. It does not apply to pin `4a6f522483168ace392718d68b58a402533c897d`. The carried vendor patch stays the pin build. Drop the vendor when a future pin contains period, loss, and eligible join and the same ingest tests pass (bead `mjolnir-rurh.17`). Viewer refresh is not a drop condition.
