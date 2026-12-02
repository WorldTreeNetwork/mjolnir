# C2 narrow integration re-review — exact 304d0397

> **VERDICT:** accept the narrow code repair and in-memory protocol proof
> **READER:** Codex / gpt-6-astra, fresh user-appointed review sub-agent
> **CONTRACT:** 304d0397f444732a70f6bfd49ec34f5b29eadc65
> **FOLLOW-UP:** mjolnir-rurh.9.7 remains open; no product or parent closure

No blocking findings in the requested repair scope. This supersedes the three
repair requests in `2026-12-02-c2-integration-review.md` (fdb3eccd, reviewing
774a041e), not its remaining integration limitations. Actual relay/browser,
native interoperability, I2/impairment, and whole-C5 acceptance remain unproved.

## Repair assessment

**R1 accepted.** Classification uses `Failure` codes and the pinned
`Error.Stream` plus `StreamCode.Old` (0x34), never message strings. A forged
`remote error: 52` is transport; a typed authentication failure with that text
still charges. Old/oversize/transport abort and remove only the affected local
mirror group, retain the replay mark, report the cause, and do not spend the
authentication retry budget. G1 proves subsequent groups deliver; strengthened
L2b observes a real typed Old expiry after an actual delivered frame.

The independent adjacent probe deliberately holds the local consumer's next
read **before** releasing an injected second-read error. Old, transport,
oversize and exhausted all reject that already-pending read, with mark index 0
and zero resubs. A one-shot authentication error instead retains the mirror and
resumes its same held group at authenticated index 1, with exactly one resub.
An unrelated audio track delivers after every class. These are real bridge and
crypto operations with injection at the OwnedGroup boundary, not wire fault
or real exhaustion evidence.

Exhaustion records the name in epoch state, closes its subscription, emits
`track_exhausted`, and refuses both starts and reopens. The state survives
same-epoch session replacement; the retained generation remains the key owner.
G2 verifies refusal on removal/re-listing; the new C5 run below exercises actual
key accounting. No authentication retry charge is introduced for exhaustion.

Mirror allocation now precedes the C1 gate, so a refused destination does not
advance the mark. The error-ended set and live mirror-group map are capped by
`startsPerTrack` (128); cap eviction finishes and removes the oldest live group.
The ended set is bounded, not an unlimited lifetime tombstone log. C1's retained
mark continues to reject old indices. Authentication keeps the current mirror
available for a resumed subscription.

**R2 accepted.** Checked timestamp conversion is caught within the per-frame
mapping, before allocation/gating. G3 verifies both overflow and unscaled input:
frame 0 is refused as `timestamp`, frame 1 of the same group is delivered and
marked using its authentic index. Null mapping still uses the bigint group key.
No change to C1, manifest, owned-reader, or dependency-lock bytes appears between
774a041e and 304d0397.

**R3 accepted only for the documented direct abort paths.** Both direct
`writer.abort()` and unlocked `stream.abort()` wake a signal-dependent pending
write on Node native and Bun shim. Re-running the same two tests against the
774a041e shim gives 0 pass / 2 fail. An independent direct-writer probe also
reports `aborted:true`, `abort:settled` on each current runtime.

This is not a complete WritableStream polyfill or proof of every cancellation
path. The shim explicitly excludes internal `pipeTo` aborts. An include-ignored
source search of the installed pinned @moq packages found no `pipeTo` calls;
the actual session send wrapper acquires a writer at `net/src/stream.ts:724`
and aborts it at line 855. Thus the tested lite session uses the covered path.
Any future pipe-based harness needs its own control or a native-signal runtime;
the direct controls cannot establish its cancellation behavior.

## Independent execution and C5 scope

Sources came from `git archive 304d0397 clients/call-crypto` into a temporary
directory, with a separate copy of dependencies verified against the committed
1,379-file lock (moq 4a6f522). No local concurrent source edits entered the run.

- `TSC=/opt/homebrew/bin/tsc scripts/test.sh`: Node 26.3.0 **126/126**,
  Bun 1.3.14 **181/181**, TypeScript 6.0.3 strict **exit 0**.
- Adjacent independent held-reader/auth-resume probe: **5/5 scenarios**.
- Old-shim direct abort control: **0/2**, expected red; current controls pass.
- `scripts/lowered-budget.sh`: **5/5**, main pins verified before and after.

The lowered harness copies product files with SHA-256 equality checks. A
recursive comparison of its dependency tree against the main tree found only
`@moq/e2ee/src/limits.ts` different: invocation limit 2**24 becomes 16 and byte
limit 2**36 becomes 4096. Pinned `TrackKey.#spend` checks these actual constants
before incrementing counters or running AES-GCM; failed admitted opens spend
budget, exhausted refusals do not. There is no production-limit weakening.

K1 exercises publisher invocation exhaustion, K2 publisher byte exhaustion,
K3 reader invocation exhaustion through replay and its new `track_exhausted`
outcome, and K4 spent manifest-probe state across re-announcements with one
generation binding. K3's retained mark and zero resubs establish only the
asserted behavior; its helper change does not establish every C5 vector. No
full vectors, native/browser C5, or UI rekey/recovery acceptance follows. The
earlier C5 finding's `group_ended` wording is historical; this exact reader now
reports `track_exhausted`.

L1/L2a/L2b/L3 retain the useful boundary: real lite-06 setup/announce/subscribe/
TRACK_INFO/group codec over the pinned in-memory transport, manifest null versus
wire 1000, manifest windows 0/120, same-group plaintext, real Old expiry, and
lite-07 control. They do not prove QUIC/WebTransport/relay behavior or that the
120 ms window can retain superseded groups on a real network. Keep the parent's
window decision unchanged pending the independently owned impairment evidence.

Evidence: `2026-12-02-c2-rereview-validation.log`,
`2026-12-02-c2-rereview-c5.log`, `2026-12-02-c2-rereview-probe.ts` and its `.log`,
and `2026-12-02-c2-rereview-old-shim.log`. Review documents/probes and bead notes
only; no source repair, closure, deployment, Framework access, heavy build, or
subagents. Existing native WIP, untracked artifacts and other sessions' stashes
were preserved.
