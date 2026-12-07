# Parent repair of 9f4443cf loader binding finding

Only closure.mjs and closure.test.mjs change. For-in/of assignment targets now use
pattern binding extraction (including destructuring and var targets) and scope
checks. Program-scoped var declarations beneath statements are checked against
the recognized loader declarators; function and class static-block var scopes
remain separate. No holder/dataflow machinery or loader normalization changes.

Local Node closure suite using the review inputs.json MOQ_ROOT: old source plus
six new regressions = 132 pass / 6 fail (red.txt). Repaired source plus four
independent lexical-scope positive controls = 142/142 (green.txt).

The review binding-probe.py was rerun unchanged (real.txt). Its unchanged real
bundle finalizes/checks 0/0; for-of, destructured for-of and program-block var
mutants refuse at finalize, as does the old assignment control. The independent
execution still observes the wrong target from each mutated program, establishing
that refusal detects the stated hazard. Probe driver exit 0 alone is not a verdict.
The probe writes its own tracked receipt files; those run-generated overwrites
were restored byte-exact from HEAD after retaining stdout here. Original review
evidence is preserved.

No producer rebuild, new artifact, full page typecheck, browser, Framework or
whole-C3 acceptance. Source provenance changed; retained earlier producer artifacts
are historical evidence, not current-source release artifacts. F1-F3/F5 and all
prior acceptance limits remain unchanged. Independent recheck required.
