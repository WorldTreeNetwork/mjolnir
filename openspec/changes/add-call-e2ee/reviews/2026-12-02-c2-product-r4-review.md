# C2 final repair review — exact 52620b58

> **ADVISE:** accept — C2 code stage only
> **READER:** Codex / gpt-6-astra, fresh user-appointed review sub-agent
> **SPAWN:** user-appointed reader session; no delegation
> **CONTRACT:** 52620b58c5c96e8ed99d1929cf04fdeec16185bc; prior review 111ef5cdc5f26df52c278fd905cc0f8828ece51f
> **FOLLOW-UP:** mjolnir-rurh.9.6 remains open; no closure or full media acceptance

**ACCEPT at the code stage.** The remaining cross-pump pending-copy defect
identified by the prior P1 probe is repaired. No other concrete regression was
found in this narrow delta. This supersedes the prior send-back for that defect,
not the separate integration gates below. No product source was changed.

## Lifetime and admission

`Published.permits` belongs to the semantic track for the publisher generation's
life. Replacement changes `t.pump`, never the permit set. Admission checks all
unsettled copies before protected group allocation; it aborts the oldest active
copy of the current pump when full and refuses the incoming group if capacity
is still charged. When all copies are draining, refusal allocates no group.
Aborting an active copy does not synchronously free its permit, so the incoming
group can be refused while the aborted copy settles; admission resumes for a
later group. This is the intended finite pending-work bound.

Precision correction to the builder prose: the Set insertion is immediately
**after** `t.out.createGroup`, not literally before it. The capacity check,
synchronous pinned group allocation and insertion have no await or user callback
between them. Inspection of pinned e2ee/net allocation shows no reentrant bridge
admission. This is one synchronous admission segment and cannot oversubscribe;
an allocation failure creates no copy task or permit. The before-allocation
capacity requirement is met, but the statement “takes its permit before its
protected group is allocated” is not literally the implementation order.

Removal/replacement closes the old subscriber and local group readers and calls
`abort`, rather than `finish`, on active protected groups. Already rotated copies
were aborted earlier. Every old copy remains charged until its copy task's
`finally`, after its awaited `writeFrame` resolves or rejects. The pinned serial
write executes its abort check before nonce admission/encryption, so queued old
writes cannot seal when they reach the pump. An already-started seal must settle;
its post-encryption abort check prevents a late transport write.

Retirement synchronously fences new copies and pending manifest publication,
aborts each published track (including writers belonging to detached pumps),
and joins the full task registry. It need not find old copies through the current
pump map. Diagnostics now sum all track permits; `active` counts only current
pump copies, while `tasks` counts all registered pending tasks.

## Independent evidence

All runs used exact 52620b58 product sources and the verified pinned dependencies.
Adjacent logs are named `2026-12-02-c2-r4-*.log`.

- `local-suite`: scripts/test.sh verified 1,379 pinned files; Node v26.3.0
  **124/124**, Bun 1.3.14 **167/167**, TypeScript 6.0.3 strict **exit 0**.
- `green`: W5 performs 80 held-seal replacements, reaches **32 copies / 35
  tasks**, refuses excess, drains copies to zero and tasks to the two live
  listener/pump tasks, then positively seals a fresh group. Retirement reaches
  zero. W5b retires when only replaced copies remain, starts no new seal and
  reaches zero copies/tasks.
- `prior-probes`: independently reran the prior reviewer P1–P4. P1 observes
  `{names:1,copies:32,active:0,tasks:35}` and two started seals; its old defect
  assertion fails as expected. P2–P4 pass (same-epoch reopen budget, permanent
  policy ownership, latest coalesced manifest). An expected red P1 is not a new
  product failure.
- `retire`, with adjacent `2026-12-02-c2-r4-retire-probe.ts`: new independent R5
  repeats 80 replacements, then holds the gate for another 40 ms after retire.
  Retirement remains pending and all 32 detached copies remain charged. Releasing
  the gate joins to zero tasks/copies; seal count stays exactly two, including
  the already-started media and manifest seals. No queued old copy or pending
  manifest starts encryption after retirement.
- `red`: copied the current client TypeScript fixture files to a temporary
  directory, linked verified node_modules, and replaced **only bridge.ts** with
  `git show 8782e100:clients/call-crypto/bridge.ts`. Ran Bun with `-t W5`.
  For W5b explicitly removed `&& b.load.active === 0` from its assertion, so
  the new diagnostic cannot cause the old-source failure. W5 fails at replacement
  index 33 with **37 tasks**; W5b fails with **copies 0 / tasks 13**. These are
  the original accounting defect, not import errors or missing diagnostics.

## Accepted work preserved

The adjacent `hashes` log records SHA-256 for all 14 other tracked client files,
byte-compared against prior review 111ef5cd. C1, manifest, owned reader, test
support, pin lock and verification scripts are unchanged. Only bridge.ts and
its C2 regression file differ in the client directory. The bridge diff changes
publisher capacity/abort handling and aligns comments; the accepted key-cache,
mirror and connector implementations are unchanged. Their acceptance is not
reopened. Pinned file hash verification passed before imports.

The parent-approved mirror/mark identity contract still applies: parking stops
transport but retains the actual mirror and replay state. Cardinality bounds do
not imply a hard byte bound for the pinned net cache. Close still excludes one
bounded uncooperative caller connector promise; the revised comments now say so.
No promise cancellation or hard media-memory guarantee is inferred.

## Separate finite gates

1. Real wire: exercise moq-lite-06 null-to-1000 TRACK_INFO over an actual session
   and verify manifest metadata precedence/reporting; in-process origins do not
   reproduce that transport normalization.
2. Browser/media integration: product playback in supported browsers and native
   cross-directions, late tracks/demand/refresh/teardown, and real network
   impairment with the selected 120 ms media window. Self-watch must wire
   authenticated supersession to retire and fresh-generation resume in page work.
   Framework execution and native H1/H2 remain with their existing owners/Grok.
3. I2: fresh Firefox-to-native fixture recording the **actual emitted codec**
   plus playback; settle the explicit mixed-room codec policy from that evidence.
   No native-presence inference or Firefox media acceptance follows from C2.
4. C5: shared vectors in both browsers and the native suite; actual-adapter
   frame-index/kid/epoch tamper, replay/group-order/continuation tests and bounded
   lowered-budget exhaustion/duplicate-name tests, retaining pinned provenance.

These are already tracked by the parent tasks and remain open; they are not new
C2 code objections. C2 checkbox and mjolnir-rurh.9.6 remain open as instructed.
No deployment, pin publication, product closure, Framework run, native edit or
subagent was performed. Existing native changes and unrelated stashes are
preserved.
