# R8 mutation receipt

Command: `node --test --test-timeout=5000 call/call.test.ts` (cwd clients/call-crypto). Each row's exact diff is `<id>.diff`, its complete raw output `<id>.log`.

| id | file | mutant | result | raw status | failing tests |
|---|---|---|---|---|---|
| R8-01 | call/owner-invites.ts | owner's own label accepted | KILLED | rc=1 tests=93 pass=92 fail=1 cancelled=0 | R8: the owner's own label, a label already invited, another room and a discarded call are refused |
| R8-02 | call/owner-invites.ts | duplicate label accepted | KILLED | rc=1 tests=93 pass=92 fail=1 cancelled=0 | R8: the owner's own label, a label already invited, another room and a discarded call are refused |
| R8-03 | call/owner-invites.ts | issued label not recorded | KILLED | rc=1 tests=93 pass=92 fail=1 cancelled=0 | R8: the owner's own label, a label already invited, another room and a discarded call are refused |
| R8-04 | call/owner-invites.ts | suggested label does not advance | KILLED | rc=1 tests=93 pass=92 fail=1 cancelled=0 | R8: an invite composed during the call admits the guest under the same call key; the suggested label advances |
| R8-05 | call/owner-invites.ts | root not pinned to the owner's call | KILLED | rc=1 tests=93 pass=92 fail=1 cancelled=0 | R8: the owner's own label, a label already invited, another room and a discarded call are refused |
| R8-06 | call/owner-invites.ts | discarded pre-check removed (invite() throw still caught) | SURVIVED | rc=0 tests=93 pass=93 fail=0 cancelled=0 |  |

## Survivor

- **R8-06.** Without the `discarded` pre-check, `OwnerCall.invite()` throws `call_discarded` on the
  zeroed key, and `compose` maps that throw to the same `invite_unavailable`. The pre-check only
  avoids parsing the paste first. The output is identical; the throw path is the backstop.
