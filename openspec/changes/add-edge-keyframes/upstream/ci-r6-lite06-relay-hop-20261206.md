# r6 lite-06 relay-copy hop (2026-12-06)

Rust lane only. No product change. No full CI. Parent clock 0009 stays frozen. Preserved r6 binary stayed `a70d2bc8d912d83d86446a685a53dbca4037ca14518302f99e426157046293c5`. Base publisher.rs stayed `a1f90bc56741f4e6380941b5cf905a2f0fc2584646d3491f1f837c49dfec688a`. Base test_transport.rs stayed `5d06f67209926c71c2e65e3cf53f832d414c56b4e7ddbb1dd724a880509430d7`. The six harness controls in `ci-r6-lite06-harness-repair-20261206.md` still pass. A missing `SUBSCRIBE_DROP` is not called a bug.

## Fixture

In-process proxy origin. Hop 1 is the source, `config.proxy` false. A memory pair connects it to hop 2, `config.proxy` true. The outgoing hop is `TrackRun` on that relay copy, lite-06, `with_max(30s)`, scripted sink. This is not `moq_relay::test_relay()` and not a third QUIC hop. `RelayRun` was not used.

`relay_until` gives the spawned proxy session a turn when a poll returns `Ready(Parked)`: one simulated millisecond, which does not cross 30s. `relay_finish` calls `Producer::finish` and then the same one-millisecond yield, at most 12 times, until `Quiet::Finished`.

## Runs

Same image, seccomp, and limits. `cargo test -p moq-net --lib --features async lite06_gated -- --test-threads=1`. Log `/tmp/moq-nix-store/ci-r6-lite06-gated-relay.log` (append-only).

1. `START 2026-12-06T04:08:58Z` `END 04:09:08Z exit=101`. `source.start_at` needed `mut`.
2. `END 04:09:42Z exit=101`. Six controls passed. Four relay tests parked with empty keys. A `Ready(Parked)` poll does not suspend the test task, so the proxy session never ran.
3. `END 04:10:38Z exit=101`. One-millisecond yield. Ungated, before-header, and after-header delivered both exact bodies and failed only the next poll after `finish`: `Parked` versus `Finished`. Wall +31s after 20ms delivered keys `[0, 1]` and both exact bodies. `resolved=Some(0)`, `told_covered_from_0=false`, `machines=0`, `budgets=[30s]`. The publisher hop's wall omission did not happen on this copy.
4. `END 04:12:40Z exit=101`. `finish(self)` cannot move out of `&mut Producer`.
5. `START 04:12:57Z` `END 04:13:15Z exit=101`. Nine passed. Wall bodies and empty drops matched. `ends=[]` after one post-finish poll, `stopped=Parked`, seed `8710193769478164177`.
6. `START 04:14:12Z` `END 2026-12-06T04:14:30Z exit=0`. Ten passed, 0 failed, 0.05s, 4084 filtered out. Wall record: `finish=Finished ends=[2] dropped_empty=true stopped=Parked resolved=Some(0) told_covered_from_0=false machines=0 budgets=[30s]`.

## What exit 0 asserts

Relay ungated, before-header, and after-header: both exact bodies (`[0, 1, 120]` and `[128, 0, 187, 128, 1, 120]`), no drops, `Quiet::Finished`, `SUBSCRIBE_END` at 2. Wall clock stays put for those three.

Relay wall, groups already on the source, 20ms then +31s before the outgoing poll: both exact bodies still arrive, drops stay empty, and the finish yield reaches `Quiet::Finished` with `ends=[2]`. `resolved` is `Some(0)`. `told_covered(0)` stays false. No `SUBSCRIBE_DROP`.

The publisher wall control in the same run still omits group 0 with `drops=[]` and `ends=[2]`.

## Falsified here

The publisher `TrackRun` does not drop an in-budget older group when its header or body is held and a later group plus end arrive, wall frozen.

That omission also does not happen on this in-process proxy copy's outgoing `TrackRun`, including after a 31s wall advance. Source finish does become `Quiet::Finished` on that hop once the parked poll yields.

## Not established

The real publisher to `moq-relay` to subscriber QUIC path in `ts_passthrough_crosses_a_relay_through_a_flagged_jump` was not run this grant. An earlier isolated run of the uninstrumented test passed (`ci-r6-cause.log`). The full CI failure is still unobserved. Patch `0011` adds failure diagnostics to that test (lengths, group key, start, frame count, payload hash, wall times, relay task `is_finished`). Those diagnostics were not compiled. No product file was patched.
