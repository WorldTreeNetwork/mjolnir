# C2 bridge implementation — finding (for fresh code review)

Authorized by `d5f2abad` (ACCEPT of the C2 boundary at `24ba20ef`). C1
(`reader-policy.ts`, `2f16eac7`) is unchanged. Codec-agnostic; I2 remains a
separate gate. No deploy, pin change or upstream publication.

## Code (`clients/call-crypto/`)

| File | Role |
|---|---|
| `manifest.ts` | D4 v1 manifest: closed-grammar parser (duplicate keys at both levels, 16 KiB UTF-8 checked before decode, 32 entries, names 1..15 UTF-8 bytes and well-formed, `bridge.tracks` reserved, exact three fields, canonical integers only), `ManifestGate` (index 0 only; group strictly above every decided group; first frame decides, re-offer cannot reset; applies without waiting for EOF), `windowFor` (manifest/`catalog.json`/null-scale → 0; else `floor(120·scale/1000)` in bigint), `metadataDifference` (report only, never substitute) |
| `owned-reader.ts` | The accepted per-group owned reader on the public `Broadcast.Consumer` path |
| `bridge.ts` | `EncryptBridge` (local plaintext origin → protected relay broadcast + manifest, 1 s refresh, duplicate suppression, nonce-safe group starts) and `DecryptBridge` (C1-driven discovery, probe, acceptance, per-track handles, synchronous local mirror) |
| `scripts/pinned-deps.sh` | Copies pinned moq JS sources and three cached packages into gitignored `node_modules`; verifies the pin and a clean tree, records licenses and a tree hash |

## Correction to earlier prep claims

`c2-index-tap.ts` and `c2-owned-reader.ts` claimed zero `@internal` calls. Both
call `Generation.Consumer.consume`, which pinned `generation-internal.ts:74-78`
marks `@internal` ("Applications subscribe through `Broadcast.Consumer`"). The
product reader does not: it wraps the `@moq/net` broadcast handed to the public
`Broadcast.Consumer`, taps `track(name).subscribe()` for the single open in
flight (`association` unless exactly the expected physical name, once), and
fails closed if the returned track's name differs. Relied-on pinned behaviour,
both guarded by tests: `Broadcast.Consumer.subscribe` resolves the name, then
synchronously subscribes; one `readFrameIndex()` per `readFrame()`.

## Contract points as implemented

- C1 is driven only through its API, using opaque `Subscription`/`TrackHandle`
  objects and `performance.now()` for every clock. Every charged start passes
  `now`, and a first start is uncharged. Same-epoch re-acceptance reuses the
  epoch's `Generation.Consumer`, `ManifestGate` and local mirror. A greater
  accepted epoch releases lower epochs' state.
- Each delivered frame is written to the local mirror in the same synchronous
  step as the `deliver` result. Mirror tracks are created before the mirror is
  announced.
- Track failures go through `trackFailure` → charged `track()` resubscription,
  or `retryTrack` at `retryAt`. Probe authentication failures go through
  `rejectCandidate`. Transport end or a missing broadcast goes through
  `probeEnded`. Transport end of the accepted manifest goes through
  `endInstance`.
- Camera toggles: the publisher keeps the protected track and its newest
  start; the snapshot drops and re-adds the name. The reader keeps the
  subscription; there is no second start.
- Only the protected broadcast touches the relay origin. The bridge refuses a
  local origin that is the relay origin, never routes the mirror there, and
  creates no stats or echo tracks. Datagram tracks are refused, not bridged.

## Evidence (`logs/c2-bridge.log`)

Node 123/123 (C1 109 + manifest 14). Bun 146/146 (+ owned-reader 13 and
bridge 10 pinned). `tsc --strict` exit 0. Bridge tests use real pinned crypto
and in-process origins standing in for the pages and the relay:

| Test | Asserts |
|---|---|
| B01 | discovery → accept → plaintext in mirror; the relay lists only physical names; 4+ relay frames contain no marker, semantic or manifest text; mirror and local paths are absent from the relay |
| B02 | late audio, periodic refresh (applied group grows), camera toggle plus duplicate listing, no group refusal |
| B03 | null-timescale media delivers same-group indices; no spurious difference |
| B04 | ghost greater epoch ends or times out; aliased forged greater epoch → `probe_failed` and a bar; the real stream keeps playing |
| B05 | auth failure inside the accepted instance → one charged resubscribe; the replayed index refused as `duplicate`; exact mirror order |
| B06 | second device: greater epoch accepted, lower state released |
| B07 | publisher retire → `instance_ended`; reader close withdraws the mirror |
| B08 | hostile track: 6 charged resubscribes then `unavailable_retryable`; still accepted, no bar |
| B09 | transport end → same epoch re-accepted; mark and gate retained; free new-session start |
| B10 | a second frame in a manifest group → `index_nonzero`; only the first snapshot applied |

The P tests add cancel while the raw read waits, after observation, and with
decrypt held on a gate; authentication, identity, oversize and network errors;
slot mutants; cap; overlap; association. Mutants killed: deliver-gate removal
(B05), index-0 rule (B10), group ordering (M11), cancel fence (P06), read
count (P09b), `rejectCandidate` (B04), window derivation (B03).

## Not covered here, owned elsewhere

- **Pinned `exhausted`** (2^24 opens / 2^36 bytes per key) needs a budget-
  lowering harness: C5.
- **moq-lite-06 null→1000 TRACK_INFO** needs a real session. Unit M13 covers
  the reporting rule; the in-process relay preserves null.
- **Browser and native playback, real network impairment of the 120 ms window,
  Firefox and native runs**: browser-heavy runs coordinate with the parent.
  Native work is Grok's lane and H1/H2.
- **Self-watch supersession → stop publication**: the policy exposes
  `superseded`. Wiring it to `EncryptBridge.retire()` and a fresh generation is
  page work (C3/rurh.5).
- **Depends on I2 (Firefox-emitted codec)**:
  - the mixed-room codec rule, owner-selected or always-H.264;
  - recording and verifying the actual emitted codec in browser→native runs;
  - any acceptance line claiming browser→native interop for a Firefox
    publisher.

  The bridge copies opaque payloads and cannot observe codecs. No native
  presence signal is inferred.
- **Catalog identification**: the bridge recognises only the exact
  `catalog.json` name and gives it a zero window. A future catalog name needs
  a contract line.
