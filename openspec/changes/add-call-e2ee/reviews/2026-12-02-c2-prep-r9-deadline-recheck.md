# C2/I2 .9.9 final narrow deadline source recheck

**Verdict: ACCEPT complete narrow SOURCE readiness for the bounded compiler gates.**
Reviewed `29c440be84125e47f84e5624f279da961c65216f` against `1ac2dfd3`.
The entire delta is the one-line positive-remaining guard in `lib.sh` and
one deterministic lifecycle test. No remaining source blocker was found in
this delta. This does not accept compiled Rust, normal-trust C2, I2, or media.

The guard at `clients/call-crypto/browser/lib.sh:43` breaks when remaining
is zero or negative, before the attempt clamp and curl pipeline. A positive
integer remaining budget is capped at one second. The earlier zero-timeout
race therefore cannot pass an unlimited timeout to curl. The deadline may
still have ordinary scheduling/integer-clock granularity; this is not a
hard-real-time guarantee.

Fresh verification:

- `python3 clients/call-crypto/browser/lifecycle.test.py -v`: **4/4 pass**
  in 5.079 s: stalled HTTP peer, expiry during alive, TERM-resistant owned
  child preserving exit 17, and already-dead server exit 0 rejected.
- `bash -n clients/call-crypto/browser/lib.sh`: pass.
- Independent prior real-stalled-peer boundary, adapted only to assert the
  repaired behavior: source the actual library, own a sleep child, install
  inherited Bash DEBUG trap matching `remaining=*`, set SECONDS to deadline
  (then deadline + 1 in a second run), enable xtrace, call wait_page with
  one-second budget against a real loopback listener accepting without reply.
  Curl was not mocked. Both probes returned exit 1 with `did not serve`,
  without the four-second watchdog. Trace showed remaining 0 / -1 and no
  curl invocation; listener accepted zero connections. Elapsed times were
  **0.126 s / 0.136 s**. Safety cleanup targeted only each probe's new process
  group. These are injected clock boundaries, not naturally observed races.

Evidence caveat: the new test's `CURL_MUST_NOT_RUN` stderr marker is hidden
by the library's `2>/dev/null`. Its negative stderr assertion alone does not
prove curl was never called (and a mock returning 97 can still reach the
expected failure). The independent xtrace/real-peer checks above establish
that property for zero and negative remaining budgets. This is a test-oracle
limitation, not a remaining runtime defect or reason to redesign the repair.
A future strengthening can use a marker file outside redirected stderr.

Prior acceptance in [the preceding review](2026-12-02-c2-prep-r9-source-rereview.md)
is preserved: R1 fixture closure repair and R2 codec/owned catalog task are
accepted at source depth; shared bounded cleanup, preserved original failure,
and rejection of premature page-server exit remain accepted. They are unchanged
in this delta. Earlier independent two-child cleanup and selected mocked-runner
results remain prior evidence, not claimed as fresh reruns here.

Rust/media remains uncompiled. Materialize and verify the reviewed carry on
the actual compiler host and successfully run locked metadata/closure checks
there before the bounded compiler gates. The earlier 631/771 closure results
remain builder-reported scratch evidence; this pass did not rerun metadata.
No Framework access, compiler/build, browser, source edit, subagent, deployment,
or issue/change closure was performed. Keep mjolnir-rurh.9.9 open for the
parent's gated follow-through. The separate CI lane retains its resources;
unrelated files, worktrees and stashes are untouched.
