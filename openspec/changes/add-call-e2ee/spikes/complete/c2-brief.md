# C2 boundary brief (prep, 2026-12-02)

Basis, unchanged: C1 `clients/call-crypto/reader-policy.ts` accepted at `2f16eac7`
(review `1173bf81`, docs `2389b8cd`; 109 tests). G1/G2 not reopened. No product
bridge code in this commit.

## 1. Frame-index hook — resolved without upstream change or `@internal` call

Option (c), new, smaller than (a) upstream `Frame.index` and (b) `Consumer.make`:
the adapter owns the `NetTrack.Subscriber` it hands to the public
`Track.Consumer` (`c.consume(epoch).consume(subscriber, name)`). It wraps that
subscriber so `recvGroup()` returns a proxy of the raw `NetGroup.Consumer` whose
`readFrameIndex()` records `frame.index`. Pinned `Group.Consumer` (moq
`4a6f522`, `js/e2ee/src/group.ts:157-179`) calls `readFrameIndex` exactly once
per `readFrame`, serialized by `#tail`, and uses that same `index` in
`admitOpen` for the AEAD nonce. So the recorded index is the authenticated one
for the frame the same `readFrame` resolves with. The adapter commits it only
when `readFrame` resolves with a frame; it clears it before each read.

Evidence: `c2-index-tap.ts`, `logs/c2-index-tap.log` (bun 1.3.14, pinned
sources, existing bun cache, zero `@internal` calls):
full group → `[0,1,2,3,4]`; resumed above 0 → `[2,3,4]` (not renumbered);
a transport renumbering by −2 → `Failure("authentication")`, no frame.

Pin guard: the two relied-on behaviours (one `readFrameIndex` per `readFrame`;
serial reads) are pinned behaviour, not API. C2 keeps this test in the adapter
suite and re-runs it at every pin change; if it fails, fall back to (a). An
upstream proposal to add `index` to `Frame` may be drafted; publication/pin
change is not authorized.

## 2. N1 — manifest one frame per group

Enforced in the C2 manifest reader, outside the general `GroupTracker`
(no flag on C1): after the first authenticated frame of a manifest group, any
further frame in that group is refused and reported; the snapshot already taken
stands. Test: index 1 in a manifest group is refused even though a zero-window
`GroupTracker` delivers it.

## 3. N2 — null-timescale media window: recommend 0

A media track whose authenticated manifest timescale is `null` has no clock
meaning, so the 120 ms media allowance cannot be converted; recommend window 0
(same as manifest/catalog). This adds a sentence to the group-order requirement
→ **contract change, needs fresh architecture advise** before C2 wiring.

## 4. Mixed-room codec policy — blocked on I2

I2 (Firefox→native emitted codec) is open. Owner-selected vs always-H.264 is not
chosen here; no native-reader presence signal is invented. C2 bridge can land
codec-agnostic; the policy and its test wait for I2 and a Duke/advise decision.

## 5. Carried C2 obligations (from C1 review, unchanged)

Same consuming generation across resubscription; `performance.now()` as every
policy clock; mandatory charged start; `track()` on subscribe; C1 opaque
`Subscription`/`TrackHandle` held beside opened subscriptions; compare
`tracker.window` with manifest-derived window → `metadata_difference`;
re-offer active announcements after `full`; withdraw all on own session drop;
no plaintext origin/stats/echo reaches the relay. N3 stays with C4.

## Status

READY FOR FRESH ARCHITECTURE ADVISE on item 3 (contract sentence) and item 1
(accept the tap as the pinned adapter hook). Bridge implementation not started.
