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

## Round 2: repairs for product review c17cba40 (mjolnir-rurh.9.6)

C1 (`reader-policy*.ts`) is unchanged. Evidence:
- `logs/c2-bridge-r2.log` (`scripts/test.sh`: node 124/124, bun 159/159, tsc
  6.0.3 strict 0);
- `logs/c2-review-redgreen.log`;
- `logs/c2-pinned-deps-mutants.log`.

**F1 retirement (`bridge.ts` `EncryptBridge`).** `retire()` first sets a
synchronous fence. It then aborts every protected group (copies and manifest)
and every protected track with `Retired`, and closes the local subscribers,
the listing and the Following. Finally it closes the broadcast and withdraws.

The contract, in the class JSDoc:
- After `retire()` returns, no seal is started. Pinned
  `Track.Producer.abort` rejects queued writes before nonce admission, and
  every bridge path checks the fence right before `writeFrame`.
- At most one seal per track that pinned had already started may finish. Its
  ciphertext is discarded by the pinned post-encrypt check.
- No new track or group is allocated.

`start()` holds its Following and wakes on retire. Every await in start/listen
re-checks the fence. Each name has one pump, and concurrent copies per track
are capped (`publisherGroupsPerTrack` 32). `retire()` returns a promise that
resolves once every owned task has settled.

**F2 ownership.**
- `ProtectedReader` keeps a registry of its tracks. `close()` cancels every
  track and group: pending reads reject `cancelled`, and the protected and raw
  subscriptions close. An open in flight rejects `closed`, re-checks after the
  name and subscribe awaits, and releases any raw subscription it created.
- `DecryptBridge` registers every task. Probe timeout, end or refusal closes
  the probe's reader.
- `close()` ends the instance, cancels everything, withdraws the mirror,
  clears all retained state, and returns a settle promise. After it, there are
  no reports, policy calls or mirror writes; V7 checks this.

**F3 lifetime bounds.**
- **Snapshot admission.** C1 `track()` admits each new name before any
  metadata or mirror is allocated. C1's 128 names per instance therefore bounds
  the epoch's metadata, mirrors and subscriptions over its whole lifetime.
- **Removed names are parked.** Their transport subscription and mirror track
  close; their C1 handle, mark and mirror state stay. Re-listing reopens them,
  at most 6 per name per 60 s (`reopensPerWindow`). This bridge-level re-open
  is uncharged to C1's failure budget, because removal is not a failure. A
  reviewer should confirm that reading.
- **Epoch state** exists only for accepted epochs; a greater acceptance
  releases lower ones.
- **Probe generations** are a separate LRU bounded at 256
  (`probeGenerations`). Retries of a remembered epoch reuse its generation and
  key budget. An evicted epoch is rebound only after 256 other distinct epochs
  were probed, at ≥21 minutes at C1's 12/min.
- **Publisher names** are capped at 128 per generation for its lifetime,
  checked before `createTrack`.

**F4 pins.** `scripts/pinned-deps.sh` takes moq sources with `git archive` of
the pin, so HEAD, untracked and modified files cannot enter, along with the
moq LICENSE-MIT/APACHE texts. It takes uuid, pako, zod and @types/node from a
Bun-cache-layout directory, refusing symlinks before copying. The staged tree
(mode, SHA-256 and path of 1,379 files, via `scripts/pinned-tree.mjs`) must
equal the committed `scripts/pinned-deps.lock` before `node_modules` is
swapped. `verify` re-checks the installed tree, and `scripts/test.sh` runs it
before any import. The README comment gives fresh-acquisition commands.

The mutant runs check that each of these is refused with `node_modules`
unchanged or rejected by verify:
- cache byte tamper, extra file, missing license text, symlink;
- a repository lacking the pin;
- an installed byte tamper, mode change or symlink.

Working-tree edits never enter. Mode bits are normalized to 644.

The lock was generated on this machine from the pinned git objects and the
existing cache. Its npm-package hashes can be cross-checked independently
against `npm pack` tarballs; that has not been done here.

**F5 encoder.** The manifest is built from Map entries and round-trip checked,
so `__proto__`, `constructor` and the like encode (M15, V4).

**Red/green.** All five reviewer observation probes now fail against the
repaired code, and all 12 V regressions fail against the reviewed sources. V2,
V7 and V8 also read the new `load` diagnostics, so part of their red on old
code is a missing getter; their behavioural assertions are the plateau and
silence checks.
