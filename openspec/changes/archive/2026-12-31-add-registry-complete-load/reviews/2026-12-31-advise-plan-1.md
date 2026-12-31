VERDICT: SEND-BACK

## Round 3

Lines refer to `rollout-plan.md`. S numbers follow the bullets in order.

| Item | Result | Plan lines |
|---|---|---|
| 1 Classify activation and return | ANSWERED | 76–87, first match wins |
| 2 Gate the end of R3 | ANSWERED | 93–96, for release of the hold. See M2 for starting another step |
| 3 Bind names to paths | ANSWERED | 42–48, 58 |
| 4 Verify R4 destination | ANSWERED | 100–106 in the plan. The DE instructions still conflict, M4 |
| S1 Timestamps, stable ID, unknowns | ANSWERED | 39–41, 54 |
| S2 Stopped PID, kill, abort records and rehearsal | ANSWERED | 27–29, 113, 123 |
| S3 Evidence path, phase and live identity | ANSWERED | 76, 82–87 |

## Must change

1. **REPEAT round 3 #3 at the earlier write.** Lines 56–58, 112 and RL tasks 47. An operator needing proof of a clean stop can run the reference redeploy before taking the hold. H and J are loaded from each other's files, with distinct unshared VMs. Redeploying H replaces J's only file before item 4 ever runs. R0 now reports a finding on a production registry the rollout already changed (`deploy/registry.ex:147–156,311–329,383–409`). Specify that the pre-hold record uses existing evidence only. If unavailable, stop without making a reference write.

2. **Gate the next test too.** Lines 17, 62, 85, 93–96, 115. In a joint deploy DE goes first. A registry restart skips H during its repeated checks. Line 95 keeps the hold and reports, but the hold still expressly allows RL and the original row 4 still qualifies it. Running the remaining deploy with H's domain supplied writes over the skipped H with no previous row in memory. The same problem arises if the first step fails and the operator takes the permitted R4 before finishing the list. Make every unsuccessful or unreadable step terminal for R3. Only a pass permits the next step, on the same verified candidate. A way back cancels all remaining steps.

3. **Advance the expected route with the row.** Lines 66, 76, 93, 105. R0 has H served at A's address. A successful RL redeploy stops A and serves H at B's different address (`deploy/runtime.ex:590–625,748–754`). Line 66 advances only the row. Literal equality with the saved public routes now fails both R3 and a correct R4. Derive the expected change for H's affected hosts from B's live address and stored port, preserve every unrelated route, and compare the gateway's actual table against that expectation. DE's same-domain edit changes no expected route. Apply reattachment to the guests present before each switch, excluding a VM deliberately retired since that switch when repeating checks.

4. **REPEAT round 3 #4 in the DE binding.** Lines 105–110 versus DE design 282 and tasks 80. DE directs the operator to its R4, which ends the hold on the load, row and route checks. The retained release can fail verification, automatically return to the candidate and pass all those checks there (`scripts/release_control.py:300–310`). That instruction and line 105 give opposite answers. Make the plan's full credit and hold rule explicitly controlling for every change, including abbreviated R4 checklists. DE can simply cite it and keep its post-rollback advice.

## Should change

- Lines 27–29, 113. Give a proved abort an explicit owner handoff and hold end. If the stop window was missed or absence of activation cannot be established, keep the hold and report uncertainty. Seeing a stopped PID alone does not identify which SSH it was waiting on.
- Lines 33, 56. Qualify the real-claim requirement as direct entry into `lost`. A prior `unreadable` can turn into `lost` with zero claims (`gateway/cert_requests.ex:876–892,967–969`). The fixed dormant starting conditions exclude both paths. At later DE or ST entry the unchanged running release can already include RL, so omit the comparison to today's main.
- Lines 76, 105, 122–124. Save the pre-command activation directory list and require a fresh record with the expected previous and candidate paths. The retained path can already have a historic `verified` record. Rehearse this and journal coverage alongside the abort. DE tasks 78's “other three rows” should cite the table directly.

## Verification

Read local HEAD `08982938` over `d1e48243`, the specified RL and DE sections, steer decisions, reviews 1–3, scripts, unit, runbook and controller sources. Traced outcomes on paper only.

- With first-match precedence, row 1 absorbs uncertainty including unreadable findings. Rows 2 and 6 hold and report, 3 takes R4, 4 alone enters R3, 5 ends failed on a clean return. No table row tests a returned release. No manual registry intervention is authorized.
- Stage copies a new tree. The stopped local shell waiting on build SSH cannot launch the separate activation SSH. Killing it can leave the build running. The build stamps the compiled health ID. Activation records before switching, verifies the runtime and guests, and re-raises after a verified return. Its optional HTTP status checks cannot establish backend equality.
- Traced the bounded RPC, dormant state, unchanged inputs across automatic return and fresh read before R4. Checked journal selection and messages, loader fields, slug, atomic rename, deploy, adoption and both domain writes. R4 reacquires a current baseline after a released hold. The shared order permits ST after both predecessors. No ST text reviewed.
- No builds, tests, network, SSH, deployments or Git writes.
