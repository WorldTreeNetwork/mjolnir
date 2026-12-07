**SEND-BACK — P2: nested block function declarations incorrectly shadow program writes.** Fresh narrow review of `5dfdf4ec8e4b0897d85a1621273252cd23cea4c0`, limited to `clients/call-crypto/page/closure.mjs` and `closure.test.mjs`.

At `closure.mjs:122`, the new `varNames(a)` call also collects FunctionDeclaration names at line 91, including declarations inside nested blocks. Class static blocks are strict: those function declarations belong to their immediate block, not the surrounding static block. Appending either control below to the existing passing fixture now produces **zero errors**, although it changes the program-level R:

```js
class X { static { { function R() {} } for (R of [0]) {} } }
class X { static { { function R() {} } R = 0; } }
```

Both controls produce `hosted loader R is reassigned` with the parent checker. Separate local Node execution confirms the outer binding changes in both cases. This is a newly introduced false acceptance of program-variable reassignment, not merely a missing positive test. Collect static-block-owned **var** declarations without promoting nested block function names; retain lexical recognition of direct static-block function declarations and functions in their actual block. Add these two negative regressions alongside the repaired positives.

The intended correction works: fresh existing closure tests **147/147 passed**, zero skipped; the prior scope matrix **22/22 passed**. Additional boundary controls yielded **6/8 expected outcomes**, with only the two cases above failing (Node exit 1). Nested function/class vars, sibling static blocks, and later program writes remain correctly separated; direct static-block functions and nested vars remain local. Parent comparison rejects both reported regressions and shows the expected old false refusal of a nested static-block var.

[Reproducible evidence](2026-12-07-f4-5dfdf4ec-evidence/) includes suite output, the copied 22-case scope driver and its fresh output, and an eight-case boundary driver comparing exact commit and parent checker sources. `inputs.json` records the retained local parser root. Run the suite with `MOQ_ROOT` set to that root; run each Python driver from the repository root. Drivers preserve individual Node exit codes in output; their own exit zero is not an acceptance signal. No downloads, network tests, browser, remote-host execution, production edits, or delegation. No broader artifact/release acceptance is claimed. Unrelated work and existing stashes preserved; issue status remains unchanged.
