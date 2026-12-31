VERDICT: SEND-BACK

## Round 2

Lines refer to `rollout-plan.md` at `592d461a`. S numbers follow bullet order.

| Item | Result | Plan lines |
|---|---|---|
| 1 Identify the build SSH before continuing | ANSWERED | 37–47, 158, 171 |
| 2 Permitted groupings | ANSWERED | 11, 21–27, 90, 136 |
| 3 Recheck before every write | ANSWERED | 80, 117–123, 136, 160 |
| 4 Independent expected row and fixed host | NOT ANSWERED | 90, 129–132 fix the domain and snapshot. See M1 |
| S1 Serving entries, PID, extras and rehearsal | NOT ANSWERED | 88–90, 170 cover PID and rehearsal. See M2 |
| S2 Failed identity recheck | ANSWERED | 119–123, 140 |

## Must change

1. **REPEAT round 2 #4. Bound the test inputs (90, 129–132).** Redeploy a microkernel app with a new image. A correct digest and path fail against the old pair. Stale ones pass. Even a wrong stored URL can agree with the result because `deploy/runtime.ex:252–290` returns the URL from the write. Linux clears all four guest fields (409–454, `deploy/registry.ex:278–297`). A canonical owner can replace its legacy hex spelling (`deploy/owner.ex:70–103`). Smallest fix for RL and ST is to select at R0 a stateless Linux app with all four fields nil and the exact canonical deploying owner, redeploy as Linux under that exact app name and owner, and stop before deployment if unavailable. Keep the final-result comparison.

2. **REPEAT round 2 S1. Compare the winners (88–90, 129).** Two declarations for J can retain both backends while exchanging which serves. Comparing applied host/backend pairs passes. Also, the live alias has no address or port (`../remove-elixir-gateway-parser/rollout.md:36`). Compare `.applied.hosts[]` with `serving == true` by FQDN, kind and backend, using IP and port for TCP, path for Unix and node for aliases (`native/mjolnir_gateway/src/serving.rs:1063–1105`). Enforce the single host by dropping line 90's alternative allowing by-name extras.

3. **Set the guest list after retiring the rehearsal VM (86, 90, 100, 157).** R0 saves the guests, then kills one on this host (`../add-one-certificate-store/rollout.md:41`). Line 100 requires it reattached. No test step retired it. A healthy switch fails into row 3 and a healthy return can fail too. After any RH4 repeat and the kill, record the surviving guests for the switch, preserving the original inventory separately.

4. **Bind the staged source to the rehearsed revision (94, 100, 155–158).** With RL at HEAD and an unstaged reversion of the loader, `deploy.sh:71–83` stamps HEAD but sends the working tree. Health, link and verification match, and the old loader passes a clean routed stop. RL gets credit without running. Require a clean source tree at the gated commit, unchanged through rsync, and match the staged revision to that commit.

5. **Correct the stated window (117–123).** The operator can check immediately before submitting the request. The app build, VM boot and Linux ticket wait still precede the registry write (`deploy/orchestrator.ex:115–155`, `deploy/runtime.ex:409–443,498–502`). A registry restart skipping H during a long build can precede replacement of H's file. State that the exposure includes that work and detection can come after replacement. No atomic shell check is requested.

## Should change

- Lines 113, 121. The retained release already includes RL for separate DE and ST. DE keeps the service VM. Limit the two explanations accordingly.
- Lines 88, 157. Give an unreadable R0 serving answer an explicit stop and owner handoff. Cite the production backup prerequisites in the release runbook (10–15).

## Verification

Read the specified sections, reviews and diff from `7408f6c7`, scripts, unit, runbook and controller sources locally. Traced the API writers, load, rename, both guest paths and gateway output. No commands against a host, builds or tests.

- One operator can observe from a second shell. In `--app-only`, Bash waits on one direct foreground SSH with the build unit in argv, then a distinct activation SSH (`deploy.sh:8,106–115`). A remote unit can outlive its local SSH. The same readable build child at both looks permits continue on pass or kill on failure. A vanished, unreadable or activation child gives row 1. An issued activation can finish independently. All three exits are reachable. The evidence rule works without a script change.
- Traced RL, RL then DE, DE alone and ST alone. Rows 1, 2 and 6 hold and report, 3 takes R4, 4 alone tests, 5 ends failed. A failed step bars the next. R4 cancels outstanding steps and requires fresh verified return, including ST's additional precautions. Found no manual registry repair, unreported release on a known finding or forbidden certificate restart with the specified fixed dormant inputs.
