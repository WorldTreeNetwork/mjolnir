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
