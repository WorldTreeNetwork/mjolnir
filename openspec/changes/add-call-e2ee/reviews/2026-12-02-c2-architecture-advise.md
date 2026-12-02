# C2 architecture review — exact 4c77a78a

> **ADVISE:** send-back
> **READER:** Codex / gpt-6-astra, fresh user-appointed review sub-agent
> **SPAWN:** user-appointed fresh reader session; no further delegation
> **CONTRACT:** 4c77a78a; accepted C1 implementation 2f16eac7 / review 1173bf81
> **FOLLOW-UP:** mjolnir-rurh.9.5

Narrow send-back of the C2 boundary, not C1. The public subscriber/group tap is
viable at the pin, but the brief does not yet specify safe ownership or runtime
failure behavior. N2's proposed sentence is not actually in the spec. Neither
full browser proof nor Firefox/native codec proof is required before accepting
this architecture. No implementation, pin change, publishing, deployment or
closure is authorized by this review.

## Evidence and scope

Read the C2 brief/repro/log, tasks, design, spec, ADR 0017, prior C1 N1/N2 and I8
hook gap. Source inspection used moq
`4a6f522483168ace392718d68b58a402533c897d`, especially
`js/e2ee/src/group.ts:157-198`, `js/e2ee/src/track.ts:164-204`, and
`js/net/src/group.ts:1438-1442,1549-1574`.

The original repro independently passes: full indices 0..4, resumed 2..4,
renumbered ciphertext rejected as `authentication`. I extracted only pinned JS
sources to `/tmp/mj-c2-architecture-4c77a78a`, resolved workspace imports locally
and used existing Bun cache dependencies (uuid 14.0.3, pako 3.0.3, zod 4.6.7).
Bun 1.3.14; no install, browser, Framework load or remote run. Evidence:
`2026-12-02-c2-index-association-probe.ts` and `.log` beside this review.
The added overlap probe is a test of the proposed shape, not product code.

The supplied status shorthand is inaccurate for the parent: `bd show` reports
mjolnir-rurh.9 OPEN and .9.3 CLOSED. Neither was closed/reopened here.
Historical proposal/design/ADR gate statements are superseded by tasks' C1
acceptance footer; this review does not reopen G1/G2 or the accepted manifest
wire format and policy.

## R1 — define one owned read transaction, not subscriber-wide last index

`c2-index-tap.ts:15-20` shares one `Tap` across every raw group returned by a
subscriber. `Group.Consumer.#tail` serializes only that group's reads. The
track-wide crypto pump serializes crypto, not the earlier raw reads. Concurrent
groups can therefore overwrite the tap before an earlier decrypt resolves.
Independent probe: keep group A open at index 0; read B through index 1; then
`Promise.all([read(A,tap), read(B,tap)])` reports
`[{reported:2, actual:0}, {reported:2, actual:2}]`. Both frames authenticate.
This can skip legitimate frames or wrongly advance replay state. Same-group
three-way concurrent reads passed in this run; that is not proof of a safe
adapter lifecycle or cross-group association.

Minimal boundary to put in the brief/design before acceptance:

> The adapter exclusively owns each raw subscriber and protected group consumer.
> Its public group reader returns `Promise<{index, timestamp, plaintext} | undefined>`
> and exposes no raw read/skip bypass. Each protected group has its own observation
> slot and at most one in-flight adapter read; overlapping or reentrant reads are
> rejected before touching that slot or the underlying consumer (no unbounded
> promise queue). The busy interval includes clearing the slot, calling the pinned
> read, awaiting authentication, copying the result and clearing the slot in finally.
> Exactly one observed raw frame must correspond to each successful protected frame;
> only that authenticated result exposes the observed original index. Unexpected
> read count, missing/invalid index, or group association fails closed, with no
> policy/mirror update. Never infer an index from timestamps or renumber a resume.
> Close/cancel invalidates the operation before releasing underlying handles; a late
> completion cannot publish a frame or update policy/mirror. End, error, cancellation
> and skipped/refused delivery discard the observation. Slots are per consumer,
> bounded by an explicit active-consumer limit and released on close; no historical
> frame map or global/subscriber-wide last-index register is retained.

Use a concrete conservative cap (for example at most 128 live group readers per
track, refusing/closing an excess incoming group without dropping marks). The
existing 128 remembered starts is a policy-state cap, not automatically a cap on
live transport consumers. A privately paired FIFO `recvGroup` operation must
associate each protected group object with its exact raw group slot, including
same-start reoffers; do not key a shared slot merely by start. Concurrent
`recvGroup` should likewise be refused or explicitly bounded/serialized.

The tap records the exact index returned to the pinned consumer. Index validity
means an integer in the pinned nonce range 0..2^32-1. Checks cannot by themselves
prove a future library used that index for its nonce: retain the exact pin and
source/API assertions plus conformance tests. Pin-change test failure blocks the
adapter until reviewed; fallback (a) is a proposed migration, not permission to
publish upstream or update dependencies. Zero/extra raw requests returning EOF
must not be confused with a successful indexed frame.

Cancellation needs adapter fencing: the pinned group checks track authentication
failure around decrypt, but `close()` simply closes the raw consumer; unsubscribe
is not a promise that every in-flight successful result is suppressed. Fence
again with the current C1 subscription/track handle before the synchronous
`deliver`/mirror commit. Keep the consuming generation, tracker, mirror and key
budget on resubscribe; replace only transport operation state.

## R2 — paste the N2 exception into the normative contract

The brief section 3 says "recommend" and "adds a sentence", but
`specs/call-e2ee/spec.md:125` still unconditionally converts the media window via
the manifest timescale. Minimal amendment:

> For a media track whose authenticated manifest timescale is null, the reader
> SHALL use a zero group-start reorder window; it SHALL NOT infer a timescale from
> relay TRACK_INFO or frame timestamps. Equal-group continuation above the saved
> authenticated frame index and all retained mark/mirror rules still apply.

Repeat this exception in D6/ADR 0017 so their media-120-ms summaries agree. Zero is
semantically safe for unscaled ordinal starts: it sacrifices older-group
availability, makes no time conversion and does not weaken replay protection.
It does not mean one frame per group or force catalog-like media contents.
Positive-timescale media keeps the provisional 120-ms contract and C2 impairment
validation. A later metadata difference must preserve the existing tracker window
and report `metadata_difference`, consistent with accepted C1.

## N1 and required implementation tests

Keep N1 in the C2 manifest reader, not GroupTracker. State explicitly that a
manifest frame with index other than 0 cannot apply a snapshot, including when
index 1 is the first delivered frame after resume. Once the first authentic frame
of a manifest group is consumed, a later frame cannot rescue invalid JSON or
replace a snapshot; same-group reoffers cannot reset that decision. Report the
violation, retain any already applied snapshot, and do not delay applying a valid
index-0 snapshot waiting for EOF (the relay can withhold/truncate). Instance
acceptance on authentication remains distinct from snapshot schema validation.
Catalog/media multiple-frame continuation remains permitted.

Record these as C2 implementation acceptance requirements; no preimplementation
browser proof is needed:

- Preserve the three original cases; assert full group 0..4, resume 2..4, and
  renumber/authentication failure with no exposure or policy/mirror advancement.
- Interleave two groups at distinct indices and two subscriptions/tracks; test
  same-start reoffers and old/new transport overlap. Assert exact frame/index
  association and live-consumer cap/cleanup. Concurrent and reentrant reads must
  follow the chosen refusal contract without consuming a frame or clearing a slot.
- Cancel while raw read waits, after observation, and while decrypt waits; end,
  network failure, authentication failure, identity error, oversize and exhaustion
  must expose no successful tuple or stale slot. Close then resubscribe with the
  same consuming generation; late old completion must not act on the new handle.
- Exercise a skipped pre-resume frame, a policy-refused authenticated frame and
  continuation afterward. Pin mutants for missing/double underlying reads and
  wrong association must fail closed, not silently consume a following frame's index.
- Manifest index 0 then 1, index 1 alone on resume, invalid first JSON then valid
  second JSON, reoffer after resubscription, older/duplicate groups, and a newer
  invalid snapshot: no partial/replacement application. Keep exact v1 map,
  16 KiB UTF-8/32 entries, duplicate-key and type/range/name/extra-field checks.
- Null-timescale media versus relay 1000 uses window 0, preserves null metadata,
  reports the difference, and allows same-group increasing indices; positive
  scales use integer group units without unsafe intermediate numeric arithmetic.
  Retain atomic validation before subscriptions and newest-valid snapshot ordering.
- Preserve C1 opaque-handle ownership, performance.now clocks and actual charged
  track-start time; bounded announcement reconciliation, periodic/late tracks,
  duplicate suppression, teardown, and no relay-bound plaintext origin/stats/echo.

I2 stays a separate codec-policy gate. A fully specified codec-agnostic bridge may
be built independently; neither its architecture acceptance nor these lightweight
tests establish whole-C2 readiness, native packaging, browser impairment/playback,
Firefox-to-native emitted codec, rekey or release acceptance. N3 remains with C4.

## Disposition

Send back only for the owned/bounded/fail-closed API contract and the actual N2
spec amendment, with N1 and the tests above made explicit in the C2 handoff.
Track in mjolnir-rurh.9.5. A narrow fresh diff review of those document amendments
can accept the boundary before implementation; do not require the full browser
suite merely to accept a fully specified design.
