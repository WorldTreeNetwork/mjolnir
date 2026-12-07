Narrow independent review evidence for 9d6c5447 against 9f4443cf.

From repository root:

```sh
python3 openspec/changes/add-call-e2ee/reviews/2026-12-07-f4-9d6c5447-evidence/scope-probe.py
python3 openspec/changes/add-call-e2ee/reviews/2026-12-07-f4-9d6c5447-evidence/scope-probe.py --baseline
python3 openspec/changes/add-call-e2ee/reviews/2026-12-07-f4-9d6c5447-evidence/binding-probe.py
```

Scope probe extracts the existing test fixture into a temporary module and uses the pinned parsers from inputs.json. It records each expected outcome, actual errors and a mismatch count; its printed Node rc is authoritative (the Python driver itself does not fail). Baseline mode loads only closure.mjs from 9f4443cf into the temporary directory. No product edits. suite.txt is a fresh `MOQ_ROOT=<inputs.json MOQ_ROOT> node --test clients/call-crypto/page/closure.test.mjs` run.

The binding probe and inputs are byte-identical copies of the previous review's driver/inputs; receipts are written here, preserving the previous review. Real raw inputs are historical, not a fresh producer artifact. See the adjacent review for the verdict and unchanged acceptance limits.

static-runtime.txt records independent Node execution of the four static-block examples from scope.txt with an outer `var R=async()=>'/original'`. Assertions checked both unchanged function identity and unchanged returned target after executing all four classes.
