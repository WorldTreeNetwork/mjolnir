VERDICT: SEND-BACK

## Must change

1. **Keep the clean count lookup pinned or give it a mutant.** `design.md:53,72,79`, `tasks.md:22`. D3 permits changing the generation clause at `deploy/registry.ex:184–186`. L3 requires the old clean answer but names no mutant for losing `canonical/1` at line 185. Replace `canonical(vm_id)` there with `vm_id`. Start clean with routed H naming A by legacy UUID, count zero. H→B displaces A with `named: false` and count zero. Before Runtime takes A's lock, adopt A by its base58 id into domainless J. Its canonical count becomes one. H can still pass every route check. The raw UUID lookup returns zero in the same epoch and Runtime stops A despite J (`registry.ex:249–263`, `api/adopt.ex:48–75`, `deploy/runtime.ex:606–625,732–746`, `vm.ex:506–526,2781–2790`). Single-spelling fixtures miss this. DE also treats this lookup as pinned (its D3, R2). Smallest fix in D3 is to permit only **inserting** the incomplete-state clause before the unchanged lines 184–186. Alternatively add this mutant to L3 and have TL1 read the same nonzero count through both spellings after a clean write.

## Should change

- `design.md:99,133`. The blanket redirect of historical D6 references leaves “No return to the old controller with a known registry fault” without a matching section. Point that title to “After the deploy” or mark the old answers as historical. The current task references resolve, including “After such an abort” at plan line 29.
- `tasks.md:33,41`. Record how the test VM satisfies the driver's SSH, rsync and `mise trust` prerequisites before RH5. The cited rehearsal used manual build commands and reports shim trouble (lines 50–51, 172). The driver needs to reach the build unit even though the build need not succeed.

## Verified

- HEAD is `08982938`. Only sibling DE documents changed since `d1e48243`. Compared the contract with `77646df8`. D1–D5, D7, the delta, build, tests and gates survived intact. The stand-in method moved to task line 33. R0 and R3 retain their app checks. Checked plan labels only.
- Read all 22 steers, reviews 1–3, the contract, DE P1–P5, the full registry and both requested test files. The registry blob matches `87eec25f`. The router comparison supports both landing orders using the first change's resulting init state as context. One commit can carry the loader, state, error clause, spec, comparison and tests. No compilation or suite obstacle found by inspection.
- All **named** mutants are observable. TL1 can force both orders and listing errors, count skips across partial repair, capture logs, and query named and unnamed ids after each operation. TL2 can use the real generation callback and stand-ins in `test/support/gateway_cutover.ex:166–217`. Skipping J lets the old-answer mutant stop A. Loaded J short-circuits at `named`. A separate unshared control stops cleanly. Restarting after publication before the read changes the epoch. A reply already sent survives the restart.
- RH0–RH4 can use the prior release method, restoring stand-ins after controller starts and retaining their PIDs across RH3. RH5 can stop and kill the waiting driver before the separate activation command (`scripts/deploy.sh:106–114`). No repeat must-change from rounds 1–3. Local source and Git inspection only. No builds, tests, network or host actions.
