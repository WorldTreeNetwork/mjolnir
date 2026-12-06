# r6 lite-06 harness repair (2026-12-06)

Rust lane only. No product change. No full CI. No relay or subscriber hop. Parent clock 0009 stays frozen at the 7e9a11e9 acceptance. Preserved r6 binary stayed `a70d2bc8d912d83d86446a685a53dbca4037ca14518302f99e426157046293c5`.

The earlier note `ci-r6-lite06-gated-probe-20261206.md` still stands. Its 0-matched log is `/tmp/moq-nix-store/ci-r6-lite06-gated.log`. Its four failures are `/tmp/moq-nix-store/ci-r6-lite06-gated-async.log`. Those four are a hold that returned `Pending` without a waker, and a 64-ready `poll_step` cap. They are not a product cause.

## Harness

`Log` now holds a `kio::Producer<bool>` and keeps the `Consumer` alive. `poll_write` registers that consumer and rechecks the key, the same shape as `SinkSend::gated`. `release_group_hold` opens the gate after clearing the key. `lite06_gated_hold_wakes_a_blocked_write` does not use `TrackRun`: a real GROUP header parks, release wakes it, and the write completes.

`until_quiet` drives `poll_step` on one pinned future. `Continue` is ready work. Eight continues that leave machines, group-trail length, and subscribe-stream bytes unchanged are a harness stall. `Break` is `Quiet::Finished`. A suspended poll is `Quiet::Parked`, and the waker from that poll stays registered. Groups are written before the first poll. `finish` runs only after that poll has parked. `exact_frame` uses `Clock::encode_delta` and a QUIC varint, so a zero delta is `[0, 1, 120]` and 24000 ms is `[128, 0, 187, 128, 1, 120]`.

## Runs this grant

Same image, seccomp, and limits as the earlier probe. `cargo test -p moq-net --lib --features async lite06_gated -- --test-threads=1`. `CARGO_TARGET_DIR=/nix/probe-target`.

1. Type errors only, exit 101. The log was replaced by the next script. The errors were `finished` out of scope and `run.machines()` borrowed across the pin.
2. `/tmp/moq-nix-store/ci-r6-lite06-gated-harness.log`. Exit 101. Gate unit passed. Five publisher tests panicked `poll_step did not quiesce after 257 steps machines=0` before any header or drop assert. That is the stall, not expiry.
3. `/tmp/moq-nix-store/ci-r6-lite06-gated-harness-progress.log`. Exit 101, then a second start in the same file. The second start compiled and ran. The stall was gone. Failures were the frame oracle and the exclusion asserts:
   - Ungated, before-header, and after-header all delivered group 0 as `[0, 1, 120]` and group 1 as `[128, 0, 187, 128, 1, 120]`. The hold released and the older body arrived. The oracle had forced a 4-byte zero.
   - Media, wall fixed, timestamps 0 and 31000: `stopped=Parked`, keys `[0, 1]`, both bodies sent, `drops=[]`, `ends=[2]`. No exclusion.
   - Wall advanced 31s before any poll, media 0 and 24000: `stopped=Parked`, keys `[1]`, group 0 absent, `drops=[]`, `ends=[2]`. The older group was omitted. `drops()` recorded no `SUBSCRIBE_DROP`.
4. `/tmp/moq-nix-store/ci-r6-lite06-gated-harness-oracle.log`. `START 2026-12-06T04:03:04Z`, `END 2026-12-06T04:03:26Z exit=0`. Six tests passed in 0.01s, 4084 filtered out. Binary `/nix/probe-target/debug/deps/moq_net-b6df8041470169e9`.

## What exit 0 asserts

Ungated: headers `[0, 1]`, those exact bodies, no drops, `SUBSCRIBE_END` at group 2.

Before the header of group 0, and again after that header: the held group is absent from the delivered body until release, then both exact bodies and the same end are present, with no drops. Wall time is not advanced.

Media 31s apart, wall fixed: both exact bodies are sent. That is not an expiry.

Wall 31s before the first poll: group 0 is not sent, and there is still no `SUBSCRIBE_DROP`.

## Not established

This does not identify the r6 integration failure. The publisher hop kept an in-budget group across both holds. A media gap of 31s did not expire it. A wall advance of 31s omitted it without a drop on the subscribe stream. No relay schedule was run. No product file in the moq tree was patched. Patch `0010-lite06-gated-publisher-probe.patch` is this harness only.
