# C2 product re-review — exact 8782e100

> **ADVISE:** send-back
> **READER:** Codex / gpt-6-astra, fresh user-appointed review sub-agent
> **SPAWN:** user-appointed reader session; no delegation
> **CONTRACT:** 8782e100b7d5f899a78ca8e531de4a5e9a969896; prior review 23db37c9
> **FOLLOW-UP:** mjolnir-rurh.9.6 remains open

**SEND-BACK at the code stage:** R1–R3 are repaired under the parent's recorded
transport-only parking decision. R4's manifest path is repaired, but its media
work bound still fails across local track replacement. C1, manifest encoding
and dependency pins are unchanged; their acceptance is not reopened.

## Required correction: R4, P2 — draining copies escape across pump replacement

`clients/call-crypto/bridge.ts:290–300` detaches the current pump, calls
`finish()` on each copy and moves it to that detached pump's draining set.
`#added` at 283–287 installs a new pump with empty counters. Both admission at
314–321 and `load` at 203–206 count only the current pump. The old copies remain
in `Tasks` and in the protected track's serial write queue until encryption
progresses. `finish()` does not cancel their already queued writes.

Independent **P1**, using actual pinned crypto/net origins and public
`removeTrack`/`createTrack`, holds encryption and replaces the same local video
track 80 times, with one group per replacement. Result:

```
names: 1, copies: 0, tasks: 83, started seals: 2
```

The two started seals are on separate protected tracks (media and manifest).
There is no name churn or forged diagnostic involved. The finite 32-copy bound
has been bypassed by resetting the pump's accounting; another replacement can
add another pending copy. Retirement still settles after the gate is released.
This is a pending-work/memory defect, not evidence of a retirement seal escape.

Keep admission/accounting for unresolved copies at the lifetime of the
published semantic track, including every detached pump. Cancel removed work
as appropriate, but retain its charge until it actually settles. Extend W4b
with held-encryption remove/re-add cycles and assert actual pending tasks as
well as diagnostic copies. An inverse of P1 must fail on this reviewed commit
and pass after repair; unchanged W4b alone cannot close this finding.

## Repairs accepted in this pass

**R1 — generation accounting.** `#generation` reuses accepted/known consumers;
only below-mark entries are released. At 256 reusable unaccepted entries a new
epoch gets `probe_refused` before `connect`, without evicting a spent consumer.
V8 independently passed: real bad-tag opens reuse one generation after cache
saturation. W1 independently passed: acceptance releases below-mark consumers
and they are never probed again. Accepted state is held separately, so the bound
is 256 probe generations plus at most one accepted generation. Saturation may
deny further new epochs until an existing retained epoch authenticates and
moves the mark; this is the explicitly accepted fail-closed tradeoff.

The module-private `WeakSet<InstancePolicy>` rejects a second bridge permanently
for that policy, including after close (independent **P3**). It holds weak keys,
not a strong growing list of policies. A caller retaining a policy cannot use
close/recreate to rebind spent keys. This is exclusive ownership for the
policy object's life in this module instance, not a global credential/key
registry across separately created policies/pages. Keep the policy and bridge
paired for that life; close is terminal. That matches the scoped contract and
does not introduce a new C1 reset operation.

**R2 — actual mirror and reopen budget.** W2 independently passed with a
consumer holding the original mirror group: after park/re-add it receives
frame 1 following frame 0. Parking closes transport only, leaving producer,
open groups, handle and marks intact as the parent explicitly confirmed.
`EpochState.reopens` survives session teardown. Independent **P2** spends six
reopens, closes the actual raw manifest subscriber, observes a second acceptance
of the same epoch, and confirms the seventh park/reopen is refused. This supplies
the targeted session-replacement proof missing from W2b, not a full reconnect
matrix. W2b independently passed: authentication failures before/after parking
remain charged to C1; a dead handle goes through charged `track()`/retry rules.

Retention claims must remain precise: C1 bounds admitted names and replay-start
records; the bridge bounds its open-mirror-group map at 128 and finishes older
entries. That is **not** a bound of 128 total buffered groups or a hard plaintext
byte limit. The pinned net track owns a separate cache. Its `cache.ts:1–16`
explicitly has no JS byte capacity, has a 30-second idle expiry, and protects a
live track's latest group from idle eviction. Completed groups can remain cached
past deletion from the bridge map; a long-lived current group can retain its
history. Transport parking must not be described as releasing this history.
These are inherited pinned-buffer semantics, not a reason to silently reset
mirror/mark or reopen the accepted pin. A production byte-budget claim needs
separate evidence/policy; this pass accepts the repaired identity/cardinality
contract only. Epoch release/bridge close closes the mirror producers.

**R3 — connectors.** W3/W3b independently passed. Probe timeout and close abort
the connector signal; `followConnector` closes the actual Following while
waiting and releases it when its returned consumer closes. An uncooperative
connector occupies the one `#connecting` slot until its original promise settles;
no later probe starts, and a late returned remote is closed. After bridge close,
`#kick` and `#emit` fence policy/report work.

The precise close contract is narrower than the file header's “every
asynchronous task ... settles”: `close()` can resolve true while the one
uncooperative callback remains outstanding (`load.connecting === 1`). It settles
bridge-owned probe/read tasks, not arbitrary callback work. Late cleanup still
runs; no user report/policy/mirror action runs. A connector must honor abort to
release resources inside it. Correct the blanket comments when repairing R4;
do not claim JavaScript cancellation of an arbitrary promise. The bounded
exception is explicitly stated in `DecryptOptions.connect` and is acceptable.

**R4 — manifest half.** W4 independently passed: one in-flight manifest write
and one pending flag; retire prevents the pending write from sealing. Independent
**P4** additionally holds a refresh seal, removes video, requests 200 refreshes,
then releases: exactly two seals occur, and the real decrypting reader applies
the latest complete audio-only snapshot. Pending work captures the current
snapshot when admitted, not an old snapshot per tick. W4b bounds active plus
draining copies within one pump, but P1 shows its missing lifetime dimension.

## Evidence and limits

Independently ran `clients/call-crypto/scripts/test.sh` on the exact reviewed
product sources: verified 1,379 pinned files; **Node v26.3.0 124/124, Bun 1.3.14
165/165, TypeScript 6.0.3 strict exit 0**. Local log is
`2026-12-02-c2-r3-local-suite.log`. Four independent pinned-stack probes and
output are adjacent (`2026-12-02-c2-r3-probes.ts`, `.log`). P1 asserts an observed
defect; a passing P1 is not product acceptance. P2–P4 assert repaired behavior.
No production code, C1, manifests or pinned dependency files were edited.

Inspected builder red/green evidence without rerunning its old-source shim.
B's W2/W2b failures were shim-caused; B2 corrects this. W2b passes old code and
is coverage, not a newly fixed defect. Q3/Q4 timeouts on repaired code are
obsolete observation assumptions, not additional proofs. The independently
passing V8/W1/W2/W3/W3b/W4/W4b are meaningful local evidence for the paths they
exercise; they do not establish all lifetime paths or real transport behavior.

Stale comments also remain: `#gens` still describes LRU rebinding, and
`#applySnapshot` still says parking closes the mirror track. Implementation and
parent decision supersede those comments; align them in the repair.

## Handoff

Keep `mjolnir-rurh.9.6` and C2 open. Repair the cross-pump pending-work bound and
its diagnostics, add the focused inverse regression, then fresh-review that
change. Parent parking decision is resolved, not another approval request.
Real-wire/lite-06 behavior, browser/native media and impairment integration,
I2 emitted-codec policy, C5 exhaustion/tamper remain separate gates. No
Framework work, Grok-owned/native work, product fix, closure, pin publication,
release or deployment was performed or approved.
