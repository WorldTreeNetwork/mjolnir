VERDICT: SEND-BACK

## Round 1

Lines refer to `rollout-plan.md` at `7408f6c7`. S numbers follow bullet order.

| Item | Result | Plan lines |
|---|---|---|
| 1 Existing evidence only | ANSWERED | 68, 121 |
| 2 Pass before continuing on the same candidate | ANSWERED | 66, 101–104, 124–125 |
| 3 Advance routes and guests | ANSWERED | 72–74, 84. See M4 for the inputs to that rule |
| 4 Controlling R4 credit and hold rule | ANSWERED | 110–115 |
| S1 Proved and uncertain abort exits | ANSWERED | 31–33, 122 |
| S2 Direct entry to lost and unchanged running release | ANSWERED | 37, 60 |
| S3 Fresh evidence, both paths and rehearsal | ANSWERED | 84, 90, 113, 121–125, 133, 169. DE wording left alone as decided |

## Must change

1. **Check which SSH is running before accepting the second read (29–33, 122).** The operator sees the build running. It finishes before SIGSTOP reaches Bash. Bash launches the activation SSH, then stops. The remote unit can restart the controller while the operator reads status, even returning a healthy answer from the new controller. Line 29 continues on that answer. Line 33 checks for the missed window only on abort. The two SSH calls are separate (`scripts/deploy.sh:107–114`). Require positive identification of the stopped driver's build SSH before taking the pass branch. A missed or unprovable window takes the uncertain exit even on a healthy read. Record any activation already in flight.

2. **Settle which changes can share the switch (9, 19, 74, 101, 119).** Lines 74 and 101 describe RL → DE → ST under one activation. Line 19 says ST comes after both, and ST D12 line 508 and tasks line 93 require both deploys done and recorded before ST starts. On a first triple deploy the operator can run the prescribed tests in order but cannot meet that entry condition. Line 115 settles R4 only. State the permitted groupings explicitly. If ST can share, say in the plan that for joint entry its predecessors may be in the same candidate and must pass and be recorded before its test. Otherwise limit joint entry to RL + DE. Keep steer 25's test order either way.

3. **Recheck the registry before writing (43–50, 84, 93, 101, 124).** Row 4 passes. Before the operator starts RL, the registry alone restarts and skips the test app H. The invocation, activation and live candidate still match. A routed deploy with H's domain supplied now sees no previous row and renames over H's only file. The repeated check finds the warning too late (`deploy/runtime.ex:417–444,470–475,499–509,601–604`, `deploy/registry.ex:147–156,320–329`). This also works between a passed step and ST. Unlike round 1 #2, no earlier check failed. Immediately before each write require the current registry check and expected row, including the previous VM, alongside candidate identity. On a finding or uncertainty end R3 held and report. This catches an already changed load. It cannot make a shell check atomic with the write.

4. **Give redeploys an independent expected row and fixed host set (72–74, 84, 101, 113).** Suppose the result says B and snapshot S, but the row records B and stale snapshot T. A stops, the route serves B, the name and path match, and the row “as it then is” passes against itself. DE can preserve T and R4 can reload it successfully. Conversely, a valid explicit new domain replaces the old one, so moving all old hosts to B or leaving the old host unchanged both reject the correct removal (`deploy/runtime.ex:252–290,411–454,521–529`, `deploy/registry.ex:211–247`). For these tests keep the existing domain, use an unambiguous test host and verify a successful final result's app, VM, snapshot and URL against the file and live row, plus the intended port and preserved fields, before advancing (`api/router.ex:2982–2989`, `deploy/orchestrator.ex:160–168`). Keep the observed write separately on failure. A wrong row must not become its own R4 pass criterion.

## Should change

- Lines 72–74, 134. Compare the serving entries in `.applied.hosts` by host and backend, checking the answering PID against MainPID as the runbook says (255–262). Exclude by-name extras for the test app or preserve each extra's own port (`gateway/routes.ex:90–111,333–355`). Production config currently shows a direct VM extra only. Rehearse the comparison.
- Lines 101–104. Give a failed or unreadable identity recheck between steps the same explicit held, reported exit as a failed check. The next write is already barred.

## Verification

Read the specified rollout sections, decisions, prior review and diff from `d1e48243`. No earlier safeguard was removed. The new joint example exposes M2. Traced single steps, pairs and the triple in dependency order, including failure at each position.

- Row 1 holds and reports uncertainty. Rows 2 and 6 hold and report. Row 3 goes to R4. Row 4 alone tests. Row 5 ends failed on a clean return. R3 failure ends testing, findings bar rollback, and R4 cancels remaining steps. A return during R4 earns no credit. Found no authorized manual registry edit or unreported hold release on a defined finding.
- Read deploy, build, cutover, activation, unit and runbook against a local driver and separate root session. Checked staging, artifact and stamp, guest and runtime verification, fresh phases, link and health, automatic return and manual rollback. Traced dormant status, fixed inputs and both sticky paths. No forbidden store state followed from those inputs. M1 concerns timing of the evidence.
- Checked registry loading, slug and rename, both runtime writes, routed and immediate stops, adoption, domain set and removal, gateway rendering and serving output. A same-domain edit preserves the preceding routes. A second redeploy displaces the first replacement. Journal coverage, abort and fresh-record rehearsal remain operational checks.

Local reading only. No builds, tests, network, SSH, deploys, commits or pushes.
