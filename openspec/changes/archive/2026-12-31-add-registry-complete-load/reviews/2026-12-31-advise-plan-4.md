VERDICT: ACCEPT

## Round 3

Lines refer to `rollout-plan.md` at `39701926`.

| Item | Result | Plan lines |
|---|---|---|
| 1 Bound test inputs | ANSWERED | 82–84, 123, 143. Steer 28 removed the write |
| 2 Compare serving winners | ANSWERED | 91–94, 106, 153 |
| 3 Record surviving guests | ANSWERED | 92, 140 and tasks 47 |
| 4 Bind source to gated revision | ANSWERED | 100, 141 and tasks 41 |
| 5 Describe the write window | ANSWERED | 78–84, 115, 123. Steer 28 removed it |
| S1 Limit the two explanations | ANSWERED | 119, 171. The second went with the write |
| S2 Unreadable serving answer and backups | ANSWERED | 91, 98, 140 |

## Must change

None.

## Should change

- Lines 90–91, 106, 132. Specify exact equality of full rows keyed by `app_name`, including `updated_at`. A raw list diff can reject equal rows because `Registry.list/0` gives no order (`deploy/registry.ex:103–106,242–245`). Include optional `.tcp.scope` in the address and read the alias node from `.backend` (`serving.rs:1084–1105`).
- Lines 49, 100, 141. Give a dirty checkout found before launch an explicit stop and owner report. There is no driver or staged tree to document then. Reserve the four abort records for a started build. Compare the stamp with Git's `--short=12` output for the gated commit, which can exceed twelve characters.
- Lines 53, 65, 68. Refresh the source pointers. Dormancy is at `gateway/cert_requests.ex:397–407,851,870,926–934`. The slug and silent listing case are now at `deploy/registry.ex:378–385,463–475`.

## Verification

Read the specified decisions, three reviews, plan diff from `592d461a`, RH5 and R0–R4, scripts, service, runbook and source locally. No build, test, network or host operation. The cut left no operative test app, test write or moving expectation. First use is outside the hold.

- Traced RL alone, RL with DE, DE after RL and ST after both. R0 repeats RH4 if needed, retires the rehearsal VM, then records survivors. Checked the stable invocation ID, timestamp coverage, warning count and decoded names against live names and unique write paths. R0 findings go to the owner. No branch repairs registry files.
- One operator can use a second shell. The dedicated checkout, both status reads and remote stamp fit the staging sequence. Bash waits on a distinct build SSH before issuing activation (`deploy.sh:71–87,106–115`). The same build child across the bounded read permits continue or kill. A missed window goes to row 1. A proved abort ends with a report. Fixed dormant inputs cover automatic return. R4 requires a fresh read before restart.
- Checked fresh paths, phases, health, link, guest identity and runtime against `release_control.py:178–225,272–310,332–336`. Rows 1, 2 and 6 hold and report. Row 3 takes R4. Row 4 alone succeeds. Row 5 ends failed after a clean return. R4 needs verified retained code and all checks, including the same rows and serving winners from the answering gateway PID. A new hold takes a new baseline. A failed or uncertain return stays held and reported.
- Journal coverage, process observation, activation lookup and the serving comparison remain RH5 rehearsal checks.
