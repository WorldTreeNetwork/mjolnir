VERDICT: ACCEPT

## Must change

None.

## Should change

None.

## Round 4

- **Must-change 1 — ANSWERED.** `design.md:53–55,74,81` and `tasks.md:14–15,22` allow only an insertion before `deploy/registry.ex:184–186`. A first `handle_call/3` clause matching `{:generation, _}` and, for example, `%{complete: false} = state` can return `{:reply, {:error, :incomplete_load}, state}`. The existing map pattern accepts extra keys, so complete loads fall through unchanged. D3 builds the expected file from `87eec25f` with nothing removed at this insertion. Whole-file equality rejects any edit to the original three lines, including replacing `canonical(vm_id)` with `vm_id` at 185. No additional mutant is due.
- **Should-change 1 — ANSWERED.** `design.md:101` maps the historical title at line 135 to “After the deploy” at `rollout-plan.md:80`.
- **Should-change 2 — ANSWERED.** `tasks.md:41` requires recording the SSH, release link, rsync, mise trust and shim arrangements before RH5. The driver waits for the build at `scripts/deploy.sh:107` and issues activation separately at 114. The abort can be rehearsed without a successful build.

## Verification

Read the contract, all 25 steers, round 4, the full registry and both requested test files. The registry matches the Git blob at `87eec25f`. Its generation clause has one insertion site. Checked the router comparison at `veto_test.exs:66–106` and traced the error through `runtime.ex:606–625,732–746` to a keep.

Compared `d1e48243` with `7258acb8`. Only design and tasks changed in the contract. At HEAD `7408f6c7` the later task edits affect RH5 and R0. Checked the plan’s section names only, including RH5, R0 and R3 at plan lines 31, 33, 68 and 99. No broken references or conflicting instructions found. Local source and Git inspection only. No builds or tests run.
