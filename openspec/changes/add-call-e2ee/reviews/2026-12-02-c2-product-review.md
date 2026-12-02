# C2 product review — 01be6994 + 5ede896c

**Verdict: SEND-BACK at the code stage.** Fresh independent Codex review;
user-appointed review sub-agent, no delegation. Follow-up: **mjolnir-rurh.9.6**.
Reviewed HEAD 01be6994 atop 5ede896c against the current design/spec, ADR 0017,
C2 brief/finding/log, architecture acceptance d5f2abad at 24ba20ef, and accepted
C1 2f16eac7 / 1173bf81. C1 source is unchanged; its acceptance is not reopened.
No product fixes, issue closure, deployment, pin change or publication.

## Prioritized findings

### F1 — P1: retirement permits new old-generation seals

`clients/call-crypto/bridge.ts:207–213,237–245`: the detached group pump never
checks retirement; retire finishes tracks but does not abort/close their owned
protected groups or cancel the plaintext readers. At this pin Track.finish
explicitly allows existing groups to keep receiving writes. Broadcast close and
route withdrawal do not revoke these held producers.

**Reproduced R5:** start video, write one frame into an unfinished group, allow
its encryption to settle, call retire, then append a new plaintext frame to that
same local group. Instrumentation of WebCrypto observes **one new AES-GCM seal
after retire returned**. This is newly supplied plaintext, not a buffered tail.
It violates the existing retirement scenario. C4's multi-party handoff proof is
still a later gate, but cannot excuse this defect in C2's retire implementation.

Repair must own/cancel local subscribers and all group tasks, fence after awaits,
and stop pending/new old-generation sealing. Also retain and release the
Following handle created by activeBroadcast (lines 77–84): it is currently lost,
and retiring while start waits for a missing local publication cannot wake that
wait. Guard start/createTrack continuations against retirement. Bound publisher
live group work; the detached task at line 207 has no application cap.

### F2 — P1: parent close does not cancel its owned reads; probe timeout leaks work

`owned-reader.ts:118–121` closes only Broadcast.Consumer. Pinned net
`broadcast.ts:707–711` releases a broadcast reference; it is not an owned-track
cancellation operation. ProtectedReader keeps no registry of opened tracks.

**Reproduced R3:** after reader.close(), an existing OwnedGroup still returns
buffered authenticated index 0/plaintext and its track's live set remains 1.
**Reproduced R6 at the actual bridge:** a manifest group waits without a frame;
the 1501 ms timeout fires. No raw subscriber close occurs. Supplying a frame
later still invokes decrypt. `probe.done` prevents policy acceptance afterward,
but does not release the old read, subscriber or crypto work. Repeated timeouts
can retain parked operations while later probes proceed. The existing P tests
exercise group/track close, not this parent-close route.

Repair must make reader.close own and cancel all tracks/groups and an in-flight
open, including raw subscriptions created before open rejects. Re-check closure
after async name/subscription resolution. Probe end/refusal/timeout/bridge-close
must release the manifest handle, its live groups and all pending work. Preserve
the consuming generation and accepted-epoch budget across legitimate retries.

### F3 — P1: per-snapshot and C1 limits do not bound bridge lifetime state

`bridge.ts:498–524` writes es.meta and creates the mirror **before** C1 track
admission. Neither is removed on refusal. **Reproduced R2:** five valid snapshots
of 32 fresh names each produce **160 listed local mirror tracks**, while C1
correctly holds only **128 tracks including the manifest**. The sequence can
continue. These are valid individually bounded snapshots, not malformed input.
A holder or a relay replaying previously valid snapshots can exercise the path.

Two related source-confirmed holes require the same bounded-lifetime audit:

- `#epochState` (346–359) retains a new generation for each connected probe,
  before authentication. Failed/timed-out higher epochs are never removed;
  acceptance deletes only lower epochs (435–440), and close never clears the
  map. A 12-per-minute probe rate is not a lifetime memory bound. The C1
  256-record bound does not bound this independent map.
- Publisher `#tracks` retains every historical semantic name, while its only
  name limit checks current `#listed.size` (170–179). Rotate removed names and
  the producer's claims/track map grows. Existing-name events also start another
  pump at 183; suppression protects producer-name reuse, not duplicate work.

Admit before allocating mirrors/metadata; cap remembered names and tasks over
an epoch's lifetime. Retain marks and key budgets for accepted epochs without
silently resetting them. For probe generations, specify bounded admission or
safe retention/eviction semantics; simply rebinding a previously spent key is
not a budget-preserving fix. Show rejection before allocation at every cap.

### F4 — P2: dependency script records a hash, but never verifies one

`clients/call-crypto/scripts/pinned-deps.sh:12–28` checks moq HEAD and tracked JS
diffs, then trusts arbitrary bytes in three pre-existing cache directories.
There is no expected content hash/integrity comparison. Git diff also does not
reject untracked JS files, although cp copies them. No fresh-checkout acquisition
or lock/bootstrap path is supplied for the external moq checkout and caches.

**Independent cache mutant:** copied the script and cache packages into /tmp,
appended a comment to uuid's dist/index.js, and ran with BUN_CACHE pointing to
that private copy. Exit **0**; it printed the same package versions/licenses and
a new tree hash `1f003b4af9ba283317dad004d7d05703bb4fb6771f6c19859809310611302d2a`.
The unmodified cache gives the recorded baseline
`2d6c6b1c9d93c5b7923f5a4a5593ec09c032312d694b58a5276d60c15b0d294b`.
No shared cache was modified. The script's “fails closed on any pin or hash
mismatch” comment is false for cache content.

Supply a reproducible immutable acquisition/verification path and exact commands
for test and type dependencies. Reject mutations before imports. Record actual
license/notice files for packaged artifacts: the script copies no moq license
texts, only package declarations. This review establishes declared licenses
(MIT OR Apache-2.0; uuid/zod MIT; pako MIT AND Zlib), not distribution compliance.
No upstream publication or pin bump is needed to repair this local tooling.

### F5 — P2: a valid semantic name disappears during manifest encoding

`manifest.ts:86–92` builds a normal JavaScript object and assigns names as keys.
`__proto__` passes name validation but invokes the object's inherited setter.
**Reproduced R4:** a one-entry Map for __proto__ encodes to `{}`. The parser can
accept this name, so publisher and reader disagree on the valid wire surface.
Use an own-property-safe representation and round-trip every permitted name.
This is silent track omission, not evidence of arbitrary code execution.

## Evidence and what remains accepted

Independent local runs on Node v26.3.0 / Bun 1.3.14:

- Node: **123 passed**, 0 failed (manifest and both C1 files).
- Bun: **146 passed**, 0 failed, five product test files; includes the 23 actual
  pinned-library cases. This reproduces the builder's totals.
- Five retained independent observation tests: **5 passed**, 0 failed. These
  assert the defects present at the reviewed commits; a repair should invalidate
  those observations. Files and raw results accompany this review.
- TypeScript 6.0.3: strict no-emit check passes with explicit
  `--allowImportingTsExtensions --types node --typeRoots /tmp/c2-review-types`,
  where node points to cached @types/node 26.6.11. Full command is in the log.
  The shortened logged builder command is not sufficient on this checkout:
  initial reproduction lacked the TS-extension flag and Node types. This was
  a toolchain setup failure, not a newly established product type error.

The product reader really uses public Broadcast.Consumer, wrapping the physical
track subscription, with per-group slots and a one-read count. Pinned source
uses that observed index for AEAD, and tests cover full/resumed indices,
concurrent groups, busy/cap refusal, group cancellation before/after observation
and during decrypt, authentication/identity/oversize/network failures, wrong
physical association, and fake missing/double/invalid observation slots. The
slot mutants are adapter-boundary models, not alternative upstream builds.
The seven builder mutants are reported evidence; this review did not rerun
those mutation edits. The prep's Generation.Consumer.consume was internal;
its earlier “no internal calls” statement, including in the architecture review,
is corrected by the product path and must not be reused as prep evidence.

The parser's closed grammar enforces duplicate JSON keys at both levels, UTF-8
16 KiB/32-entry bounds, name/type/range checks and atomic schema rejection.
ManifestGate plus C1 enforce index 0, no rescue by index 1, and no old/same-group
replacement. Bigint window conversion avoids intermediate overflow; null uses
zero, positive media uses provisional 120 ms, catalog/manifest use zero.
TRACK_INFO comparison is report-only. No source substitution of relay metadata
was found. supportedContext is a helper tested in isolation, not a bridge
constructor check: C3 must demonstrably gate unsupported invite/context versions
before using this API.

C1 callbacks use the opaque subscription/track handles and clocked start API.
Delivery and mirror writes are synchronous. Same-epoch reaccept keeps generation,
gate and mirror; the existing B09 checks replay marks, not the numerical
cryptographic exhaustion budget. Group-level stale callbacks do not write after
session teardown. The lifecycle defects above concern ownership/resource release
and old producer work, not a demonstrated bypass of the C1 delivery gate.

B01 establishes encrypted bytes/physical names on an in-process relay origin,
and B02 late audio/refresh/toggle behavior. Publisher constructor rejects exact
local===relay identity. This is not proof that a different local-origin object
has never been attached to a network session. DecryptBridge has no relay-origin
argument to compare: keeping its local output off a session is an explicit
caller obligation. Page integration must test both paths plus disabled stats/echo
and secret-bearing network requests/reports. No browser/production leak claim
follows from the stand-in-origin test.

A suspected EOF stall was investigated and **discarded**: the pinned local
producer advanced the old group when group 200 was created, and the reader
applied 200 without an explicit finish on 100. The initial scratch assertion
failed; it is not a finding. An initial combined node:test scratch run also hit
Bun's nested-test limitation after that failed fixture; the retained probes use
bun:test and pass as one clean run.

## Finite next proof and stage boundary

For code re-review, repair F1–F5 and run focused regressions: no new old-generation
seal after retire (waiting read, held decrypt/encrypt, queued task and start race);
parent/probe cancellation closes subscribers/groups and settles late work; many
rounds of candidate/name/group churn plateau at stated caps while accepted
same-epoch marks/mirrors/budgets survive; __proto__ round-trips; clean acquisition
and mutable-cache/untracked-source mutants fail closed. Repeat Node/Bun/strict
TS with the exact reproducible toolchain. No need to reopen accepted C1.

After code acceptance, finite integration gates remain explicit: real moq-lite-06
null→1000 TRACK_INFO with authoritative null/window 0 and continued same-group
indices; browser playback and real impairment validation of 120 ms; C3 invite,
origin/secret/stats/echo and self-watch wiring; native H1/H2 and I2 emitted-codec
policy; C4 handoff/retirement convergence; C5 lowered-budget exhaustion and tamper
cases. Their absence alone is not this code-stage send-back. No Framework,
Grok lane, real browser, native run or production system was used here.
