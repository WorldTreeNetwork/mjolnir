# Product stage: closure and owner-book core

Parent activation after review `7fb9b922` accepted artifact `7c5e6da2`. This is not a full gate. `mjolnir-rurh.4` stays open. Payload enforcement and export are not started. `mint_iroh` is unchanged.

## Closure

`native/mjolnir_relay/moq-carry.sh` checks the reviewed graph, then fetches public base `4a6f522483168ace392718d68b58a402533c897d` and applies `runtime.patch` SHA-256 `0c1ed479325379993540caed18ac1d5ef4a1d93d55b8595fc0fbbf5b73700070`. The materialized tree is `414417c3c6e3499ff972e57ca99579f5d074ba0a`. It lives at `native/.moq-carry`, outside the relay workspace, so package inheritance stays on the moq workspace. There is no fork URL.

The reviewed graph file stays the qualification record: moq tree `c107fb07d1067171991b71d53f2314f30e8e168c`, relay `51a6594330b1fbf7076765d48fa18217f3d53d8b`, vendor `3ec96c5de36872960ab1a8e8263a0d2cb631e83a`, lock `449efdac5ac45397673ec036ab21a30cd88d659f93306bcc3af21ecc580803bd`. The script matched 19 path packages, registry `iroh` 1.5.0, and `iroh-live` `747b1bd0567d2f6b019a89633c04e6561ccac460` before the build. `native/vendor/moq-webrtc` is still the only WebRTC path.

The relay `[patch."https://github.com/moq-dev/moq"]` table points at that tree. No scratch feature is default. The new `Cargo.lock` is byte-identical to `carry/consumer.lock`. Rollback copies of the previous manifest and lock are `native/mjolnir_relay/rollback/pin-4a6f52248/` (lock SHA-256 `1845e7c1c664f1055b3c05ac5bbbd7705e95b271bc315fd0923cd4f37ac82357`). `NOTICE` cites the public base and the patch hash.

Framework, one compile, existing `/tmp/moq-hook-target`, `CARGO_BUILD_JOBS=1`, `--offline`: `CARGO_STATUS=0` `2026-12-01T18:19:44Z`–`18:20:17Z`. An earlier 18:16:45Z attempt stopped before tests because the tree sat inside the relay workspace. Slot released `2026-12-01T18:20:26Z`.

## Owner book

`OwnerBook` is a fixed 4096-row table, default off. `Limits` still treats phase `owner_book` as fail-closed, so `mint_iroh` does not call it. The same Framework run passed 10 `owner_book` tests in 0.20s (59 filtered): caps 1 and 4096 with no eviction, account ids that are not owner prefixes, fractional refill, backward clock, old-rate transition and clamp, reserve/release/settle conservation, session close leaving the reservation, late observation without refund, stale generation, live and parked saturation, byte caps, checked overflow, and two-owner concurrency.
