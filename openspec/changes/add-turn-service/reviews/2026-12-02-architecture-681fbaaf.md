# TURN watchdog-loss bound review at 681fbaaf

> **VERDICT:** documentation conditionally accepted; ready for the bounded F2 experiment
> **READER:** codex-gpt-6-astra, independent user-assigned review sub-agent
> **Scope:** exact `681fbaaffa2931b39c0321e8d7fbb48d5b96887e`; documentation only, remaining R2c only

This fresh narrow check follows review `942b1215` of `2b99d8b8`. R1, R2a/R2b and R3 remain accepted for this documentation review and were not reopened. No concrete contradiction remains in the R2c amendment; no contract fix is requested.

## R2c resolution

- `design.md:228` and `specs/turn-service/spec.md:162` now specify `WatchdogSec=2s`, `WatchdogSignal=SIGKILL`, and heartbeats tied to actual deadline/sampling-loop progress at intervals no greater than 500 ms. An unrelated heartbeat cannot satisfy that contract.
- The daemon has both `BindsTo=` and `After=` dependencies on the watchdog, with `TimeoutStopSec=1s`. Both units require control-group kill, `SendSIGKILL=yes`, and no automatic restart. Abort/core-dump grace and blocking stop/post-stop hooks are excluded from the failure path.
- The five-second total starts at loss of progress or watchdog death, not at eventual manager dispatch. It includes detection, dispatch, scheduling and final daemon cgroup/socket termination. The remaining two seconds after the configured two-second detection and one-second daemon stop allowances are overhead budget, not another timer. No lock or worker-exit wait may extend the total.
- This repairs the prior arithmetic gap: loss just before the previous-success-plus-65 deadline has a termination target no later than plus 70. It adds no separate manager grace to the existing 70-second target under the stated progressing-clock assumptions.
- The watchdog-loss scenario at `specs/turn-service/spec.md:238` carries the same origin, total, no-wait rule, retained egress protection and explicit-new-activation recovery. The ADR's “Watchdog failure budget clarification” and steer's final “Parent watchdog-loss bound” section agree. The latter explicitly supersedes the historical unbounded-manager exception; that retained history is not a competing current requirement.

These are configuration and measurement requirements, not evidence that settings alone establish a real-time host guarantee. The documents explicitly call them unmeasured and make failure to meet the total release-blocking. This review establishes internal contract consistency only; it does not verify systemd behavior or host timing.

## Gates and handoff

F2 remains **NOT RUN**. The existing `spikes/f2-feasibility-probe.md` is the bounded next experiment, and its result still needs independent review. **Gate A remains open.** This conditional documentation verdict is not implementation or product acceptance, closure, deployment or production enable. Later runtime and release measurements remain owed; no broader policy or architecture review is requested here.

Only this review and an additive comment on `mjolnir-rurh.10` are written. No contract, status, acceptance marker, pin or other lane is changed. Validation is documentation diff/whitespace inspection. No host operations, build, runtime tests, DNS lookup, code edit or subagent was performed; unrelated workspace files are preserved.
