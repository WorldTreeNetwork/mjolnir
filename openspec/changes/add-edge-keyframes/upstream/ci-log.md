# Upstream CI log (local preparation)

Base: `moq-dev/moq` `d49d055e53bebfd6a374ea6696f5e015d287c405` (`test(interop): the open-GOP fixture's leading pictures ride at their group's newest time (#9858)`).

Local scratch commit (not pushed): `99adf8e9637792d7d875064aa86483970e7363bc` in `/tmp/moq-upstream`. Patch: `0001-feat-webrtc-ingest-keyframe-policy-on-current-moq-ne.patch`.

Host: this Mac. `CARGO_TARGET_DIR=/tmp/moq-target`. Date: 2026-11-28.

## Prescribed gate

`just ci` is `CI_STRICT=1 NEXTEST_PROFILE=ci sh/dispatch.sh ci "$BASE"`. That is the landing Linux worker. It was not run. Starting it on the Framework laptop was held so it would not collide with the roster lane. `just ci-select` on the scratch tree:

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
test result: ok. 131 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.87s
```

`cargo clippy -p moq-webrtc --all-targets --no-deps -- -D warnings`

```
Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.40s
```

Exit 0. `--no-deps` is required: clippy 1.96 reports `nonminimal_bool` in upstream `moq-net` (`origin.rs`, `route/relay.rs`) when that crate is compiled with features on. Those warnings are not in this patch.

## Compatibility

The patch is ingest-only and targets current `moq-net` `Refresh` / `Demand::refresh`, not the pin's `Demand::wanted` watch. It does not apply to pin `4a6f522483168ace392718d68b58a402533c897d`. The carried vendor patch stays the pin build. Drop the vendor when a future pin contains period, loss, and eligible join and the same ingest tests pass (bead `mjolnir-rurh.17`). Viewer refresh is not a drop condition.
