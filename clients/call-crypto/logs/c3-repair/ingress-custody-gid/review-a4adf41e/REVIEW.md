# Independent narrow review of a4adf41e

2026-12-06. Verdict: **ACCEPT a4adf41e for the local test-only .9.11.3 repair.**
No blocking finding in this scope. This is neither whole-ingress acceptance nor issue closure.
User-appointed review sub-agent; read root AGENTS.md and bd prime, the complete test delta,
Custody and ingress supervision, original receipts and C1 diff, and cc0dc9d6's wire review.

The old premise is independently disproved on this Mac (uid 501, Elixir 1.20.4 / OTP 29):
a new sibling inherits gid 0 under the wheel tree; chgrp 0 succeeds without changing it,
while chgrp 1 and 29 return eperm and leave gid 0. Under the gid-20 tree, all three return
eperm and leave gid 20. A gid absent from id -G alone cannot establish permission refusal.
The original receipts agree with the fresh measurements.

The repaired test excludes the initially inherited gid, records each real chgrp outcome and
post-operation gid, and selects only eperm with the inherited gid still present. The probe
is a sibling of the dedicated socket directory, within the same per-test tree and ownership
context. It is explicitly removed before startup, including before the no-candidate flunk.
The setup's already-registered on_exit removes the whole tree even if a probe operation or
assertion raises, and restores application settings. Tests are not async. A missing denied
candidate fails, never skips; no privilege waiver was introduced.

Conservative portability limit: candidates are a finite list and are tried on one inode.
If an earlier permitted group change moves that inode off its original gid, later eperm
results cannot match the original gid until it is restored. Thus this can fail to find a
candidate on another identity despite one existing; it cannot turn missing evidence into
a pass. The diagnostic's privileged-identity explanation is not exhaustive. This is not
observed in either reviewed local tree, and is not evidence of Linux distinct-identity
coverage. Acceptance is limited accordingly.

The exact source-loaded production failure is independently asserted in probe.exs:
prepare locks the directory to 0700; Bandit binds; seal reaches socket chown/chgrp;
chgrp returns eperm; Seal.init stops with call_ingress_custody; supervisor startup returns
{:error, {:shutdown, {:failed_to_start_child, :seal,
  {:call_ingress_custody, {:chgrp, :eperm}}}}}.
The directory remains 0700 and connect returns econnrefused in both trees. There is a stale
socket inode after failed startup (Seal never completed initialization); this is not a live
listener or a claim that failed-start release unlinks it. The enclosing test cleanup removes
it, and Custody.prepare has the existing owned-stale-socket reclamation path.

C1 is a meaningful combined bypass: it ignores ownership-operation failures AND removes gid
verification. Fresh in-memory replay is killed by successful startup violating the error
assertion in both trees. Removing only one of those guards would retain the other guard,
so this mutant does not separately prove each guard is necessary. It does show the corrected
control rejects the intended fail-open behavior rather than simply failing on a bad bind path.
No production files or shared build outputs were modified to run the mutant.

Fresh receipts (all commands and exit codes are in the named logs):

- wheel-full.log and user-full.log: normal application runner, existing compiled code/deps,
  `timeout 45 mix test --no-compile --no-deps-check test/mjolnir/call_ingress_test.exs --seed 0`,
  MIX_ENV=test, short TMPDIR /private/tmp/igr-wheel and /private/tmp/igr-user: **43 passed each,
  exit 0**. These are full ingress-file runs, not the full repository suite. Existing native
  helper binaries were present; no dependency install or heavy build was needed.
- wheel-probe.log and user-probe.log: source-loaded custody/supervisor, exact failure and
  filesystem assertions described above, exit 0; probe tree absent after cleanup.
- wheel-fixed.log and user-fixed.log: source-loaded focused test, **1 passed / 42 excluded**,
  exit 0 each.
- wheel-old.log: parent test, **0/1 passed**, exit 2, startup unexpectedly succeeds.
  user-old.log: parent test, **1 passed**, exit 0. Both exclude 42 tests.
- wheel-mutant.log and user-mutant.log: corrected test plus C1-equivalent source mutation,
  **0/1 passed**, exit 2 each, startup unexpectedly succeeds; 42 excluded.

focused.exs and probe.exs are reproducible isolated review harnesses using mix run --no-start
and existing dependency BEAMs. They start Bandit, not the full Mjolnir application/test helper;
their results are distinct from the two normal full-file runs above. Every isolated invocation
was bounded by timeout 30. The focused harness only adds a selection tag to test source in
memory, and compiles original or mutated custody in memory. Original source stays unchanged.
All test-created mjci-* trees were absent after the runs; review-owned short TMPDIRs were removed.

The accepted finite wire oracle bb05ea75 / cc0dc9d6 is preserved, including EOF/tail controls;
this change only repairs the custody test premise. Linux distinct-identity socket custody
and real gateway TLS-to-Bandit integration remain separately owed by .9.11. No production
artifact/header parity, client/media, deployment, or broader custody acceptance is implied.
No production edits, heavy builds, Framework, browser, subagents, or issue closure occurred.
Concurrent WIP, including vite.config.ts, was preserved; only this report and its evidence
are committed. Beads updates are appended to .9.11.3 and .9.11 without replacing prior notes.
