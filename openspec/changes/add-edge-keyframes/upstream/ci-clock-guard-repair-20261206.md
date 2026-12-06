# Deterministic clock-guard fixture repair

0009 changes only guard.test.ts on the pinned r6 source. Positive waits intended
to exercise the guard freeze host.now only during synchronous deadline/arm reads,
then restore it in finally before awaiting. Native timer callbacks still use real
time. Zero-duration behavior is unchanged. A new positive-duration already-due
case advances the second read by 20,000,000 ns and must pass. The opt-out also
arms a real timer. The leaked-timer case retains its promise and the following
test awaits that event; it no longer guesses a 20 ms spin duration.

The parent starts its child with process.execPath, requires exit code 1, checks
all eight named test cases, and recognizes actual failure elements rather than
any non-self-closing testcase. Each failure body must contain the guard error.
Missing report/startup failure cannot count as success.

Pinned Bun 1.4.4 (38afee6c8), disposable network-none container, two CPUs/512 MiB,
30-second command bound: normal fixed test passed (one parent, six expectations).
Pinned Biome formatted the outer test; the formatted test passed again (79.64 ms).
No full CI or Rust build ran, and no production clock code changed.

## Controlled boundary, not claimed historical cause

For each child case, a scratch-only beforeEach sets host.now to originalNow()
for its first call, then originalNow()+20,000,000 ns on subsequent calls. It resets
that call counter for each case. On the old fixture the five-ms race is already
due and incorrectly passes its expected-failure case; the parent exits 1. On the
fixed fixture positive waits arm native timers before restoring that injected
clock, and the parent exits 0. Logs are clock-guard-evidence/boundary-old.txt and
boundary-fixed.txt. This proves the test repair under that explicit schedule;
r6 did not record its clock reads, so it does not certify the historical cause.
An initial old-source attempt omitted bun from the container PATH and failed
before executing the child. It is excluded; both retained boundary logs use the
same pinned Bun directory on PATH. No arbitrary timeout increase is involved.

Fresh independent review remains required. The Rust passthrough failure remains
under separate deterministic lifecycle investigation. U1/U2 and full CI stay open.

## Review 99cf8b47 repairs

The report parser now accepts only an empty passing testcase or one explicit
failure element containing the guard error. It rejects skipped/error controls,
system-out impersonation, mixed or duplicate failures and duplicate case names;
the complete eight-name expectation still applies. A focused parser regression
exercises those false-pass cases.

The leaked timer's native callback is held behind an explicit gate. The first
test records its guard owner and restores global setTimeout synchronously after
arming. The following test records a distinct owner, releases the callback, and
asserts the callback ran under that owner before and after awaiting its promise.
The native timer is not replaced by a Manual clock; only callback dispatch is
gated. Whether the host timer fires before or after the following test starts,
the original check runs only after release. No elapsed-time guess establishes
cross-test ownership.

Pinned Bun 1.4.4: both parent tests pass, twelve expectations. Pinned Biome passes.
A scratch production mutation replacing `owner === guard.test` with
`owner !== undefined` fails specifically because the following test now reports
failure; it is restored and the final green passes. Retained outputs:
clock-guard-evidence/owner-mutant.txt and r2-green.txt. No production file is in
the patch, and the r6 historical schedule remains unproven. Fresh review owed.
