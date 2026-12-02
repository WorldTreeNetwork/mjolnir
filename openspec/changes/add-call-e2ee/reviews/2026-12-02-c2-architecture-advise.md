# C2 architecture re-review — exact 24ba20ef atop 25283b4e

> **ADVISE:** accept
> **READER:** Codex / gpt-6-astra, fresh user-appointed review sub-agent
> **SPAWN:** user-appointed fresh reader session; no further delegation
> **CONTRACT:** 24ba20ef5f90144b02400d64b39241f55515d35b atop 25283b4ea765db34ea21013479b40a4db7731d96
> **FOLLOW-UP:** mjolnir-rurh.9.5 (left open as requested)

Accept the narrow C2 architecture boundary. This supersedes the send-back in
2f0c590d at this path: R1 ownership and R2 normative null-timescale wording are
resolved. Accepted C1 (2f16eac7 / review 1173bf81) is unchanged. I2 remains a
separate codec-policy gate. This is not C2 implementation, browser/native
integration, release, pin-change, publication or deployment acceptance.

## Evidence

Read the updated brief, owned-reader repro/log, prior review, C2 task handoff,
group-order spec, design D6 and ADR 0017. Independently ran the exact committed
c2-owned-reader.ts with Bun 1.3.14: OWNED-READER PASS, process exit 0. The
24ba20ef handler attaches before cancellation and fixes the unhandled rejection.
Full indices 0..4, resume 2..4, concurrent groups A0/B2 then A1/B3, same-group
busy without consumption, cancellation while waiting, authentication refusal,
count-mismatch refusal, cap refusal, recvGroup overlap and same-consuming-generation
resubscription all pass. The count mutant increments the observation count;
it demonstrates the guard, not an actual second library read.

Used /tmp/mj-c2-architecture-4c77a78a with local workspace imports and existing
cached dependencies; byte-compared 1028 extracted JS files against moq
4a6f522483168ace392718d68b58a402533c897d in /tmp/moq-hist. Inspected public
net readFrameIndex and e2ee group.ts:157–198 / track.ts:164–204: one raw read,
that index used for the nonce, one protected result per raw group at this pin.
The adapter invokes no internal hook; internal library implementation calls are
not adapter API usage. No Framework, browser, remote job or production run.

Additional disposable local probes passed with exit 0: default cap admits 128
live groups, refuses group 129, and close empties the set; undefined, negative,
fractional, overflow and NaN indices fail closed and clear the slot. The latter
uses a fake protected reader to isolate adapter validation, not to claim crypto
conformance. Initial cap fixture spanned beyond the subscriber delay window and
waited for an unavailable group; stopped it and kept all 129 starts within the
window before the successful run. No repository source was changed for probes.

## Accepted boundary

The brief's Round 2 explicitly adopts the prior review's Minimal boundary block.
That includes exclusive raw/protected ownership, no raw read/skip bypass, one
slot per exact consumer, private one-to-one recvGroup pairing, and 128 active
readers per track independent of the policy's 128 remembered starts. Read and
recvGroup overlaps refuse busy before touching state or consuming data. A read
owns its slot through authentication, copy and finally cleanup. Only a successful
authenticated frame with exactly one raw observation and uint32 index exposes
{index, timestamp, plaintext}. Cross-group indices cannot overwrite each other.

Cancellation invalidates the operation epoch before handle cleanup; late results
cannot expose an index or update policy/mirror. End/error/cancel/refusal discard
observations; close releases slots/live entries. Resubscription replaces transport
state while retaining the consuming generation, tracker, mirror and key budget;
C1 handle authority must be checked again before synchronous deliver/mirror commit.
Pin/API conformance mismatch blocks use until reviewed. The brief's fallback (a)
is a proposed migration, not permission to silently change the pin or use a
mismatched adapter. The repro is evidence for this contract, not a production
resource-lifecycle implementation or complete pin-mutant suite.

The change spec's group-order requirement now normatively says null-timescale
media uses window 0, with no inference from TRACK_INFO/timestamps; D6 and ADR 0017
repeat it. Equal-group increasing-index continuation and retained mark/mirror
rules remain intact. Positive authenticated timescales retain provisional 120 ms
and the existing impairment-validation obligation.

## Explicit implementation obligations retained

These remain owed by C2; none is claimed complete by this architecture accept:

- Cancel after raw observation and during decrypt; fence pending recvGroup and
  old/new transport overlap; end, network/authentication/identity/oversize/exhaustion
  errors; dispose slots and live handles on every terminal path. The repro's
  close-based release does not establish automatic EOF/error cleanup.
- Two subscriptions/tracks, same-start reoffers, reentrant calls, skipped
  pre-resume and policy-refused frames followed by continuation; missing/double
  raw reads, wrong association and pin mismatch fail closed. Preserve bounded
  pairing and consumer state on failures as well as success.
- Manifest index 0 then 1, index 1 alone after resume, invalid first JSON then
  valid second JSON, same-group reoffer, old/duplicate groups and newer invalid
  snapshots: no rescue/replacement or partial application. Only valid index 0
  applies, without waiting for EOF; authentication acceptance is separate from
  snapshot validation. Keep v1 map, 16 KiB/32-entry, duplicate/name/type/range/
  extra-field checks, atomic application and newest-valid ordering.
- Null versus relay 1000 keeps null metadata, window 0 and metadata_difference;
  increasing indices in the same group still work. Positive scales convert
  safely in integer group units; existing tracker windows are not silently reset.
- C1 opaque handles, performance.now clocks, charged track start, bounded
  announcement reconciliation, periodic/late tracks, duplicate suppression,
  teardown and no relay-bound plaintext origin/stats/echo remain required.

Full browser/production bridge proof is not a prerequisite for this narrow
architecture acceptance. Actual adapter impairment/playback, native integration,
I2 codec policy, rekey and release gates remain open; N3 stays with C4. No bead
closure, task-completion checkmark, product edit or dependency change accompanies
this review. Prior detailed requirements remain available in 2f0c590d.
