# Independent narrow rereview of 40c901ad

Verdict: **ACCEPT for R1/R2 of review-bbb45506.md.** Reviewed 99cf8b47..40c901ad and the complete 0009 patch against the retained r6 source. No remaining material finding in this finite clock-test scope. This does not accept full CI, close U1/U2 or the CI bead, authorize publication, or resolve the separate Rust investigation.

## R1 — result oracle

The parser accepts an empty testcase body as pass, or one explicit failure element containing the guard diagnostic as fail. Anchoring the entire nonempty body rejects skipped/error/system-out/system-err controls and output impersonating a failure. Counting failure openers and rejecting other outcome/output elements excludes duplicate and mixed results. Duplicate decoded names throw before assignment. The parent still requires child exit 1, exactly eight keys, the complete expected name/result map, and the stderr guard diagnostic. Missing/unreadable reports throw. A skipped/error passing control therefore cannot hide behind the two intended failures keeping exit 1.

Independently ran the extracted parser and its committed regression, plus error/system-err, mixed order, duplicate nonempty failures, whitespace-only pass, and explicit failure-text controls. All passed. This assessment concerns Bun-produced JUnit and the concrete false-pass cases; it does not claim this regular-expression reader validates arbitrary XML. No general XML parser hardening is required for this review.

## R2 — cross-owner callback delivery

The global setTimeout wrapper is installed only across synchronous armedSleep and restored in finally. The returned handle is the real native timer handle. Its callback stores a release closure. Before release, that callback cannot invoke the original host check. The following test records a defined owner distinct from the prior owner, enables delivery, invokes an already-stored closure if present, and awaits the actual sleep promise. The closure asserts the current owner equals the following owner and differs from the prior owner before calling the original check; the final assertion verifies recorded delivery ownership after settlement.

Both schedules are covered logically and by focused local probes:

- Native arrival first: allowTimer is false, so only the closure is stored. The following test releases it after recording its owner.
- Following test first: releaseTimer is absent and optional invocation does nothing. The later native callback observes allowTimer true and runs the closure while the following test awaits the actual promise.

JavaScript cannot interleave these synchronous assignment/release stacks. If the host check needs another native arm because the deadline is still ahead, the following test remains active awaiting the actual sleep; no duration-based spin substitutes for settlement. The wrapper and host.now restoration occur before any asynchronous wait. The previous synchronous arming acceptance stands: zero, explicitly already-due positive sleep, opt-out, and real native callback behavior remain intact.

Inspected owner-mutant.txt: pinned Bun 1.4.4 reaches the exact map assertion and changes only “runs while an earlier test's timer fires” from pass to fail. The note identifies the scratch mutation as owner === guard.test to owner !== undefined, records restoration, and r2-green.txt records 2 tests / 12 expectations passing afterward. These are builder receipts, not independently rerun mutation evidence. The patch changes only guard.test.ts; the inspected production host.ts remains byte-identical to the retained preimage.

## Independent verification and limits

Applied 0009 in /tmp/mj-clock-review-40c901ad with patch --batch --fuzz=0 -p1; no offset/fuzz. Preimage guard.test.ts SHA-256 is 432d1e1618c4e521898c4140a69c0b8f7d1a9f4a9f0b1e2e16e632dc029228e6. Original and scratch host.ts both hash to d952ecd458d99972d72e8a142a7eddfc428f534639a912bd8d505c4b3def3ba2.

Local Bun 1.3.14 (0d9b296a), focused scratch probes:

```text
(pass) guard reports reject skipped/error controls and output that resembles failure
(pass) additional Bun-shaped result controls
(pass) native arrival before release
(pass) native arrival after release
4 pass, 0 fail, 35 expect() calls
```

The schedule probes extract the patch's helper and both leak-test bodies unchanged, use the real sleep/host implementation, and assign distinct guard owners explicitly. An outer native-timer observer signals actual arrival: the early schedule waits for that event before installing the following owner; the late schedule installs the following owner before yielding. Both assert the sleep is pending before release, restoration of setTimeout/host.now, and actual settlement under the following owner. These verify the gate mechanics; the retained pinned-runtime parent run supplies actual preload/JUnit integration evidence. Disposable probe sources and output remain in that scratch directory.

Pinned Bun 1.4.4 green and Biome pass are builder/parent-reported, with the Bun green log inspected. No full pinned parent rerun was attempted on this Mac's older reporter. No Framework work, container, Rust build, full CI, source edits, subagents, closure, or upstream publication occurred. Diff whitespace diagnostics on 0009 identify unified-diff context prefixes, not generated TypeScript defects. The historical r6 timing cause remains unproven. Follow-up stays on open mjolnir-rurh.12.1.1.
