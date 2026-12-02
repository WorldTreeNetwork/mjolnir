# C2 product re-review — exact 5f6fac0c

> **ADVISE:** send-back
> **READER:** Codex / gpt-6-astra, fresh user-appointed review sub-agent
> **SPAWN:** user-appointed reader session; no delegation
> **CONTRACT:** 5f6fac0cda4fb6754856002b4aca54da2cdd18b6, prior review c17cba40
> **FOLLOW-UP:** mjolnir-rurh.9.6 remains open

**SEND-BACK at the code stage.** F4 dependency integrity and F5 manifest encoding
are resolved. F1/F2 cancellation is substantially repaired, but pending-work
bounds remain incomplete. F3's eviction and parking choices cannot be accepted
as budget/mirror preservation. C1 source is unchanged by this repair. This is
not whole-C2 media acceptance; I2, C5, browser/wire and native gates stay separate.

## Required corrections, in priority order

### R1 — P1: probe eviction resets spent key accounting

`clients/call-crypto/bridge.ts:517–528` deletes an LRU generation at 256 and
later calls `credential.consume` again for that same epoch. The pinned
`generation-internal.ts:36–53,79–85` explicitly says rebinding starts fresh
accounting; `key.ts` spends invocation/byte budgets even on bad tags.

Independent **Q4** performs a bad-tag manifest probe, probes 256 other epochs,
then reoffers that identical bad-tag epoch. It fails authentication again under
a **different consuming-generation object**. This proves the accounting reset,
not exhaustion of the production-sized budget. Waiting 21 minutes or longer
limits rate; it does not preserve a lifetime per-key budget. The prior F3
explicitly disallowed rebinding spent keys as the bounding fix.

Use bounded admission that refuses reentry of discarded identities, or another
reviewed mechanism preserving accounting without unbounded tombstones. Retain
the accepted generation separately as now. Do not solve this by changing C1 or
the pin without the parent decision. Generations themselves have no close API;
closing their probe readers releases transport, but deleting the key-budget
object remains the problem.

### R2 — P1: removal resets the real mirror while its mark survives

`bridge.ts:726–755` finishes mirror groups, closes and deletes the mirror
producer, then allocates a replacement on re-listing. The retained `es.mirrors`
Map identity is not retention of the mirror's content/producer. Spec
`specs/call-e2ee/spec.md:122–138` says the local mirror lives as long as its mark
and equal-group continuation enters the existing mirror. Round-2 finding text
claiming that the mirror state stays is incorrect.

Independent **Q3** delivers group 7000/index 0, removes/re-adds video through
valid authenticated snapshots, and appends index 1 to that same protected
group. The old mirror group is ended; the replacement contains only frame 1;
the original replay mark is retained. V2b proves mark survival and delivery of
a *newer* group, not the required existing-mirror semantics. This matters for
long-lived catalog groups and consumers holding the existing mirror.

Keep the mirror with its mark while parking transport, or obtain an explicit
parent contract decision defining removal as a mirror reset and its recovery
behavior. Do not silently accept the latter as implementation detail. The
separate six-reopen budget is also a contract choice: it skips C1's charged
track-start API. `handle.current` prevents the simple reopen of an already
failed handle, and no direct authentication-failure-budget bypass is demonstrated
here. Still require a combined removal/re-add/failure regression and define
whether its budget survives same-epoch session replacement (currently the
`Media.reopens` array is session-local). Existing accepted C1 remains closed.

### R3 — P1: probe deadline does not release a pending connect

`bridge.ts:531–555` times out and clears the probe, but cannot cancel or settle
`await connect(epoch)`. `DecryptOptions.connect` has no cancellation contract.
Every later probe can leave another connection task pending. `Tasks.settle`
awaits all of them; its 64 rounds are not a time bound.

Independent **Q1** uses the permitted asynchronous connector with controlled
completion and fake monotonic time: after 20 sequential expired probes, all
20 connection operations/tasks remain. `close()` stays pending until the probe
explicitly resolves those connections. Late resolved remotes are closed, which
is good, but does not release never-resolved work or bound its accumulation.

Add an owned cancellable connector contract and verify cancellation releases
its actual subscription/following resource; bound pending connection admission.
A detached Promise.race timeout alone would hide rather than cancel that work.
Test deadline and close while connecting, in addition to the now-passing case
where an owned manifest reader already exists.

### R4 — P2: publisher manifest queue bypasses the advertised work bound

`bridge.ts:341–355` allocates a group/task on every refresh while earlier writes
remain pending. Neither `publisherGroupsPerTrack` nor the current-name limit
bounds `#manifestGroups`, payload copies or the pinned serial pump queue.

Independent **Q2** holds one actual WebCrypto encryption and invokes 200
scheduled refresh callbacks: **202 owned tasks, zero media copies, one started
encryption**. Releasing after retire settles them, but a running publisher can
keep accumulating work indefinitely. Coalesce refreshes while a write is pending
and admit new work against a real pending-work bound. Also audit media-group
rotation: removing a copy from a Map and calling `finish()` queues its completion
behind the held pump; it does not cancel an already queued write. A Map-size-only
assertion is insufficient evidence of bounded asynchronous work.

## Verified repairs and evidence limits

Independently ran `clients/call-crypto/scripts/test.sh`: **Node v26.3.0 124/124,
Bun 1.3.14 159/159, TypeScript 6.0.3 strict exit 0**. Verified 1,379 installed
mode/path/content records before import. Read bridge, owned reader, manifest,
pinned libraries, scripts/lock, new tests, round-2 finding, previous review and
accepted architecture/spec. No product source or dependency changed.

Retirement now fences bridge writes synchronously and aborts tracks, so the
pinned per-track pump rejects queued payload writes before nonce admission and
discards the result of an encryption already in flight. V5/V5b verify no new
payload seals in their tested paths and no held ciphertext reaches the relay;
V5c verifies waiting start wakes and publishes nothing. Note V5b's four later
frames are waiting in the **local** group: the bridge awaits each write. They
are not four enqueued protected-pump writes as its comment says. Pinned source
supplies the queued-write semantics; that fixture alone does not.

Reader ownership now closes actual raw/protected subscriptions and all held
groups, fences late tuples, and cleans failed open state. V3/V3b/V6/V7 exercise
parent cancellation, pending name resolution, reader-stage timeout with no
late decrypt, and no post-close policy/report/mirror changes. The open test
closes before raw subscription exists; it is not proof of all later-open races.
Q1 identifies the remaining pre-reader ownership gap.

C1 admission now precedes metadata/mirror allocation. Lifetime admitted names
are capped at 128 including manifest (127 media names); accepted state and
probe cache cardinalities are bounded. Publisher name admission and media-copy
Map caps are present. These cardinality repairs do not resolve R1/R4.

Manifest Map encoding round-trips `__proto__`, `constructor`, `toString` and
`hasOwnProperty`. Duplicate-key and invalid-entry rejection remains atomic.
The source-pinned archive excludes working-tree/untracked files; staged and
installed checks reject content/path/mode divergence and links. The committed
lock was generated from cache, so it originally established baseline integrity,
not npm provenance. Independently fetched each exact registry metadata record
and tarball via HTTPS, checked tarball SHA-512 against its registry integrity,
and compared **every file path and SHA-256** with the committed lock:

| Registry tarball | Files | Missing/extra/changed |
| --- | ---: | ---: |
| https://registry.npmjs.org/uuid/-/uuid-14.0.3.tgz | 70 | 0 |
| https://registry.npmjs.org/pako/-/pako-3.0.3.tgz | 20 | 0 |
| https://registry.npmjs.org/zod/-/zod-4.6.7.tgz | 840 | 0 |
| https://registry.npmjs.org/@types/node/-/node-26.6.11.tgz | 92 | 0 |

This closes the mutable-cache provenance question against the registry as
observed in this review; it is not an independent publisher signature attestation.
No full reinstall or trust in mutable cache was used for that comparison. The
existing mutant script/log was inspected, not rerun against shared dependencies.

The builder's red/green summary does not show failure reasons. Several new tests
access `load`, `tracks`, or new return values before reaching substantive old-code
assertions; missing diagnostics can explain red. Do not equate all twelve reds
with twelve independent resource regressions. Retained independent Q1–Q4 probes
use real pinned crypto/transport where applicable, controlled connection/timer
boundaries, and actual mirror observations. Their passing assertions document
**defects**, not acceptance. Initial scratch Q2 held name encryption before
start, contaminating subsequent tests; corrected by installing the gate after
start. Initial Q3 awaited the old subscriber indefinitely; the corrected probe
checks the old held group's EOF. Those initial timeouts are not findings.

## Handoff

Run `bun test ./openspec/changes/add-call-e2ee/reviews/2026-12-02-c2-r2-probes.ts`;
retained log is adjacent. Resolve R1–R4 and the explicit R2 contract decision,
then repeat focused proof. No Framework, Grok/native lane, browser, upstream
pin change, closure, release or deployment was performed or approved. I2 emitted
codec policy, C5 exhaustion/tamper and actual browser/wire/impairment integration
remain separately owed; their absence is not the reason for this send-back.
