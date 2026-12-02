# TURN clock and deadline re-review at 2b99d8b8

> **VERDICT:** send-back for one small watchdog-failure bound amendment
> **READER:** codex-gpt-6-astra, independent user-assigned review sub-agent
> **Scope:** exact `2b99d8b85b9843ebbae48f1e9ae7b79bdb26f37d`, including `560fdde6`; documentation only

This directed fresh review follows `reviews/2026-12-02-architecture-be546944.md`, including its byte-count correction at `b9597e3f`. Read the current design, delta, ADR, steer, tasks, F2 probe specification and `mjolnir-rurh.10`. Only R2 clock/deadline repairs are reopened. R1 and R3 remain resolved. This report recommends a contract amendment for the parent; it does not adopt that amendment or change a gate.

## Resolved R2 repairs

- **Clock predicate:** `max(0, floor(BOOTTIME_delta_ms / 1000) - 1) <= Unix_delta_s <= floor(...) + 2` supplies both progress bounds. Negative Unix deltas always fail. The whole-second quantization allowance and limited endpoint detection are explicit; steps inside the window may pass. There is no absolute-difference test or claim to detect all discontinuities.
- **Independent sample:** the watchdog owns the previous successful sample in protected state outside the sweep's write authority. Only a passing comparison advances it; failure latches `FAILED` and does not rebase. A new daemon activation initializes it. It is neither a sweep-reset sample nor the withdrawn fixed activation anchor. At 500 ppm, one second adds only 0.0005 seconds of relative slew, rather than an hours-long accumulated offset; the one-second comparisons have room for the stated whole-second quantization. The scenario is consistent with the intended progressing-clock sampling assumptions. Slow drift and undetectable small steps remain disclosed limitations.
- **Two comparisons:** mint checks the recent sweep pair with strict age below 65,000 ms; watchdog checks its own previous successful sample. In the example, mint computes `f=30`, `u=10`, and rejects `10 < 29`. For the stated isolated 20-second backstep and at-most-one-second sampling interval, the watchdog sees a negative delta even if a sweep publishes a new pair first. That publication cannot reset its sample.
- **Cadence and deadlines:** at most one second between samples includes jitter. Absolute BOOTTIME deadlines do not wait an additional sample interval. Activation remains per daemon start, with boot identity, failure latch, and old-worker fencing.
- **Transaction and recovery:** foreground oneshot remains `activating` through verification and publication; `TimeoutStartSec=5` and `TimeoutStartFailureMode=kill` replace reliance on a delayed `OnFailure` callback. The independent start-plus-five deadline is armed before dispatch. The additional five-second stop budget does not wait for worker exit, hooks or publication lock. Publication checks deadline, activation and state under the lock; recovery kills and confirms the old sweep/control cgroup empty or stays unavailable. These are proposed contracts, not measured host behavior.

## Remaining R2c — bound failure of the watchdog itself

**Locations:** `design.md:228`, `specs/turn-service/spec.md:162` and its watchdog-hang scenario at `:238`; the fourth decision in `steer.md` explicitly declines a timing claim.

`WatchdogSec=` with no value and a daemon bound to the watchdog unit describes an eventual failure path, but does not specify its maximum duration. The docs name no total budget for manager detection, watchdog failure handling, dependency stop dispatch and daemon cgroup termination. Binding a unit does not by itself specify that budget. “No timing bound beyond the manager's own” leaves that bound unknown while the same contract retains the 70-second post-expiry target.

For example, a sweep can be due to fail at 65 seconds after the last successful sweep start. If the watchdog hangs just before that deadline, the independent manager path must still remove the daemon's sockets by the existing 70-second target. A manager path allowed another 30 seconds would miss it even with a perfectly progressing clock. The stale mint record prevents new issuance, but does not stop existing allocations. Labeling the target unmeasured does not make its arithmetic complete.

**Minimum amendment:** retain the selected watchdog-plus-bound-daemon architecture, but specify finite configured values and a total watchdog-loss-to-daemon-cgroup-termination budget compatible with the existing deadline arithmetic. A sufficient conservative contract is at most **five seconds total from loss of watchdog progress or watchdog death**, including detection, manager scheduling, watchdog termination/failure transition, dependent daemon shutdown and final cgroup kill. Heartbeats must attest progress of the deadline/sampling loop; an unrelated heartbeat must not keep a hung loop healthy. Name the manager timeout/termination settings and binding/order needed to meet that total, rather than merely naming `WatchdogSec=`. Include any abort/core-dump grace, stop hooks and stop grace in the same total; no lock or worker-exit wait may extend it. Keep egress protection and explicit-new-activation recovery. Reconcile design, delta/scenario, ADR and steer summaries. This is a proposed bound to configure and later measure, not a claim that an unspecified systemd policy already guarantees it.

No watchdog redesign, new daemon choice, or wider architecture pass is requested. A parent-selected tighter budget or another explicit finite configuration that proves the same 70-second arithmetic is equally acceptable. Do not retain an unbounded exception to the target.

## Gate disposition and record

After that small amendment, the documentation contract can be accepted **conditionally on F2** and is ready for the specified bounded F2 experiment. F2 remains **NOT RUN**; its independent result and review are required for full Gate A acceptance. This is not product acceptance, implementation authorization, closure or production enable. Broad reboot, ufw, flood and browser evidence remains later release work, not a prerequisite for this documentation review.

Only this report and an additive `.10` comment are written. Existing `.10` and Gate A track the follow-up; no status, acceptance marker, contract, other lane or pin is changed. Validation is documentation whitespace review. No host operation, runtime test, build, DNS lookup, install, deployment or subagent was run. Existing unrelated workspace files are preserved.
