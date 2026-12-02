# C5 narrow independent evidence review — 29a6bd6b

**Verdict: ACCEPT the submitted narrow C5 rows and pinned JS vector result.**
No product defect or blocking finding in these rows. This does not accept full
C5, native interoperability, I2, physical impairment, C3 or C4. Parent
`mjolnir-rurh.9` stays open; `.9.9` and its separate reviewer/CI work are untouched.
Reviewer: Codex / gpt-6-astra, user-appointed independent review sub-agent.

Read AGENTS.md, bd prime, parent/child context, the accepted C1 fifth review,
accepted bridge/integration contract and error-classification review, the test,
fixture, owned reader, bridge paths, pinned vector source, dependency verifier,
runner inputs, and submitted finding/log. Tests below use `git archive 29a6bd6b`
and a separately copied, verified 1,379-file dependency tree. Later browser/prep
changes are excluded. No product source changes, builds, browser/Framework work,
subagents, closure or deployment.

## What is accepted

T1 derives different kid-bound opaque paths, then refuses the real announcement
as invalid before connect. Zero events/generations and the bridge's admission
ordering establish no consuming generation/track-key derivation. This is not
literally zero cryptography: the test deliberately derives the opaque path.

T2 changes only kid while keeping label/context/secret/epoch and relay wiring.
It serves genuine kid-1 ciphertext under the reader's requested physical names.
The matching-kid control applies a manifest and reads the expected plaintext.
The wrong kid reaches `probe_failed`; source classification restricts that to
an authentication/identity Failure, and the epoch is barred. No acceptance,
manifest application, mirror announcement, epoch state or track mark appears.
After withdrawal and a 61-second clock advance, another probe fails with exactly
one counted consuming-generation binding. This proves generation retention;
actual spent-budget exhaustion is the separately accepted lowered-budget K4 row,
not a counter measured by this test.

T3 modifies only the transport group start to 2^52. Real pinned crypto reports
`Failure:authentication`; exactly one retry is charged. The mark stays below the
forgery, later group 30000 is marked and mirrored, and no too-old refusal occurs.
The original test reads the later mirror group header; the independent scratch
extension additionally reads and checks its actual plaintext payload. It passes.

T4 forges the manifest start the same way. No HIGH snapshot applies; later
snapshots apply and the instance stays accepted. The independent scratch
extension also checks the exact authentication error and manifest track resubs=1;
both pass. Production source sends only authentication/identity failures through
this retry path. These are in-process Origin/real-crypto adapter tests, not
network relay or playback evidence.

## Independent checks and mutant fidelity

Evidence/reproducer: `2026-12-02-c5-narrow-probe.log` and
`2026-12-02-c5-narrow-probe.py` (run from repository root).

- Submitted test: 5 pass, 0 fail; strengthened scratch observations: 5/0.
- Independently reconstructed OwnedGroup authentication-bypass mutant returns
  a forged tuple only when the original transport index was observed. Its
  plaintext is valid empty manifest JSON. With timestamp undefined, T3 passes:
  the mirror's timestamp refusal masks the bypass. With ONLY that timestamp
  changed to `Time.Timestamp.fromMillis(1)`, T3 fails specifically because the
  mark equals 4503599627370496. Thus this is a valid timestamp for the 1000-scale
  media destination and the security assertion actually sees the bypass.
- Corrected mutant: T1 and matching-kid T2 pass; wrong-kid T2 fails waiting for
  authentication refusal; T3 fails at the mark assertion; T4 fails because HIGH
  was applied. All runs exit normally (negative exits are expected).

The submitted log records historical guard-timeout kills for T2/T4. It does not
retain their exact mutation patch, so those particular executions cannot be
reconstructed byte-for-byte from that log. The new explicit independent patch
and outputs supply reproducible corroboration, not a claim of identical failure
mechanics. The original undefined-timestamp non-kill remains recorded in
`spikes/complete/c5-narrow-rows.md`; neither it nor `logs/c5-tamper.log` was
rewritten. The new log additionally retains the independent non-kill and kill.

Pinned JS shared vectors independently pass **7 tests / 182 expects**. Sources
are copied from the verified lock tree into `js/e2ee/src`; JSON is read directly
from commit `4a6f522483168ace392718d68b58a402533c897d` into `drafts/`.
JSON SHA-256: `b3327368cd46a16aa23967b0290963cd6eaafc3715d29c96d7665839e1399f6f`.
That matches the submitted abbreviated digest and the source's relative import.
No Rust or browser vector execution is established by this review. The finding's
Rust command is preparation; its browser paragraph is a plan, not a retained
browser vector runner or successful invocation.

## Exact remaining C5 boundary

The submitted remaining-gates paragraph is not an exhaustive C5 closure list.
The existing tasks.md C5 contract still requires the Rust shared-vector repeat,
shared vectors in both browsers, product browser/native through-relay interop,
and explicit product-adapter epoch tamper plus replay of older groups carrying
current timestamps. Existing B05/P07 cover index tamper and B05/B09 provide
same-group continuation, duplicate-index rejection and retained mark/mirror;
these should be credited, not silently reopened. Duplicate-group behavior and
zero manifest/catalog versus selected 120 ms media ordering must remain mapped
to actual adapter coverage before whole-C5 signoff. Lowered-budget exhaustion
and duplicate-name behavior have their existing separate evidence; this review
does not rerun or expand them.

One bounded maintenance gap remains under the same parent: `scripts/test.sh`
explicitly enumerates suites but omits `c5-tamper.pinned.test.ts`, and
`pinned-deps.sh` does not stage the shared JSON. Add these rows and a pin-bound
vector invocation to the maintained test entrypoint before claiming continuous
C5 coverage. The standalone commands above validate today's narrow results;
the standard runner currently does not maintain them. This does not invalidate
the submitted 5/0 and 7/182 evidence. Full native/I2/impairment and C3/C4 gates
remain separate, with no new scope or authorization inferred.
