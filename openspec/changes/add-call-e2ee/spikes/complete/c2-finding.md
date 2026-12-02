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

## Round 3: repairs for re-review 23db37c9 (mjolnir-rurh.9.6)

C1, `manifest.ts` and the pin scripts are unchanged (the review accepted F4 and
F5). Evidence:
- `logs/c2-bridge-r3.log` (`scripts/test.sh`: node 124/124, bun 165/165, tsc
  6.0.3 strict 0);
- `logs/c2-r3-redgreen.log`, which includes the failure reasons.

**R1, probe key accounting.**
- **Never rebound.** `#gens` no longer evicts reusable epochs. When it is full
  at 256, it releases only epochs strictly below the accepted mark, which C1
  never selects again. If it is still full, a probe of a new epoch is refused
  without transport: `probe_refused` with reason `generation_limit`, and
  `probeEnded` so C1 backs off and keeps fairness. Acceptance also releases
  below-mark generations.
- **Single owner.** A `DecryptBridge` takes ownership of its `InstancePolicy`,
  and a second bridge on the same policy throws. So no epoch's key accounting
  is rebound within the policy's life.
- **Tests.** V8: 256 probes, then a new epoch is refused. The spent bad-tag
  epoch re-announced is probed under the same generation (one binding). W1:
  acceptance releases the three below-mark generations, and those epochs are
  not probed again.
- **Trade-off.** 256 distinct unaccepted epochs can block probing of further
  new epochs until the mark moves. This is fail-closed denial, which the spec
  already places outside these bounds ("bounds limit work, not a relay's power
  to deny service").

**R2, mirror kept with its mark.**
- Parking now closes only the transport subscription. The mirror track, its
  open groups, the C1 handle, the mark and the budget all stay, so re-listing
  continues the same mirror groups. W2 is the inverse of Q3: the consumer
  holding the original mirror group receives frame 1 after removal and
  re-adding.
- A frame is marked only in the same synchronous step that mirrors it.
- The reopen budget (6 per name per 60 s) is now epoch-scoped, in
  `EpochState.reopens`. A live handle reopens uncharged. A handle that a
  failure retired reopens only through C1's charged `track()` or
  `retry_wait`.
- W2b covers failure → charged; park/re-add → uncharged; failure → charged;
  6 reopens → `reopen_rate`. It also passes on the old code, being coverage
  rather than a defect regression. Persistence across a session replacement
  holds by construction and is not separately exercised.
- The parent should confirm this is the removal contract: removal parks the
  transport only, and the mirror persists for the mark's life.

**R3, pending connections.**
- `connect(epoch, signal)` is owned and cancellable. The deadline and close
  abort it, and `followConnector` closes its Following on abort (W3b).
- At most one connector call is outstanding. No new probe starts while one is
  pending, and a remote that resolves late is closed. The probe task itself
  settles at the abort.
- W3 (inverse of Q1): 20 timeouts with a connector that ignores the signal
  leave 1 outstanding call and ≤1 task. `close()` resolves at once, and no
  callback fires afterwards.

**R4, publisher pending work.**
- **Manifest.** One write in flight, and further refreshes and track changes
  coalesce into one pending write. W4 (inverse of Q2): 200 ticks behind a held
  seal leave ≤2 tasks, then exactly one coalesced write. Retiring with one
  write held and one pending causes no new seal and settles.
- **Media.** Admission counts active plus draining copies, where draining
  means rotated out and aborted but its queued write is still in the pinned
  pump. The oldest active copy is aborted to make room, and if every slot is
  draining the group is refused (`pending_limit`). W4b: 100 paced groups
  behind a held seal leave copies ≤32 and tasks ≤36, with one seal.

## Round 4: repair for re-review 111ef5cd (mjolnir-rurh.9.6)

The only change is the media pending-work accounting in `EncryptBridge`,
plus comment corrections. C1, the manifest code, the owned reader, the pins
and the accepted key-cache, mirror and connector code are unchanged.
Evidence: `logs/c2-bridge-r4.log` (node 124/124, bun 167/167, tsc 6.0.3
strict 0) and `logs/c2-r4-redgreen.log`.

**Cross-pump accounting.** Copy capacity now belongs to the published semantic
track for the generation's life, as `Published.permits`, not to a pump.
- **Taking a permit.** A copy takes its permit before its protected group is
  allocated.
- **Releasing it.** The permit is released only in the copy task's `finally`,
  after its awaited pinned write has settled. It is not released when the copy
  is removed from a Map.
- **Replacement.** On removal or replacement, the old pump's copies are
  aborted, so a queued write is rejected before nonce admission, and they keep
  their permits until they settle.
- **Admission.** Admission counts all permits. It aborts the oldest active
  copy of the current pump to make room; if every permit is still draining,
  the group is refused (`pending_limit`).
- **Retire** aborts every track, so no seal starts, and awaits every copy task.

`load.copies` now reports all unsettled copies across current and replaced
pumps, and `load.active` reports the current pump's copies.

**Regressions.**
- **W5 (inverse of P1).** 80 replacements behind a held seal: copies reach
  exactly 32 and never exceed it, tasks peak at 35 (≤ cap + 4), and excess
  groups are refused. After release, permits return to 0 and tasks to ≤2, and
  a new group is admitted and sealed.
- **W5b.** Retire while only replaced copies are draining: no new seal, and
  copies and tasks reach 0.
- **Red on 8782e100.** W5 had 37 tasks at replacement 33, still growing. W5b
  had `load` reporting 0 copies with 13 tasks pending.
- **Reviewer probes.** P1 now fails (32 copies, 35 tasks). P2–P4 pass.

**Comments corrected** as the review asked:
- the file header now states the precise ownership/close contract, including
  the one tolerated uncooperative connector promise;
- `#gens` describes non-evicting retention;
- `#applySnapshot` and `close()` describe transport-only parking and the
  `connecting` exception.

## Integration (a): product bridges over a real moq-lite session (2026-12-02)

**Harness.** `clients/call-crypto/lite06.pinned.test.ts`, with evidence in
`logs/c2-lite06.log` and the full suite in `logs/c2-bridge-r5.log` (node
124/124, bun 171/171, tsc 0).
- **Topology.** The product `EncryptBridge` publishes into an origin served by
  pinned `accept()`. The reader-side origin is filled by pinned `connect()`,
  and the product `DecryptBridge` follows it through `followConnector`.
- **Session.** `connect`/`accept` run the actual lite codec (setup, announce,
  subscribe, TRACK_INFO, groups) at negotiated ALPN `moq-lite-06`, with
  `moq-lite-07-wip` as the control. They run over the pinned in-memory
  transport pair (`net/src/mock.ts`).
- **Not covered.** QUIC/WebTransport and a relay process are not exercised.
- **Imports.** `connect`/`accept`/`createMockTransportPair` are imported from
  their pinned module paths (not re-exported at the package index); test-only.
- **Polyfill.** `test-writable-signal.ts` is a test-only polyfill for WHATWG
  `WritableStreamDefaultController.signal`. The pinned mock uses it; Node and
  browsers have it; local Bun 1.3.14 lacks it (upstream pins Bun ≥ 1.4).
  Product code does not use it.

**Results.**

| Test | What it shows |
|---|---|
| L1 (lite-06) | Wire introspection: the reader session decodes TRACK_INFO timescale **1000** for the protected scale-less track. The bridge reports `metadata_difference` with fields `["timescale"]` only. The local mirror is built from the authenticated manifest (timescale **null**). Same-group indices 0..2 deliver in order. |
| L2a (lite-06) | C1 tracker windows: data **0** (the manifest's null), clock **120** (1000 scale), on the real session. The window is never inferred from TRACK_INFO. |
| L2b (lite-06) | A superseded group expired by the transport is reported `group_ended` and charges no C1 budget. |
| L3 (lite-07-wip, control) | No wire timescale, no difference, delivery. |

**Two product bugs found and minimally fixed in `bridge.ts`** (red on
`52620b58`, green here):
1. **Mirror timestamp.** The decrypted frame carries the transport's
   timestamp (lite-06: 1000 scale for a scale-less track). Writing it into the
   authoritative null-scale mirror threw `TimestampMismatch`, and the bridge
   then treated that as a track failure and looped resubscribes. The fix
   computes the timestamp in the mirror's own timescale before the C1 gate:
   - null → `Timestamp.unscaled(groupKey)`, the pinned convention;
   - timed → `Timestamp.as` conversion;
   - otherwise the frame is refused unmarked (`frame_refused` with result
     `timestamp`).

   A frame is therefore still marked only together with its mirror write.
2. **Group errors charged as track failures.** Every non-cancellation group
   error was charged as a track failure. At this pin `remote error: 52` is
   `StreamCode.Old` (0x34), "group exceeded the subscription max delay
   budget", a group-scoped expiry. Charging it would exhaust the 6/min C1
   budget during normal skipping. Now only authentication/identity failures
   (track-terminal at this pin) are track failures; any other group error is
   `group_ended` for that group. This also explains A3's uninvestigated
   token-only `remote error: 52`.

Diagnostic added: `DecryptBridge.trackWindow(name)`. No other accepted code
changed.

**Observation for the parent (affects the I8 120 ms window and C2 impairment
validation).** At this pin a group superseded by a newer group is expired by
the net layer's subscription delay budget (`StreamCode.Old`), both at the
publisher's local subscription and at the session hop, even 2 ms behind on a
timed track with a 60 s `delay.max`. In this harness, the reader's reorder
window therefore never sees a late older group: the transport drops it first.
I8's shaper measured the window on a userspace queue, not through this
subscription path. Whether real reordering reaches the window, and which
`delay` subscription settings the product should use, needs a decision. That
belongs with C2 impairment validation and was not investigated further here.

## C5 prep: lowered key-budget harness (2026-12-02)

**Harness.** `clients/call-crypto/scripts/lowered-budget.sh` and
`clients/call-crypto/c5/budget.lowered.test.ts`, with evidence in
`logs/c5-lowered-budget.log`. These are test-only and change no product code
or main `node_modules`.
1. The script verifies the main pinned tree against the lock and copies it to
   the gitignored `lowered/`.
2. It patches only the two `@moq/e2ee` `limits.ts` lines, after checking their
   exact pinned text: `MAX_INVOCATIONS 2**24 → 16` and
   `MAX_PLAINTEXT_BYTES 2**36 → 4096`.
3. It copies the product sources byte-identically, logging their sha256, runs
   the tests there, and re-verifies the main tree.

**Results.** 5/5 pass. Negative control: the same harness built with the real
values fails all 5.

| Test | What it shows |
|---|---|
| K0 | The lowered constants are live in the harness only. |
| K1 | Publisher seal-invocation exhaustion: 16 groups delivered and marked, 4 later groups refused (`Failure:exhausted`), no C1 charge, retire settles. |
| K2 | Byte exhaustion: 4 × 1000 B delivered, 2 refused. |
| K3 | Reader-only open exhaustion. Replays across park/re-add spend opens while the publisher stays in budget. A later authentic group is refused before AES-GCM, nothing is marked or mirrored, and nothing is charged. |
| K4 | A spent probe key stays spent across 18 re-announcements: 16 `probe_failed`, then `probe_ended`, on one generation binding. This confirms R1 with real counters. |

**Observations for the parent (no code change; bridge frozen under review):**
- **Time to exhaustion at the real constants.** 2^24 seals or opens per
  semantic key per generation is about 6.5 days of 30 fps video, about 3.9
  days of 20 ms audio, and about 194 days of 1 Hz manifest refresh.
- **Exhaustion is silent today.** The bridge reports it only per group
  (`group_refused` / `group_ended`, `Failure:exhausted`), so long calls go
  quiet. The page needs to surface it and mint a new generation before
  exhaustion (a C4/page concern).
- **In-process artifact.** A publisher's abort with its own `Failure` reaches
  the reader as the same object. On the reader it is correctly `group_ended`
  and uncharged, so K3 asserts reader-only exhaustion explicitly.

## Repairs for integration review fdb3eccd (mjolnir-rurh.9.7)

C1, the manifest code, the owned reader and the pins are unchanged.
- **Evidence:** `logs/c2-r9.7-redgreen.log`; `logs/c2-bridge-r6.log`
  (`scripts/test.sh`: node 126/126, bun 181/181, tsc 6.0.3 strict 0); and
  `logs/c5-lowered-budget-r2.log` (5/5 with the repaired bridge).
- **C5 test change:** the K3 helper also accepts `track_exhausted`. That is
  the new reader semantics; publisher refusals are unchanged.

**R1, group errors.** Errors are classified by type, never by message:
`classifyGroupError` returns `auth`, `exhausted`, `old` (net `Error.Stream`
with `StreamCode.Old` 0x34), `oversize` or `transport`.
- **`auth`** goes to C1 `trackFailure` as before. Its mirror group stays open,
  because a charged resubscription may continue that same group above the
  mark.
- **`old`, `oversize`, `transport`** abort only that local mirror group with
  the error, so held readers wake. They record the key as ended (bounded at
  128) so it is never re-opened, report `group_ended` with its `cause`, and
  charge nothing. Other groups and tracks stay valid.
- **`exhausted`** aborts the mirror group, reports `track_exhausted`, and
  closes the subscription. The name is added to `EpochState.exhausted`; later
  starts and reopens in the epoch are refused (`exhausted`), with no charge.
  This is permanent because a generation's spent key is never rebound.

The mirror group is now acquired **before** the C1 gate (`#mirrorGroup`), so a
frame is marked only if it has a group to be written to.

**R2, unrepresentable timestamps.** The pinned checked conversion's RangeError
is caught in `mirrorTimestamp`. That one frame is refused (`frame_refused`
with result `timestamp`) before the gate, and later valid frames of the same
group continue with their real authenticated index (G3: frame 1 marked and
mirrored).

**R3, test shim.** `test-writable-signal.ts` now aborts the controller signal
synchronously when abort is requested through `stream.abort()` or
`writer.abort()`, before waiting on an in-flight write, as WHATWG
WritableStreamAbort does. `writable-signal.test.ts` is a direct pending-abort
control that runs on both runtimes:

| Runtime | Result |
|---|---|
| Node native | 2/2 pass |
| Bun 1.3.14 with the repaired shim | 2/2 pass |
| Bun with the reviewed shim | 2/2 fail: abort pending, write pending |

Aborts originating inside `pipeTo` are not covered. No Bun ≥ 1.4 is
installed (mise has 1.3.14; `~/.bun/bin` has 1.3.3).

**Red/green on 774a041e.** Seven tests fail on the reviewed code:
- G1 × 4 (old, transport, forged "52" text, oversize): the held reader stays
  pending;
- G2 (exhausted);
- G3 (overflow);
- L2b, strengthened: a frame is delivered before a REAL session `Old` expiry,
  and the test asserts the typed `old` class and that the held mirror reader
  wakes.

G3-unscaled and G4 (a typed authentication failure with a forged "52" message
is still charged) pass on both: they are coverage controls for behaviour that
was already correct.

## Integration (b): product bridges in a real browser over real QUIC (2026-12-02, Framework)

**Harness.** `clients/call-crypto/browser/` (`main.ts`, `vite.config.ts`,
`drive.mjs`, `run.sh`), with evidence in `logs/c2-browser-wire.log`.
- **Bridge:** the accepted `bridge.ts` at `304d0397`, unchanged (sha256
  `921195a8…`).
- **Relay:** disposable `moq-relay` at moq 4a6f52248 plus the product
  `mjolnir_relay` web decider, run as the prebuilt keyframe-lane `harness`
  binary (sha256 `e30cbee5…`). Nothing was built.
- **Page:** a Vite dev server over a `git archive` of the pinned JS with a
  frozen-lockfile install, using WebCodecs only (no libav).
- **Browser and media:** Chromium 158, synthetic canvas plus oscillator.
- **Playwright fallback.** It is justified twice over: `preview_status`
  reports `available:false`, and the relay's QUIC loopback on the Framework is
  unreachable from the Mac preview browser.
- **Trust.** The reused binary predates the ≤ 14-day certificate fix, so
  certificate-hash pinning is refused. The errors are quoted in the log; trust
  was configured with `--webtransport-developer-mode` after two quoted
  failures.

**Product run** (default negotiation = **moq-lite-06** over WebTransport): PASS.

| Check | Result |
|---|---|
| Join | 42 distinct painted frames, 127 decoded, audio peak 439.45 Hz |
| Late audio | The first applied manifest had no audio; a later one did |
| Wire TRACK_INFO vs manifest | `metadata_difference ["timescale"]` for the scale-less `data` track (wire 1000, authenticated null); C1 window for `data` = 0 |
| Periodic refresh | 3 manifests applied in 3 s |
| Reconnect (make-before-break) | **Same epoch re-accepted** (`accepted` ×2) through a new session; 74 new frames and 440 Hz after it |
| Opaque scan | The token-only tap read 298 ciphertext frames from all 5 physical tracks with **0** marker hits (display name, `DATA-MARKER`, `bridge.tracks`, `catalog.json`, `timescale`, `maxAgeMs`, `"video"`, `"audio"`, `displayName`). Only the encrypted path was announced. |
| Retire | Settled; reader got `instance_ended`; 0 new frames afterwards |
| Network | 911 requests, 0 content-key leaks |

**Plaintext positive control** (same relay, media published directly): the
tap found the markers (display name, 31 `DATA-MARKER`, catalog keys), so the
scan detects plaintext. The wire reported timescale 1000 for the scale-less
track.

**Limits.**
- `moq-lite-07-wip` was refused by this relay build (`remote error: 21
  (unsupported versions)`). The lite-07 control remains the in-memory L3.
- One harness-only reconnect bug was fixed before the passing run: the first
  version closed the old session before swapping the connector's origin, and
  a criterion that counted buffered frames hid the failed re-probe. Now a
  second `accepted` and frames painted after it are required.

**Bridge observation for the parent and review (not changed; bridge frozen).**
A session drop surfaces as track-level `remote error: 0` on each media track.
`#runTrack` charges these to C1's per-track failure budget (3 resubscribe
charges per reconnect here). The 9.7 repair classified only group errors. At
6 per minute, repeated reconnects could reach `unavailable_retryable` for a
track. A typed track-level classification, like the group one, is the likely
minimal fix and needs a decision.

**I2 (Firefox → native emitted codec): gated, not measured.** Firefox 148.0.2
(Playwright 1.59.1 matched to the installed firefox-1511) could not open
WebTransport to this relay. Firefox has no developer-mode switch, and
`ignoreHTTPSErrors` does not cover WebTransport certificate-hash rules.
Requirements:
1. A relay whose certificate can be pinned: ≤ 14 days with an IP SAN, valid
   on the run date. The current harness source hardcodes `not_after
   2026-12-03`, so a rolling-date certificate is needed.
2. The native protected reader (H1/H2, native lane) for decode.

The page already exports `window.codecs()` (the decrypted catalog codec) for
that run. Nothing was inferred from the opaque bridge.

## Parent repair of browser review 5a026579 (2026-12-02)

The central track-failure dispatcher now recognizes typed net Session errors
and typed Stream/SessionClosed, ending the instance once through existing C1
pacing instead of spending each track's authentication retry budget. Unknown
errors, Stream/Internal(0), forged message text and typed authentication/identity
still take the existing charged path. Stale handles are ignored before dispatch.
C1, cryptographic limits, generation ownership and exhaustion policy are unchanged.

The browser retire check captures an event offset and active epoch immediately
before retirement. It requires a new matching end event after that offset. Its
pure negative control rejects both reconnect history and another epoch's end.
The driver's trust label now explicitly says developer-mode plus SPKI bypass.
No normal certificate-validation success is claimed.

Validation: full script passed Node 126, Bun 190 and strict TypeScript 6.0.3,
plus the new browser-event unit test (1 pass). Nine session tests cover natural
and delayed manifest callback order, open dispatch by class, existing auth
charges, same-epoch reacceptance, retained generation/mark/mirror and fresh frames.
Against the old 304d0397 bridge, four regressions fail (5 pass); retained raw
output is c2-session-repair-red.log. Green is c2-session-repair.log. An initial
red-harness setup mistakenly expected a package.json here and failed before
running tests; the corrected disposable source copy produced the recorded red.
The real browser proof has not been rerun on this repair. Fresh review remains
owed on .9.8; Firefox/native/I2, real trust and full C5 remain separate gates.
