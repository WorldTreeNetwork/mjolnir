# Independent review of bbb45506

Verdict: **SEND BACK, two finite test-contract findings.** The synchronous arming repair is sound on the inspected r6 source, but the report oracle and cross-test ownership proof need tightening. No production change, timeout increase, U1/U2 closure, full-CI acceptance, or upstream publication is approved by this review.

## Findings

1. **P2 — report parsing accepts skipped/error controls and textual fake failures.** In 0009, the `body?.includes("<failure")` classifier assigns `pass` to `<skipped/>` and `<error/>`. The two legitimate failures already keep the child exit code at 1, so that check cannot detect a broken or skipped opt-out/already-due/ownership control. The guard-message check searches the entire testcase body, not the failure element; `<system-out><![CDATA[<failure a timer fired on the host clock]]></system-out>` also satisfies an expected failure without any failure element. An extracted, unmodified validation block run under Node 26.3.0 accepted all three adversarial reports. Missing cases, a duplicate replacing a required name, and an additional duplicate were correctly rejected by the combined eight-case count and exact map. Require structural failure-element recognition, reject skipped/error outcomes, and check the guard diagnostic within each actual failure's text/attributes. Preserve exact names/count and exit-code checks. Add bounded oracle negative probes for these cases.

2. **P2 — awaiting the leak does not establish that it fires under the next owner.** The final fixture case can await a promise already resolved between tests. Thus it proves eventual delivery, but cannot certify the claimed cross-test owner isolation on every schedule. A scratch-only event-controlled probe using the same helper and two leak cases clears the owner in afterEach and awaits the leaked event there; it prints `leak delivery owner undefined: true`, then `already settled on next-test entry: true`, and both cases pass. This intentionally constructed schedule demonstrates a coverage gap, not a claim that retained Bun 1.4.4 runs used that schedule. Gate delivery until the following owner is active (preserving a real native callback), or explicitly observe/assert pending-on-entry and callback ownership. Require a negative control removing the owner comparison to fail the following case; do not substitute another duration/spin or suppress native delivery.

## Sound portions and scope

- Source preimages in `/tmp/mjolnir-r6-diagnostic-source` match diagnostic 79bda803: guard.test.ts SHA-256 `432d1e1618c4e521898c4140a69c0b8f7d1a9f4a9f0b1e2e16e632dc029228e6`; host.ts `d952ecd458d99972d72e8a142a7eddfc428f534639a912bd8d505c4b3def3ba2`. Patch applied to a separate scratch copy with `patch --batch --fuzz=0 -p1`, without offset/fuzz reports. It changes only guard.test.ts.
- `sleep` reads the backend time and synchronously enters `host.arm` through the Promise executor. Positive frozen-time duration makes the first check schedule a native timer. No event-loop yield occurs before `finally` restores the previous function. Native callbacks cannot interleave that synchronous JavaScript stack. The pinned host.now is an ordinary writable data property. A throw in the initial `now()` occurs before mutation; subsequent synchronous throws and promise-executor rejection restore through finally. This is materially different from an override held across an await. No production clock edits or timeout increases occur.
- ZERO remains unchanged. The explicit positive already-due control advances the arm read by 20,000,000 ns and exercises synchronous readiness without a native timer. Opt-out uses an actually armed positive timer. process.execPath pins the child to the parent executable. Missing/unreadable reports throw; exact count plus exact map reject absent/duplicate required names.
- Retained boundary-old.txt records Bun 1.4.4 (38afee6c8), the five-ms race unexpectedly passing, and parent 0 pass/1 fail. boundary-fixed.txt records the same Bun version and parent 1 pass/0 fail/6 expectations. Available scratch `/tmp/mj-clock-boundary-{old,fixed}.ts` corroborate a per-case beforeEach counter, first originalNow(), later originalNow()+20ms. The committed logs themselves do not embed the injected source or command/PATH; the note supplies that provenance. The initial missing-Bun-PATH attempt is explicitly excluded and is not the retained old red (which reaches the map assertion). This supports the controlled schedule, not the historical r6 cause.

## Focused local checks and limitations

No Framework command, container, Rust build, full CI, subagent, upstream source edit, or publication was performed. Parent's pinned-runtime receipt was inspected, not rerun.

The local Mac has Bun **1.3.14**, not 1.4.4. One scratch run of the patched parent failed because this older reporter emits `<failure type="AssertionError" />` without the guard diagnostic in the body. This is a runtime/report-format mismatch and is **not** evidence against the parent's pinned 1.4.4 green. No attempt was made to loosen the assertion. The separate two-test ownership schedule probe passed under that local version; its conclusion is only the logical scheduling/coverage counterexample above.

Extracted parser probe output (Node 26.3.0):

```text
baseline accepted: true
skipped in opt-out accepted: true
error in opt-out accepted: true
missing rejected: true
duplicate replacing required case rejected: true
extra duplicate rejected: true
failure text in system-out accepted: true
```

Scratch probes remain at `/tmp/mj-clock-review-bbb45506/parser-probe.mjs` and `/tmp/mj-clock-review-bbb45506/js/clock/src/owner-schedule.test.ts`. These are disposable evidence, not production edits. Follow-up belongs to existing open bead `mjolnir-rurh.12.1.1`; Rust investigation, prescribed full CI, and U1/U2 remain open.
